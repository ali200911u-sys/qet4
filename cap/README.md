# 🛡️ `qet4_cap` — نظام الأمان والقدرات النقي (Capability-based Security System)

> **المسار:** `cap/`  
> **النوع:** مكتبة مجردة تماماً (`#![no_std]`)  
> **الترخيص:** LicenseRef-Custom (Qet4 Custom License)  
> **الاعتماديات الخارجية:** صفر (`[dependencies]` فارغة)  
> **المعمارية:** نموذج أمان seL4-style بدون تخصيص ديناميكي (Zero-Alloc) وبسعة 64 خانة لكل عملية  

---

## 📌 نبذة عامة والوظيفة الهندسية (Overview & Architectural Role)

حزمة `qet4_cap` هي **صمام الأمان المركزي وحارس الصلاحيات المطلق** في نظام Qet4 Microkernel.

تطبق الحزمة مبدأ **الحد الأدنى للامتيازات (Principle of Least Privilege)** عبر بنية **القدرات الصريحة (Explicit Capabilities)** المستوحاة من نظام **seL4**:
* **سجن الصلاحيات الافتراضي (Default-Deny Jail):** أي عملية جديدة في فضاء المستخدم (Ring 3) تبدأ بصفر صلاحيات تماماً؛ لا تملك حق الوصول للقرص، أو الشاشة، أو المقاطعات، أو حتى التراسل، إلا عبر ما يُمنح لها صراحةً من النواة في جدولها الخاص (`CSpace`).
* **انعدام الصلاحيات الشاملة (No Ambient Authority):** لا توجد صلاحيات مفتوحة مثل `root` أو `sudo`؛ كل تصريح مقترن بهدف محدد وحقوق مقيدة.
* **صفر تخصيص ديناميكي (`Zero-Alloc`):** كل جدول `CSpace` مبني كمصفوفة ثابتة بحجم 64 خانة (~640 بايت للعملية)، مما يمنع هجمات استنزاف الذاكرة (DoS via Heap Exhaustion) ويضمن سرعة بحث فائقة ($O(N)$ محصورة في 64 خانة).

```mermaid
flowchart TD
    subgraph ProcessJail["فضاء العملية (Ring 3 Process Jail)"]
        PROC["العملية (Task PID)"] --> CS["جدول القدرات CSpace\n[Option<Capability>; 64]"]
    end

    subgraph Capability["بنية القدرة الفردية (Capability)"]
        CT["النوع: CapType\n(Spawn, Irq, Io, ShmHandle, Endpoint, DeviceMap)"]
        TGT["الهدف: Target (u64)\n(رقم المقاطعة، PID المنفذ، عنوان MMIO)"]
        RGHT["الحقوق: Rights (8-bit)\n(CAP_READ, CAP_WRITE, CAP_GRANT)"]
    end

    subgraph Operations["العمليات الأمنية"]
        LOOKUP["lookup_target()\n(فحص تطابق الهدف + الحقوق)"]
        DERIVE["derive()\n(تقليص الحقوق Right Attenuation)"]
        REVOKE["revoke()\n(سحب فوري وإبطال القدرة)"]
    end

    CS --- CT
    CS --- TGT
    CS --- RGHT

    CS --> LOOKUP
    CS --> DERIVE
    CS --> REVOKE
```

---

## 🔑 أنواع القدرات الست (`CapType`)

تغطي الصلاحيات كافة الموارد الحساسة في النظام:

