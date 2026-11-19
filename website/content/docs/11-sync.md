---
id: "sync"
order: 11
num: "11"
crate: "qet4_sync"
icon: "🔒"
title: "🔒 أقفال التزامن الذرية وحفظ المقاطعات (qet4_sync)"
subtitle: "Atomic Synchronization"
desc: "قفل الدوران SpinlockIrq الآمن لتعدد الأنوية SMP، تعطيل المقاطعات محلياً قبل حيازة القفل، ونمط RAII لتحرير تلقائي."
lead: "قفل الدوران SpinlockIrq الآمن لتعدد الأنوية SMP، تعطيل المقاطعات محلياً قبل حيازة القفل، ونمط RAII لتحرير تلقائي."
target: "sync.html"
tags:
  - "⚡ SMP Multi-Core Safety"
  - "🚫 Zero static mut"
  - "🛡️ RAII Lock Guard (Auto-Drop)"
  - "🔒 Preserves Interrupt Flag (IF)"
  - "📐 5/5 إثباتات رياضية بـ Kani"
  - "🧪 13/13 اختبار وحدة على الـ Host"
---

:::warning ⚠️ مصيدة الموت للقفل والمقاطعات (Self-Deadlock Hazard)
في برمجة النوى متعددة الأنوية (SMP)، يقع المطورون في مصيدة قاتلة: إذا حاز معالج على قفل دوار عادي (Spinlock) لتعديل جدول العمليات أو الذاكرة، ثم وصلت مقاطعة عتادية على نفس المعالج وحاول معالج المقاطعة حيازة نفس القفل... يدخل المعالج في دوران مفرغ للأبد (Self-Deadlock / Livelock) متجمداً عن العمل! لحل هذه المعضلة العتادية، تم ابتكار `SpinlockIrq<T>`: يقوم القفل بتعطيل المقاطعات محلياً `cli` وحفظ حالة سجل الأعلام `RFLAGS` **قبل الدوران على القفل**، ثم يستعيد الحالة السابقة بدقة عند خروج الحارس من النطاق (RAII Drop).
:::

## 1. الفلسفة المعمارية — الاستئصال التام لـ static mut (Zero Unsafe Globals)

                

في لغة Rust، يُعتبر `static mut` مصدراً خطيراً للـ Undefined Behavior (UB). في **Qet4**، حظرنا استخدام `static mut` في كافة أرجاء النواة؛ حيث يتم تغليف كافة الموارد المشتركة داخل `SpinlockIrq&lt;T&gt;` الذي يوفر الطفرة الداخلية الآمنة (Thread-Safe Interior Mutability) عبر العمليات الذرية `AtomicBool` وحاوية `UnsafeCell&lt;T&gt;`:

                
```rust:sync/src/spinlock.rs — بنية القفل الذري المحصن ضد المقاطعات
pub struct SpinlockIrq<T> {
    pub(crate) locked: AtomicBool,
    pub(crate) data:   UnsafeCell<T>,
}

// أمان التمرير والمشاركة بين الأنوية (SMP Thread-Safety)
unsafe impl<T: Send> Send for SpinlockIrq<T> {}
unsafe impl<T: Send> Sync for SpinlockIrq<T> {}

impl<T> SpinlockIrq<T> {
    /// حيازة القفل مع حفظ حالة المقاطعات وتعطيلها محلياً
    pub fn lock(&self) -> SpinlockIrqGuard<'_, T> {
        let flags: IrqFlags = unsafe { irq_save() };
        // الدوران الذري عبر دلالات Acquire
        while self.locked.swap(true, Ordering::Acquire) {
            core::hint::spin_loop();
        }
        SpinlockIrqGuard::new(self, flags)
    }

    /// محاولة حيازة غير حاجبة (Non-Blocking) بدون دوران
    pub fn try_lock(&self) -> Option<SpinlockIrqGuard<'_, T>> {
        let flags: IrqFlags = unsafe { irq_save() };
        if !self.locked.swap(true, Ordering::Acquire) {
            Some(SpinlockIrqGuard::new(self, flags))
        } else {
            unsafe { irq_restore(flags) };
            None
        }
    }
}
```

                

## 2. تجريد حارس القفل RAII والتحرير التلقائي (SpinlockIrqGuard)

                

لا يمكن لمطور النواة نسيان تحرير القفل بالخطأ؛ حيث يعتمد القفل على نمط RAII عبر هيكل `SpinlockIrqGuard` الذي ينفذ سمات `Deref` و `DerefMut` للوصول الشفاف والمباشر للبيانات:

                
```rust:sync/src/guard.rs — التحرير التلقائي واستعادة الأعلام
impl<T> Drop for SpinlockIrqGuard<'_, T> {
    fn drop(&mut self) {
        // [1] تحرير القفل الذري بدلالات Release
        self.lock.locked.store(false, Ordering::Release);
        // [2] استعادة حالة المقاطعات الأصلية (إعادة تمكين IF إذا كانت مفعلة)
        unsafe { irq_restore(self.flags) };
    }
}
```

                

## 3. التجريد العتادي بين Bare-Metal واختبارات الـ Host

                

