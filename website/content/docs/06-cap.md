---
id: "cap"
order: 6
num: "06"
crate: "qet4_cap"
icon: "🛡️"
title: "🛡️ نظام القدرات والأمان الصريح (qet4_cap)"
subtitle: "Explicit Capability System"
desc: "معمارية seL4-style لمصفوفة CSpace سعة 64 خانة، 6 أنواع قدرات، وتقليص الصلاحيات الصارم بدون أي ديناميكية."
lead: "معمارية seL4-style لمصفوفة CSpace سعة 64 خانة، 6 أنواع قدرات، وتقليص الصلاحيات الصارم بدون أي ديناميكية."
target: "cap.html"
tags:
  - "🏛️ seL4-Style Capabilities"
  - "🔒 Zero Privilege by Default"
  - "📦 64-Slot CSpace (Zero-Alloc)"
  - "✂️ Right Attenuation (No Escalation)"
  - "📐 5/5 إثباتات رياضية بـ Kani"
  - "🧪 13/13 اختبار وحدة على الـ Host"
---

:::warning ⚠️ كذبة المستخدم الخارق (Root / UID 0) في الأنظمة التقليدية
في أنظمة UNIX وLinux التقليدية، يقوم نموذج الأمان على مفهوم المستخدم الخارق (Root). إذا تعرضت خدمة واحدة (مثل خادم الويب أو درايفر الصوت) للاختراق وكانت تعمل بصلاحيات Root، يمتلك المخترق السيطرة الكاملة على النواة والعتاد وكافة العمليات الأخرى. في **Qet4**، ألغينا هذا النموذج بالكامل: **لا يوجد شيء اسمه Root أو Superuser في النواة!** كل عملية تعيش داخل سجن صلاحيات معزول كلياً، وتُحرم افتراضياً من الوصول لأي عتاد أو نداء نظام حساس ما لم تكن بحوزتها بطاقة قدرة (Capability) صريحة في جدولها.
:::

## 1. الفلسفة المعمارية — سجن الصلاحيات الصريح (Zero-Privilege Security)

                

تقوم بنية `qet4_cap` على مبدأ الصلاحية الأقل (Principle of Least Privilege). عند إنشاء أي عملية جديدة عبر `spawn`، تبدأ العملية بجدول قدرات فارغ تماماً `CSpace::empty()`. لا يمكن للعملية تنفيذ أي من العمليات التالية إلا بحيازة قدرة مسجلة صراحة:

                

| نوع الصلاحية (CapType) | ما تمنحه لحاملها | طبيعة الهدف (Target) | الجهة المخولة بحيازتها |
| --- | --- | --- | --- |
| `CapType::Spawn` | إطلاق عمليات جديدة في فضاء المستخدم | 0 (غير مقيد بهدف محدد) | محصورة حصرياً بعملية البداية `init (PID 1)`. |
| `CapType::Irq` | الاستماع لمقاطعة عتادية وتأكيدها (ACK) | رقم المقاطعة العتادية (IRQ Number: 0-255) | درايفر لوحة المفاتيح (IRQ 1)، درايفر الفأرة (IRQ 12)، إلخ. |
| `CapType::Io` | الوصول لمنافذ العتاد I/O Port ومخزن العرض | 0 أو معرف المنفذ | خادم العرض `display_server` والكونسول فقط. |
| `CapType::ShmHandle` | ملكية أو ربط منطقة ذاكرة مشتركة Zero-Copy | معرف منطقة الذاكرة المشتركة (SHM ID) | العمليات المشتركة في قنوات التراسل السريعة. |
| `CapType::Endpoint` | إرسال رسائل IPC إلى قناة خدمة معينة | معرف المنفذ أو PID الخدمة الهدف | التطبيقات المصرح لها بمخاطبة خدمات محددة (مثل VFS). |
| `CapType::DeviceMap` | حجز طوابير DMA وتعيين صفحات MMIO | العنوان الفيزيائي لذاكرة العتاد | درايفرات الأقراص السريعة (NVMe Driver) وبطاقات الشبكة. |

                

## 2. تشريح بنية CSpace وتقليص الحقوق (CSpace & Right Attenuation)

                

تم بناء `CSpace` كمصفوفة ثابتة خالية تماماً من تخصيص الذاكرة الديناميكية (Zero-Alloc)، مما يضمن استحالة حدوث ثغرات الذاكرة مثل use-after-free أو تفتت الكومة في جدول الصلاحيات:

                
```rust:cap/src/types.rs & cspace.rs — بنية القدرة وجدول الـ CSpace
/// أقنعة الحقوق (8-bit Bitmask)
pub const CAP_READ:  u8 = 1 << 0; // قراءة أو استماع لمقاطعة
pub const CAP_WRITE: u8 = 1 << 1; // كتابة أو إرسال رسالة
pub const CAP_GRANT: u8 = 1 << 2; // تفويض نسخة لعملية أخرى

/// بنية القدرة الفردية = النوع + الهدف + قناع الحقوق
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capability {
    pub cap_type: CapType,
    pub target:   u64,
    pub rights:   u8,
}

/// جدول قدرات العملية (64 خانة ثابتة ≈ 640 بايت لكل عملية)
#[repr(C)]
pub struct CSpace {
    slots: [Option<Capability>; 64],
    used:  usize,
}
```

                

