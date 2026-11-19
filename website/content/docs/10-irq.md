---
id: "irq"
order: 10
num: "10"
crate: "qet4_irq"
icon: "⚡"
title: "⚡ جدول توجيه مقاطعات العتاد (qet4_irq)"
subtitle: "Hardware IRQ Dispatcher"
desc: "خالٍ تماماً من static mut، حماية مقاطعة المؤقت IRQ 0، تنظيف مقاطعات الشبح عند موت العمليات، وحظر وتأكيد حتمي."
lead: "خالٍ تماماً من static mut، حماية مقاطعة المؤقت IRQ 0، تنظيف مقاطعات الشبح عند موت العمليات، وحظر وتأكيد حتمي."
target: "irq.html"
tags:
  - "⚡ Zero Static Mut"
  - "🛡️ Absolute Protection of IRQ 0"
  - "🔒 Mask / Unmask Hardware Cycle"
  - "👻 Anti-Ghost Interrupts Reaper"
  - "📐 5/5 إثباتات رياضية بـ Kani"
  - "🧪 13/13 اختبار وحدة على الـ Host"
---

:::warning ⚠️ لعنة المقاطعات الشبح (Ghost Interrupts) والمتغيرات العامة
في النوى التقليدية، يُحفظ جدول المقاطعات داخل متغير عام غير آمن `static mut IRQ_TABLE`. هذا التصميم يفتح الباب لكارثتين: الأولى هي سباقات الذاكرة (Data Races) عند وقوع مقاطعة أثناء تعديل الجدول؛ والثانية هي **المقاطعات الشبح (Ghost Interrupts)**: عندما تنهار عملية درايفر (كلوحة المفاتيح) أو يتم إنهاؤها، تبقى المقاطعة العتادية مسجلة في الجدول. وعند وقوع المقاطعة التالية، ترسل النواة إشارة لخانة فارغة أو لعملية جديدة احتلت نفس الخانة بالصدفة، مسببة سلوكاً عشوائياً مدمراً! في **Qet4**، استأصلنا المتغيرات العامة وحولنا الجدول لكائن نقي يتم تنظيفه فورياً وحظر مقاطعاته عتادياً عند موت أي عملية.
:::

## 1. الفلسفة المعمارية — كائن نقي محصن بالتزامن (Pure IrqTable)

                

تم استخلاص `qet4_irq` كحزمة نقية بالكامل: لا تملك أي حالة عامة (No Static)، ولا تخصص ذاكرة على الكومة (Zero-Alloc). يتألف الجدول من مصفوفة ثابتة السعة `[IrqEntry; 16]` تغطي مقاطعات متحكم PIC 8259 والـ IO-APIC، بينما يقوم الكرنل بتغليف الكائن داخل قفل التزامن الذري `SpinlockIrq&lt;IrqTable&gt;` لضمان الأمان التام بين الأنوية المتعددة:

                
```rust:irq/src/entry.rs & table.rs — بنية مدخل المقاطعة وجدول التوجيه
/// مدخل المقاطعة العتادية الفردي
#[derive(Clone, Copy, Debug)]
pub struct IrqEntry {
    pub slot:          usize, // خانة العملية المستمعة في جدول العمليات
    pub signal_bit:    u64,   // قناع بتات الإشعار المُرسَل للعملية
    pub is_registered: bool,  // هل هناك درايفر مسجل؟
    pub is_masked:     bool,  // هل المقاطعة محجوبة بانتظار ACK؟
}

/// جدول المقاطعات النقي (16 مقاطعة عتادية)
pub struct IrqTable {
    entries: [IrqEntry; 16],
}
```

                

## 2. حماية نبض النواة: الحظر المطلق لتسجيل IRQ 0

                

المقاطعة العتادية رقم 0 (`TIMER_IRQ = 0`) هي نبض الحياة لنظام Qet4؛ فهي التي تشغل مؤقت النواة APIC Timer وتدير جدولة العمليات. ولذلك تفرض الحزمة قانوناً أمنياً حديدياً:

                
```rust:الصيغة البرمجية لحماية مقاطعة المؤقت
if irq == TIMER_IRQ {
    return Err(IrqError::TimerProtected);
}
```

                

يستحيل رياضياً لأي عملية في فضاء المستخدم — مهما بلغت صلاحياتها — أن تسجل استماعاً لـ `IRQ 0`. هذا الضمان مثبت بنسبة 100% في برهان Kani رقم `proof_timer_irq_strictly_protected`.

                