| نوع الصلاحية (`CapType`) | ما تمنحه لحاملها | الهدف المشفر في `target` | الجهة الممنوحة لها |
| :--- | :--- | :--- | :--- |
| **`Spawn`** | إطلاق وتوليد عمليات جديدة في النظام. | غير مستخدم (`0`). | خدمة `init` (PID 1) حصرياً. |
| **`Irq`** | الاستماع لمقاطعة عتادية محددة وتلقي إشاراتها. | رقم خط المقاطعة (`0-255`). | مشغلات العتاد (لوحة المفاتيح IRQ 1، الفأرة IRQ 12). |
| **`Io`** | الوصول لمنافذ المعالج I/O أو ذاكرة الشاشة. | رقم المنفذ أو نطاق الشاشة. | خادم الرسوميات `display_server`. |
| **`ShmHandle`** | حيازة منطقة ذاكرة مشتركة للتراسل السريع. | معرف الذاكرة المشتركة `shm_id`. | خدمات التراسل Zero-Copy IPC. |
| **`Endpoint`** | إرسال رسائل عبر المنفذ للخدمة المستهدفة. | معرف المنفذ أو PID الخدمة. | العمليات المصرح لها بالتخاطب مع الخدمة. |
| **`DeviceMap`** | حجز طوابير الـ DMA وتعيين مساحات الـ MMIO. | العنوان الفيزيائي لذاكرة العتاد. | مشغلات العتاد عالية الأداء (مثل NVMe). |

---

## 🔒 أقنعة الحقوق وتقليص الصلاحيات (`Right Attenuation`)

### أقنعة الحقوق (Rights Mask):
* **`CAP_READ  = 1 << 0`**: حق القراءة / الاستماع للمقاطعات وتلقي الرسائل.
* **`CAP_WRITE = 1 << 1`**: حق الكتابة / إرسال الرسائل / إطلاق العمليات.
* **`CAP_GRANT = 1 << 2`**: حق تفويض نسخة من الصلاحية لعملية أخرى عبر الـ IPC.
* **`CAP_RW    = CAP_READ | CAP_WRITE`**: القراءة والكتابة معاً.
* **`CAP_ALL   = CAP_READ | CAP_WRITE | CAP_GRANT`**: كافة الصلاحيات الكاملة.

### ميزة تقليص الحقوق الصارمة (Right Attenuation):
إذا ملكت عملية صلاحية كاملة (`CAP_RW`) وأرادت مشاركتها مع عملية فرعية، تتيح دالة `derive` استخراج نسخة مقيدة (مثلاً `CAP_READ` فقط):
$$\text{derive}(\text{new\_rights}) \implies \text{new\_rights} \subseteq \text{original\_rights}$$
* **استحالة تصعيد الصلاحيات (No Privilege Escalation):** إذا حاولت أي عملية إضافة أي حق لا تملكه (مثلاً اشتقاق `CAP_WRITE` من أصل يملك `CAP_READ` فقط)، تفشل العملية فوراً وترجع خطأ `CapError::EscalationAttempt`.

---

## 🛡️ الضمانات المعمارية الصارمة

1. **عزل الأهداف الصارم (Target Isolation):**
   حيازة صلاحية المقاطعة `IRQ 1` (لوحة المفاتيح) يستحيل أن تمنح حاملها حق الاستماع للمقاطعة `IRQ 12` (الفأرة) أو `IRQ 14` (القرص)، حيث يُفحص الهدف بدقة عبر `lookup_target`.
2. **حتمية السحب وتفريغ الخانات (Deterministic Revocation):**
   استدعاء `revoke(type, target)` يفرغ الخانة فوراً ويجعلها `None`، مما يمنع استدعاء أي نداء عتادي لاحق بنفس المفتاح، وتُتاح الخانة لإعادة الاستخدام بأمان.
3. **استقلالية الفضاءات (CSpace Isolation):**
   كل عملية تمتلك مصفوفتها المستقلة تماماً في جدول العمليات؛ لا يمكن لأي عملية التعديل أو القراءة من جدول عملية أخرى.

---

## ⚙️ الواجهة البرمجية (Public API)

```rust
// إنشاء جدول قدرات فارغ
let mut cspace = CSpace::empty();

// بناء صلاحية مقاطعة لوحة المفاتيح بحق القراءة
let kbd_cap = Capability::new(CapType::Irq, 1, CAP_READ);

// منح الصلاحية وتخزينها في أول خانة شاغرة
let slot_idx = cspace.grant(kbd_cap)?;

// التحقق من صلاحية وصول عامة بالنوع والحقوق
let cap = cspace.lookup(CapType::Irq, CAP_READ)?;

// التحقق الأمني الدقيق بالنوع + الهدف المخصص
cspace.lookup_target(CapType::Irq, 1, CAP_READ)?;

// اشتقاق صلاحية مقيدة (Right Attenuation)
let read_only_cap = cspace.derive(CapType::ShmHandle, 42, CAP_READ)?;

// سحب وإلغاء الصلاحية فوراً
cspace.revoke(CapType::Irq, 1)?;

// الاستعلام عن السعة والاستخدام
let used = cspace.used_count();
let free = cspace.free_count();
```