تمتلك الحزمة تصميماً ذكياً يعزل أوامر الأسمبلي المباشرة:

                <ul class="rich-ul">
                    <li>**على العتاد المباشر (Bare Metal x86_64):** تستخدم الحزمة تعليمات الأسمبلي المضمنة `pushfq; pop {0}; cli` لحفظ الأعلام وتعطيل المقاطعات، و `push {0}; popfq` لاستعادتها بدقة.</li>
                    <li>**على بيئة المضيف (Host / Linux / Kani):** لأن تعليمة `cli` مخصصة لمستوى النواة Ring 0 ويحظرها نظام لينكس في فضاء المستخدم، توفر الحزمة محاكاة آمنة (Mock Architecture) تُعيد قيمة افتراضية دون استدعاء أي أسمبلي محظور، مما يسمح بتشغيل كافة اختبارات الوحدة وإثباتات Kani بسلاسة فائقة وسرعة خاطفة!</li>
                </ul>

                

## 4. التوثيق الشامل لكافة الدوال والوظائف (API & Functions Reference)

                

جدول يوضح كافة الدوال والمنهجيات البرمجية في حزمة `qet4_sync`:

                

| الوحدة البرمجية | الدالة أو المنهج (Signature) | الدور الهندسي والضمانات |
| --- | --- | --- |
| `spinlock.rs` | `pub const fn SpinlockIrq::new(val: T) -> Self` | إنشاء قفل دوّار جديد (`const fn` تتيح تهيئته كـ `static` آمن). |
| `spinlock.rs` | `pub fn SpinlockIrq::lock(&amp;self) -> SpinlockIrqGuard&lt;'_, T&gt;` | حيازة القفل: حفظ المقاطعات، تنفيذ `cli`، والدوران الذري حتى نيل القفل. |
| `spinlock.rs` | `pub fn SpinlockIrq::try_lock(&amp;self) -> Option&lt;SpinlockIrqGuard&lt;'_, T&gt;&gt;` | محاولة قفل غير حاجبة: استعادة المقاطعات فوراً وإرجاع `None` في حال الانشغال. |
| `spinlock.rs` | `pub fn SpinlockIrq::is_locked(&amp;self) -> bool` | استعلام تشخيصي سريع عن حالة القفل الذري (`Relaxed`). |
| `spinlock.rs` | `pub unsafe fn SpinlockIrq::get_unchecked(&amp;self) -> &amp;mut T` | وصول مباشر للبيانات في سياقات النواة أحادية المعالج قبل تفعيل الـ SMP. |
| `guard.rs` | `pub fn SpinlockIrqGuard::saved_flags(&amp;self) -> IrqFlags` | قراءة قيمة سجل الأعلام المحفوظة في الحارس للتحقق من سلامة حالة المقاطعات. |
| `cpu.rs` | `pub unsafe fn irq_save() -> IrqFlags` | حفظ حالة `RFLAGS` وتعطيل المقاطعات محلياً على المعالج. |
| `cpu.rs` | `pub unsafe fn irq_restore(flags: IrqFlags)` | استعادة حالة الأعلام السابقة وإعادة تفعيل المقاطعات إذا كانت مفعلة سابقاً. |

                

## 5. الضمانات الرياضية الخمس بـ Kani (Formal Invariants)

                

تم إثبات خمس خواص تزامن ذرية قطعية باستخدام **Kani Model Checker**:

                

| رقم الضمان | الاسم الرياضي | الصيغة والبرهان الرياضي الرسمي |
| --- | --- | --- |
| **I1** | **الاستبعاد المتبادل الحتمي (Mutual Exclusion Invariant)** | $$\text{is\_locked}() \implies \text{try\_lock}() \equiv \text{None}$$<br>استحالة حيازة القفل من مسارين في آن واحد؛ أي محاولة ثانية تفشل قطعياً طالما القفل محجوز. |
| **I2** | **صيانة حالة المقاطعات (Interrupt State Restoration)** | $$\text{guard}.\text{saved\_flags}() \equiv \text{flags}_{\text{pre-lock}} \land \text{drop}(\text{guard}) \implies \text{restored} \equiv \text{flags}_{\text{pre-lock}}$$<br>استعادة حالة المقاطعات السابقة بدقة دون تشويه علم تمكين المقاطعات (IF). |
| **I3** | **حتمية المحاولة غير الحاجبة (Deterministic Try-Lock)** | $$\text{locked} == \text{false} \implies \text{try\_lock}() = \text{Some} \quad \land \quad \text{locked} == \text{true} \implies \text{try\_lock}() = \text{None}$$<br>الدالة لا تدور أبداً وتتصرف بحتمية مطلقة وفق حالة الراية الذرية. |
| **I4** | **ثنائية الراية الذرية (Atomic Flag Invariance)** | $$\forall t: \quad \text{locked} \in \{\text{false}, \text{true}\}$$<br>الراية الذرية لا تتخذ أي حالة وسطية أو تالفة تحت أي ظرف من ظروف التزامن. |
| **I5** | **حتمية التحرير عند الخروج (Unlock on Drop Guarantee)** | $$\text{drop}(\text{guard}) \implies \text{is\_locked}() \equiv \text{false} \land \text{RecoveryRate} = 100\%$$<br>تحرير القفل واستعادة الأعلام مضمونة رياضياً بمجرد خروج الحارس من النطاق (Zero Leak). |