## 3. دورة الحظر والتأكيد الحتمية ومكافحة مقاطعات الشبح

                

تضمن الحزمة تدفقاً آمناً للمقاطعات عبر آليتين هندسيتين فريدتين:

                <ul class="rich-ul">
                    <li>**دورة الحظر والتأكيد (Mask / ACK Cycle):** عند وقوع المقاطعة العتادية واستدعاء `on_interrupt(irq)`، يقوم الجدول فوراً بحجب المقاطعة `entry.is_masked = true` قبل إيقاظ العملية المستمعة. هذا يمنع عاصفة المقاطعات المتتالية (Interrupt Flooding) التي تجمد المعالج. وتبقى المقاطعة محجوبة حتى ينهي الدرايفر معالجة العتاد ويرسل نداء `SYS_IRQ_ACK` الذي يستدعي `table.ack(irq)` لفك الحظر.</li>
                    <li>**مكافحة مقاطعات الشبح (Anti-Ghost Reaper):** عندما تموت أي عملية، يستدعي الكرنل `table.unregister_slot(slot)`. تقوم هذه الدالة بتطهير كافة المقاطعات المسجلة لتلك الخانة، وإرجاع هيكل `UnregisterResult` يحتوي على قائمة المقاطعات التي يجب حظرها عتادياً على الفور، قاطعة الطريق تماماً أمام وقوع أي مقاطعة تائهة.</li>
                </ul>

                

## 4. التوثيق الشامل لكافة الدوال والوظائف (API & Functions Reference)

                

جدول يوضح كافة الدوال والمنهجيات البرمجية في حزمة `qet4_irq`:

                

| الوحدة البرمجية | الدالة أو المنهج (Signature) | الدور الهندسي والضمانات |
| --- | --- | --- |
| `entry.rs` | `pub const fn IrqEntry::empty() -> Self` | توليد مدخل مقاطعة مصفّر بالكامل ومحجوب افتراضياً (`is_masked = true`). |
| `table.rs` | `pub const fn IrqTable::empty() -> Self` | تهيئة جدول مقاطعات نقي بسعة 16 مقاطعة غير مسجلة ومحجوبة عتادياً. |
| `table.rs` | `pub fn IrqTable::register(&amp;mut self, irq, slot, signal_bit) -> Result&lt;(), IrqError&gt;` | تسجيل عملية مستمعة: حماية IRQ 0، فحص الحدود `&lt; 16`، وفك الحجب (`unmask`). |
| `table.rs` | `pub fn IrqTable::unregister_slot(&amp;mut self, slot: usize) -> UnregisterResult` | حاصد مقاطعات العملية الميتة: تطهير كافة مداخل الخانة وإرجاع قائمة الحظر العتادي. |
| `table.rs` | `pub fn IrqTable::on_interrupt(&amp;mut self, irq: usize) -> Result&lt;IrqFired, IrqError&gt;` | معالجة إطلاق المقاطعة: حجب القناة فوراً (`mask`) واستخراج بيانات إيقاظ الدرايفر. |
| `table.rs` | `pub fn IrqTable::ack(&amp;mut self, irq: usize) -> Result&lt;(), IrqError&gt;` | تأكيد اكتمال المعالجة: فك الحجب (`unmask`) وإعادة تجهيز القناة للمقاطعة التالية. |
| `table.rs` | `pub fn IrqTable::is_registered(&amp;self, irq: usize) -> bool` | استعلام فوري سريع عما إذا كانت المقاطعة مرتبطة بعملية نشطة حالياً. |
| `table.rs` | `pub fn IrqTable::is_masked(&amp;self, irq: usize) -> bool` | استعلام عما إذا كانت المقاطعة محجوبة حالياً بانتظار استلام الـ ACK من الدرايفر. |
| `table.rs` | `pub fn IrqTable::entry(&amp;self, irq: usize) -> Option&lt;&amp;IrqEntry&gt;` | قراءة مرجع لمدخل المقاطعة (للإثباتات الرياضية والفحص التشخيصي). |
| `table.rs` | `pub fn UnregisterResult::affected(&amp;self) -> &amp;[u8]` | استخراج شريحة أرقام المقاطعات التي أُخليت ويجب حظرها في شريحة PIC / APIC. |

                