---

## 🔬 الضمانات الرياضية المثبتة بـ Kani (Formal Proofs 5/5 ✅)

| اسم الإثبات (`Harness`) | الضمان الرياضي الصارم |
| :--- | :--- |
| `proof_revocation_determinism` | **حتمية السحب:** يثبت رياضياً أنه بمجرد تنفيذ `revoke` للصلاحية، يستحيل أن ينجح أي `lookup_target` لاحق لنفس الهدف بنسبة 100%. |
| `proof_rights_containment` | **صيانة الحقوق:** يثبت أن دالة `lookup` لا تنجح إلا إذا كانت الحقوق المطلوبة مجموعة جزئية حقيقية من الحقوق الممنوحة ($\text{required} \subseteq \text{granted}$). |
| `proof_no_privilege_escalation` | **استحالة تصعيد الامتيازات:** يثبت أن دالة `derive` يستحيل رياضياً أن تولد صلاحية تحتوي أي بت لا تملكه الصلاحية الأصلية ($\text{derived} \setminus \text{original} = \emptyset$). |
| `proof_target_isolation` | **عزل الأهداف:** يثبت أن الصلاحية الممنوحة للهدف $A$ يستحيل أن تمنح وصولاً للهدف $B$ مهما كانت الحقوق ($A \neq B$). |
| `proof_cspace_capacity_safety` | **سلامة سعة الجدول:** يثبت ألا يتجاوز عدد الخانات المستخدمة حد الـ 64 خانة أبداً ($\text{used\_count} \le 64$) مع الحفاظ الدقيق على معادلة $\text{free} = 64 - \text{used}$. |

---

## 🧪 اختبارات الوحدة (Unit Tests 13/13 ✅)

1. `test_empty_cspace`: فحص نظافة وفراغ الجدول عند الإنشاء ومطابقة العدادات.
2. `test_grant_stores_in_first_slot`: منح أول صلاحية والتأكد من حجز الخانة 0.
3. `test_grant_full_rejected`: ملء كافة الخانات الـ 64 والتأكد من رفض الإضافة الـ 65 بإرجاع `CSpaceFull`.
4. `test_lookup_success`: فحص نجاح استرجاع الصلاحية بالنوع والحقوق.
5. `test_lookup_insufficient_rights`: رفض البحث إذا طلبت العملية حقوقاً تفوق الممنوح.
6. `test_lookup_target_success`: التأكد من مطابقة البحث الدقيق بالهدف المحدد (مثل IRQ 12).
7. `test_lookup_target_mismatch`: رفض استخدام صلاحية المقاطعة 1 لطلب المقاطعة 12.
8. `test_revoke_clears_slot`: التحقق من تفريغ الخانة وفشل البحث فور السحب.
9. `test_multiple_targets_same_type`: إدارة صلاحيات متعددة لنفس النوع بأهداف مختلفة دون تداخل.
10. `test_slot_reuse_after_revoke`: استعادة الخانة المسحوبة فوراً لصالح منح جديد.
11. `test_right_attenuation`: اشتقاق حقوق جزئية ورفض محاولات تصعيد الصلاحيات (`EscalationAttempt`).
12. `test_slot_counting`: فحص دقة عدادات الخانات المستخدمة والشاغرة بعد كل عملية.
13. `test_cspace_isolation`: التأكد من استقلالية جدولي عمليتين مختلفتين وعدم تداخل الصلاحيات.

---

## 🚀 كيفية الاختبار والتحقق

```bash
# تشغيل اختبارات الوحدة الـ 13 على الـ Host:
bash cap/test.sh

# تشغيل الإثباتات الرياضية الـ 5 بـ Kani:
bash cap/kani.sh

# حزم المكتبة مع ملف تكامل الكرنل (kernel/cap/mod.rs):
bash cap/pack.sh
```