### قانون تقليص الحقوق واستحالة التصعيد (Right Attenuation Invariant)

                

عندما ترغب عملية ما في مشاركة مورد مع عملية أخرى (مثل مشاركة نافذة عرض أو قناة تراسل)، فإنها تستخدم منهجية `derive` لاشتقاق قدرة جديدة بحقوق مساوية أو مقيدة. تفرض خوارزمية `derive` قانوناً رياضياً صارماً:

                
```rust:الصيغة الرياضية لقانون منع تصعيد الصلاحيات (No Escalation Law)
if (new_rights & !self.rights) != 0 {
    return Err(CapError::EscalationAttempt);
}
// الحقوق الجديدة يجب أن تكون مجموعة جزئية حقيقية أو متطابقة مع الأصل:
// new_rights ⊆ original_rights
```

                
:::info عزل الأهداف: IRQ 1 لا يفتح IRQ 12 أبداً
في النظم الساذجة، قد تعني حيازة صلاحية `Irq` أن العملية تملك حق استدعاء أي مقاطعة. في `qet4_cap`، يتم فحص الهدف بدقة متناهية عبر `lookup_target`: إذا حازت لوحة المفاتيح على `Capability(Irq, target: 1)` وحاولت التلصص على مقاطعة القرص `target: 14`، يتم كشف الانتهاك فوراً وإرجاع `CapError::TargetMismatch` أو `NotFound`. هذا الضمان مثبت رياضياً في `proof_target_isolation`.
:::

                

## 3. التوثيق الشامل لكافة الدوال والوظائف (API & Functions Reference)

                

توفر حزمة `qet4_cap` واجهة برمجية مصممة للتحقق الفوري عند كل نداء نظام (Syscall Guard):

                

| الوحدة البرمجية | الدالة أو المنهج (Signature) | الدور الهندسي والضمانات |
| --- | --- | --- |
| `types.rs` | `pub const fn Capability::new(cap_type, target, rights) -> Self` | إنشاء كائن قدرة مؤلف من النوع والهدف وقناع الصلاحيات. |
| `types.rs` | `pub fn Capability::has_rights(self, required: u8) -> bool` | فحص الأقنعة الثنائية: التأكد من أن `(self.rights &amp; required) == required`. |
| `types.rs` | `pub fn Capability::derive(self, new_rights: u8) -> Result&lt;Capability, CapError&gt;` | اشتقاق قدرة مخففة الصلاحيات مع الرفض الفوري لأي محاولة تصعيد `EscalationAttempt`. |
| `cspace.rs` | `pub const fn CSpace::empty() -> Self` | تهيئة جدول قدرات مصفّر بالكامل بسعة 64 خانة شاغرة (حالة كل عملية مستحدثة). |
| `cspace.rs` | `pub fn CSpace::grant(&amp;mut self, cap: Capability) -> Result&lt;usize, CapError&gt;` | منح صلاحية وإيداعها في أول خانة شاغرة وتحديث عداد الخانات المستخدمة. |
| `cspace.rs` | `pub fn CSpace::lookup(&amp;self, cap_type, required) -> Result&lt;&amp;Capability, CapError&gt;` | البحث العام بالنوع والحقوق دون تقييد بالهدف (يُستخدم للمهام العامة كـ `Spawn` و `Io`). |
| `cspace.rs` | `pub fn CSpace::lookup_target(&amp;self, cap_type, target, required) -> Result&lt;&amp;Capability, CapError&gt;` | البحث الدقيق والمطابقة الثلاثية (نوع + هدف + حقوق)، صمام الأمان لمقاطعات العتاد والـ MMIO. |
| `cspace.rs` | `pub fn CSpace::revoke(&amp;mut self, cap_type, target) -> Result&lt;(), CapError&gt;` | السحب الفوري للصلاحية وتفريغ خانتها (`None`)، مانعاً أي وصول لاحق بحتمية رياضية. |
| `cspace.rs` | `pub fn CSpace::derive(&amp;self, cap_type, target, new_rights) -> Result&lt;Capability, CapError&gt;` | استخراج نسخة مخففة من قدرة مسجلة في الجدول وتجهيزها للتفويض إلى عملية أخرى. |
| `cspace.rs` | `pub fn CSpace::used_count(&amp;self) -> usize` | إحصاء عدد القدرات النشطة حالياً في جدول العملية. |
| `cspace.rs` | `pub fn CSpace::free_count(&amp;self) -> usize` | حساب الخانات المتبقية المتاحة لمنح قدرات جديدة (`64 - used`). |
| `cspace.rs` | `pub fn CSpace::is_empty(&amp;self) -> bool` | التحقق مما إذا كان الجدول خالياً من أي صلاحيات. |
| `cspace.rs` | `pub fn CSpace::is_full(&amp;self) -> bool` | التحقق مما إذا كانت كافة الخانات الـ 64 مشغولة. |
| `cspace.rs` | `pub fn CSpace::slots(&amp;self) -> &amp;[Option&lt;Capability&gt;; 64]` | الوصول المباشر للقراءة فقط لمصفوفة القدرات (لأغراض الإثباتات والتدقيق الأمني). |

                

