---
title: "نواة بلا متغيرات عامة: كيف قضينا على static mut وحروب الذاكرة في Ring 0؟"
slug: "zero-global-statics"
date: "2026-11-15"
author: "فريق هندسة نواة كيت4"
tag: "core"
tag_label: "معمارية النواة"
icon: "🔒"
reading_time: "5 دقائق"
tags:
  - Rust
  - Ring 0
  - Concurrency
  - SpinlockIrq
desc: "دراسة معمارية تفصيلية لكيفية بناء نواة صغرى خالية 100% من المتغيرات العامة الخطرة، وتمرير الحالات كمعاملات صريحة مدعومة بأقفال SpinlockIrq المحلية."
---

تعتبر المتغيرات العامة القابلة للتغيير (`static mut`) في بيئة النواة بمثابة "القنبلة الموقوتة" الأكثر خطورة وشهرة في تاريخ أنظمة التشغيل. ففي أنظمة مثل لينكس وملايين أسطر كود لغة C، تنتشر مئات المتغيرات العامة التي تتشاركها جميع الأنوية؛ مما يضطر المهندسين لوضع أقفال متداخلة تولد اختناقات كارثية (Lock Contention) أو سباقات خفية بين خيوط المعالجة.

عندما بدأنا تصميم **نواة كيت4 (Qet4 Microkernel)**، وضعنا قاعدة حاسمة غير قابلة للنقاش: **الصفر المطلق في المتغيرات العامة (Zero Global Statics)**.

---

## 1. المعضلة التاريخية لـ static mut في النوى الأحادية

في النواة الأحادية التقليدية، عندما يحتاج معالج إلى تخصيص صفحة ذاكرة أو تسجيل مقاطعة، فإنه يصل إلى كائن عالمي موحد:

```c:monolithic_kernel.c
// النمط الكارثي التقليدي: حالة عامة مشتركة بين كافة الأنوية
static spinlock_t global_pmm_lock;
static page_frame_t* global_free_list = NULL;

void* allocate_page(void) {
    spin_lock(&global_pmm_lock);
    // إذا حدثت مقاطعة عتادية هنا تحاول التخصيص، يحدث Deadlock فوري!
    void* p = pop_frame(&global_free_list);
    spin_unlock(&global_pmm_lock);
    return p;
}
```

هذا النمط يعاني من ثلاث مشاكل قاتلة:
1. **اختناق القفل (Lock Contention):** في المعالجات ذات الـ 64 أو 128 نواة، تقضي الأنوية وقتاً هائلاً في انتظار تحرير القفل العام.
2. **الجمود الميت مع المقاطعات (Deadlocks with Interrupts):** إذا أخذ المعالج القفل ثم باغتته مقاطعة عتادية (IRQ) حاولت الوصول لنفس المتغير، يتجمد النظام كلياً.
3. **صعوبة الاختبار والتحقق الرياضي:** يستحيل إثبات صحة دالة رياضياً طالما أنها تعتمد على حالة خفية مخزنة خارج مدخلاتها المباشرة.

---

## 2. فلسفة كيت4: تمرير الحالة الصريحة (Explicit State Passing)

في كيت4، لا تملك أي حزمة (Crate) متغيراً عاماً واحداً. فكيف تدير النواة الذاكرة والمقاطعات والمجدول؟

الحل هو **التصميم النقي (Pure Functional State Transfer)**؛ فكل مدير أو مخصص يُنشأ ككائن مستقل، وتُمرر مراجع صريحة ومحمية له:

```rust:qet4_pmm/src/lib.rs
// في نواة كيت4: هيكل PmmManager نقي تماماً بلا أي static mut
pub struct PmmManager<'a> {
    bitmap: &'a mut [u64],
    total_frames: usize,
    free_frames: usize,
}

impl<'a> PmmManager<'a> {
    pub const fn new(bitmap: &'a mut [u64], total_frames: usize) -> Self {
        Self {
            bitmap,
            total_frames,
            free_frames: total_frames,
        }
    }

    #[inline]
    pub fn allocate_frame(&mut self) -> Result<PhysAddr, PmmError> {
        // خوارزمية نقية ذات تعقيد O(1) تعتمد فقط على المدخلات الصريحة
        let idx = self.find_first_free_tzcnt()?;
        self.mark_used(idx);
        Ok(PhysAddr::from_frame_index(idx))
    }
}
```

---

## 3. حماية التزامن بأقفال SpinlockIrq المحلية

لمنع أي تصادم بين الأنوية المتعددة ومقاطعات العتاد، صممنا أقفال `SpinlockIrq` في حزمة `qet4_sync`. لا تعتمد هذه الأقفال على أي حالة عامة؛ بل تقوم بتعطيل مقاطعات النواة المحلية وحفظ سجل `RFLAGS` على المكدس (Stack) الخاص بالمعالج مباشرة قبل الدخول في المنطقة الحرجة:

```rust:core/src/sync/spinlock_irq.rs
pub struct SpinlockIrq<T> {
    lock: Spinlock<T>,
}

impl<T> SpinlockIrq<T> {
    pub fn lock(&self) -> SpinlockIrqGuard<'_, T> {
        // 1. تعطيل المقاطعات محلياً وحفظ الحالة على مكدس الاستدعاء الحالي
        let rflags = cpu::disable_interrupts_save();
        // 2. حيازة القفل الذري
        let guard = self.lock.lock();
        SpinlockIrqGuard { guard, rflags }
    }
}
```

عند خروج الـ Guard من النطاق (Scope)، يتم تحرير القفل تلقائياً وإعادة `RFLAGS` إلى قيمتها السابقة، مما يضمن استحالة حدوث Deadlock مع مقاطعات العتاد.

---

## 4. النتائج المعمارية الملموسة

بفضل تطبيق قاعدة "الصفر المطلق في المتغيرات العامة"، حققت نواة كيت4 ما يلي:
- **إثبات رياضي رسمي 100%:** استطاع محرك Kani اختبار خوارزميات `qet4_pmm` و `qet4_heap` و `qet4_cap` رياضياً على حواسيب المطورين خارج بيئة العتاد المجرد، لأن كل دالة لا تعتمد إلا على المعاملات الممررة إليها.
- **انعدام سباقات البيانات (Data Races):** لم يُسجل خطأ تزامن واحد في مصفوفة الجدولة وإدارة الذاكرة.
- **إمكانية إعادة التشغيل والعزل:** يمكن إنشاء وإسقاط مديري الذاكرة في فضاءات معزولة دون ترك أي أثر في الذاكرة المشتركة.