## 5. مصفوفة الأخطاء الصريحة (IrqError Matrix)

                

تم حصر أخطاء المقاطعات في مصفوفة محكمة خالية من السلوك غير المعرف:

                

| الخطأ (Variant) | السبب الجذري للاعتراض | الأثر العتادي في حال إهماله | إجراء الحماية في Qet4 |
| --- | --- | --- | --- |
| `TimerProtected` | محاولة تسجيل استماع للمقاطعة رقم 0 (مؤقت النواة العتادي). | تعطيل مقاطعة الجدولة وسرقة التحكم بنبض المعالج وتجميد النواة. | رفض فوري قطعي في أول سطر بالدالة وحماية المؤقت كلياً. |
| `OutOfBounds` | تمرير رقم مقاطعة يتجاوز سعة متحكم المقاطعات (`irq &gt;= 16`). | قراءة أو كتابة خارج حدود المصفوفة وسحق الذاكرة المجاورة. | فحص استباقي صارم لجميع الأرقام وحصرها في `[0..15]`. |
| `SignalBitZero` | محاولة تسجيل مقاطعة بقناع إشارة يساوي صفراً (`signal_bit == 0`). | وقوع المقاطعة دون إشعار العملية وتجمد الدرايفر في حلقة مفرغة. | اشتراط قناع إشعار إيجابي غير صفري قبل قبول التسجيل. |
| `NotRegistered` | محاولة إرسال `ack` أو معالجة مقاطعة ليس لها درايفر مستمع. | تغيير حالات عشوائية لقنوات غير مهيأة وإرباك العتاد. | التحقق من `is_registered` ورفض العملية بسلام. |

                

## 6. الضمانات الرياضية الخمس بـ Kani (Formal Invariants)

                

تم إثبات خمس خواص أمنية وعزل عتادي قطعية باستخدام **Kani Model Checker**:

                

| رقم الضمان | الاسم الرياضي | الصيغة والبرهان الرياضي الرسمي |
| --- | --- | --- |
| **I1** | **الحماية المطلقة لمقاطعة المؤقت (Timer IRQ Strictly Protected)** | $$\forall \text{slot}, \text{sig} &gt; 0: \quad \text{register}(0, \text{slot}, \text{sig}) \equiv \text{Err}(\text{TimerProtected}) \land \neg \text{is\_registered}(0)$$<br>يستحيل رياضياً لأي عملية تسجيل استماع للمقاطعة رقم 0 أو تعطيل نبض المجدول. |
| **I2** | **أمان حدود المقاطعات (IRQ Index Bounds Safety)** | $$\forall \text{irq} \ge 16, \forall \text{op} \in \{\text{reg}, \text{on\_irq}, \text{ack}\}: \quad \text{op}(\text{irq}) \equiv \text{Err}(\text{OutOfBounds})$$<br>مؤشرات جدول المقاطعات محصورة دوماً في النطاق الشرعي `[0..15]` بدون أي تجاوز للذاكرة. |
| **I3** | **تنظيف مقاطعات الشبح (Ghost Interrupt Cleanup)** | $$\text{unregister\_slot}(S) \implies \forall \text{irq} \in [0..15]: (\text{entry}[\text{irq}].\text{is\_reg} \implies \text{entry}[\text{irq}].\text{slot} \ne S)$$<br>إلغاء تسجيل العملية يضمن تطهير كافة مقاطعاتها بالكامل ومنع أي مقاطعات تائهة لاحقاً. |
| **I4** | **حتمية دورة الحظر والتأكيد (Mask/Unmask Cycle Determinism)** | $$\text{on\_interrupt}(I) \implies \text{is\_masked}(I) \quad \land \quad \text{ack}(I) \implies \neg \text{is\_masked}(I)$$<br>المقاطعة تُحجب حتماً فور وقوعها، وتُفك حتماً فور استلام الـ ACK دون أي خلل في الترتيب. |
| **I5** | **عزل قنوات المقاطعات (IRQ Channel Isolation)** | $$A \ne B \land \text{mutate}(A) \implies \text{entry}(B)_{\text{after}} \equiv \text{entry}(B)_{\text{before}}$$<br>تعديل أو إطلاق المقاطعة $A$ لا يغير أي بايت أو حالة في المقاطعة $B$ إطلاقاً. |