## 4. مصفوفة الأخطاء الصريحة (CapError Matrix)

                

تم تصميم نظام الأخطاء في `qet4_cap` ليكون صارماً ومانعاً لأي غموض:

                

| الخطأ (Variant) | السبب الجذري | الأثر الأمني في حال إهماله | إجراء الحماية في Qet4 |
| --- | --- | --- | --- |
| `CSpaceFull` | محاولة منح قدرة جديدة بعد استهلاك كافة الخانات الـ 64. | فيض الذاكرة وسحق بيانات العمليات المجاورة. | رفض المنح فوراً بسلام والحفاظ على سلامة الـ 64 خانة الأصلية. |
| `NotFound` | طلب قدرة غير مسجلة بالنوع أو الهدف المطلوب في جدول العملية. | تنفيذ عمليات غير مصرح بها واختراق خصوصية العمليات الأخرى. | إفشال نداء النظام فوراً وإرجاع كود الرفض الأمني `EPERM`. |
| `InsufficientRights` | العملية تملك القدرة على الهدف المطلوب، لكن قناع الحقوق ينقصه المطلوب. | السماح لعملية تملك حق القراءة بالكتابة وتعديل البيانات. | التحقق الصارم عبر `has_rights` ورفض العملية جزئياً. |
| `TargetMismatch` | نوع القدرة متطابق، لكن معرف الهدف مختلف كلياً. | استخدام تصريح جهاز معين للتحكم بجهاز آخر حساس. | المطابقة الصارمة للهدف `target == requested_target`. |
| `EscalationAttempt` | محاولة اشتقاق `derive` قدرة تحتوي على بتات حقوق غير موجودة بالأصل. | تصعيد الصلاحيات (Privilege Escalation) واختراق منظومة الأمان. | كشف المحاولة وإسقاط نداء الاشتقاق مع تسجيل تحذير أمني. |

                

## 5. الضمانات الرياضية الخمس بـ Kani (Formal Invariants)

                

تم إثبات خمس خواص أمنية قطعية باستخدام **Kani Model Checker** على كافة العمليات والأقنعة الثنائية:

                

| رقم الضمان | الاسم الرياضي | الصيغة والبرهان الرياضي الرسمي |
| --- | --- | --- |
| **I1** | **حتمية السحب (Revocation Determinism)** | $$\text{revoke}(T, A) \implies \text{lookup\_target}(T, A) \equiv \text{Err}(\text{NotFound})$$<br>سحب أي قدرة من الجدول يضمن رياضياً فشل أي استعلام لاحق عليها بنسبة 100%. |
| **I2** | **صيانة الحقوق (Rights Containment)** | $$\text{lookup}(T, R) = \text{Ok}(C) \implies (C.\text{rights} \ \& \ R) == R$$<br>لا يمكن لأي استعلام أن ينجح إلا إذا كانت الحقوق المطلوبة مجموعة جزئية حقيقية من الحقوق الممنوحة. |
| **I3** | **استحالة تصعيد الصلاحيات (No Privilege Escalation)** | $$\forall C_{\text{orig}}, R_{\text{new}}: \quad C_{\text{orig}}.\text{derive}(R_{\text{new}}) = \text{Ok}(C_{\text{dev}}) \implies (C_{\text{dev}}.\text{rights} \ \& \ \neg C_{\text{orig}}.\text{rights}) == 0$$<br>استحالة قيام أي عملية باشتقاق صلاحيات تتجاوز ما فوض إليها صراحة. |
| **I4** | **عزل الأهداف (Target Isolation)** | $$A \ne B \land \text{grant}(\text{Cap}(T, A)) \implies \text{lookup\_target}(T, B) \equiv \text{Err}$$<br>امتلاك صلاحية على مورد $A$ لا يمنح أي حق وصول على المورد $B$ إطلاقاً. |
| **I5** | **سلامة سعة الجدول (CSpace Capacity Safety)** | $$\forall \text{operations}: \quad \text{used\_count}() \le \text{CSPACE\_SIZE} \ (64)$$<br>استحالة تجاوز حدود مصفوفة القدرات، مما ينفي رياضياً أي فيض للذاكرة (Zero Buffer Overflow). |
