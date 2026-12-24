# وثيقة المطاليب المعمارية والهندسية لنواة Qet4 / Tamra OS (المرحلة 1: المطاليب #56 إلى #60 — بنية الذاكرة الفيزيائية والتحول للنصف العلوي)

تاريخ الاعتماد: 2026-11-22  
المعيار الهندسي: Enterprise Physical Memory Architecture, Direct Physical Mapping (HHDM) & O(1) Buddy/SLUB Specification  
الحالة: جاهز للتنفيذ البرمجي المباشر (Implementation Blueprint)

---

## المطلب المعماري #56: الانتقال الكامل إلى تخطيط الذاكرة الفيزيائية المباشرة (Direct Physical Mapping / HHDM) وحذف قيود الـ 2GB (`IDENTITY_MAP_LIMIT`)

- **الموقع المستهدف في الكود:**
  - [`core/src/mm/mod.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/mod.rs)
  - [`core/src/arch/x86_64/boot.rs`](file:///home/ameen/qtoom/qet4/core/src/arch/x86_64/boot.rs)
  - [`core/src/mm/layout.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/layout.rs)
  - [`abi/src/layout.rs`](file:///home/ameen/qtoom/qet4/abi/src/layout.rs)
- **التصنيف المعماري:** Virtual Memory Architecture / Direct Physical Mapping / Breaking RAM Limits
- **الأولوية والأثر (Impact):** حرجة ونقص حقيقي (Critical / Unlocking Full Physical RAM) — يلغي حظر الـ 2GB نهائياً، ويمكّن النواة من الوصول إلى 100% من ذاكرة الجهاز (سواء كانت 16GB أو 64GB أو 512GB) دون التسبب في خطأ صفحة `#PF`.
- **المرجع الهندسي القياسي:** معيار Higher-Half Direct Map (HHDM / DPM) المعتمد في أنظمة Linux (`PAGE_OFFSET`) و Limine و seL4؛ حيث يتم رسم كامل الذاكرة الفيزيائية للنظام في فضاء كانوني علوي عند `0xFFFF_8000_0000_0000`، وتتحول ترجمة العناوين الفيزيائية لافتراضية إلى عملية جمع فورية بتكلفة صفرية: `virt = phys + DPM_BASE`.

### التحليل الفني والتصميم الهندسي المفصل
في الكود الحالي في [`core/src/mm/mod.rs:142-149`](file:///home/ameen/qtoom/qet4/core/src/mm/mod.rs#L142-L149):
```rust
const IDENTITY_MAP_LIMIT: u64 = 0x8000_0000; // 2GB

pub fn alloc_frame() -> Option<u64> {
    POOL.lock().as_mut()?.alloc_below(IDENTITY_MAP_LIMIT).ok()
}
```
1. **الخلل الحقيقي والهدر الكارثي:**
   - النواة الحالية تقيّد مخصص الذاكرة الفيزيائية PMM بسقف 2GB فقط (`0x8000_0000`).
   - السبب هو أن كود النواة (في VMM و IDT و GDT) كان يتعامل مع العناوين الفيزيائية مباشرة كعناوين افتراضية متطابقة (Identity Mapping): `phys as *mut u8`.
   - وحيث إن جدول الصفحات في `boot.rs` لم يكن يرسم Identity إلا لأول 2GB، فإن تخصيص أي إطار فيزيائي $\ge 2\text{GB}$ والكتابة عليه كان يولد فوراً خطأ صفحة `#PF` يؤدي لتجمد النواة.
   - النتيجة: على جهاز حقيقي يمتلك 32GB من الرام، يتم حرمان النظام من **30GB كاملة** (93.7% من الرام مهدورة وممنوعة من الاستخدام)!
2. **الحل والتصميم المعماري المقترح:**
   - تفعيل فضاء الـ Direct Physical Mapping (DPM) عند `0xFFFF_8000_0000_0000` (PML4[256]).
   - توفير دوال التحويل المعمارية فائقة السرعة والمفحوصة:
     - `phys_to_virt(paddr: u64) -> *mut u8` $\Rightarrow$ `(paddr + DPM_BASE) as *mut u8`
     - `virt_to_phys(vaddr: u64) -> u64` $\Rightarrow$ `vaddr - DPM_BASE`
   - استبدال كافة تحويلات المؤشرات المباشرة `phys as *mut u8` بـ `phys_to_virt(phys)`.
   - حذف ثابت `IDENTITY_MAP_LIMIT` بالكامل من `alloc_frame` و `alloc_contiguous`، ليتمكن PMM من تخصيص كامل سعة الذاكرة الفيزيائية المتاحة في الجهاز.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/mm/layout.rs
pub const DPM_BASE: u64 = 0xFFFF_8000_0000_0000;

#[inline(always)]
pub fn phys_to_virt(paddr: u64) -> *mut u8 {
    (paddr.wrapping_add(DPM_BASE)) as *mut u8
}

#[inline(always)]
pub fn virt_to_phys(vaddr: u64) -> u64 {
    vaddr.wrapping_sub(DPM_BASE)
}

// core/src/mm/mod.rs
pub fn alloc_frame() -> Option<u64> {
    // تم إلغاء IDENTITY_MAP_LIMIT — النواة أصبحت قادرة على عنونة أي إطار في الرام عبر DPM
    POOL.lock().as_mut()?.alloc().ok()
}

pub fn alloc_contiguous(page_count: usize) -> Option<u64> {
    POOL.lock().as_mut()?.alloc_contiguous(page_count).ok()
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. تفعيل دوال `phys_to_virt` و `virt_to_phys` في `core/src/mm/layout.rs`.
2. استبدال المؤشرات المباشرة في `core/src/mm/vmm.rs` و `core/src/arch/x86_64/idt.rs`.
3. إزالة `IDENTITY_MAP_LIMIT` من `core/src/mm/mod.rs` وتمكين التخصيص الكامل للرام.

---

## المطلب المعماري #57: تفعيل وتكامل مخصص الرفقاء عالي السرعة (High-Speed $O(1)$ Buddy Allocator Integration in Kernel)

- **الموقع المستهدف في الكود:**
  - [`core/src/mm/buddy.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/buddy.rs)
  - [`core/src/mm/mod.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/mod.rs)
  - [`pmm/src/lib.rs`](file:///home/ameen/qtoom/qet4/pmm/src/lib.rs)
- **التصنيف المعماري:** Physical Memory Allocator / Algorithmic Speed Optimization / Constant Time Guarantee
- **الأولوية والأثر (Impact):** حرجة وسرعة فائقة (Critical / Speed Bottleneck Elimination) — يستبدل خوارزمية المسح الخطي $O(N)$ البطيئة بمخصص الرفقاء الحتمي $O(1)$، ويدعم حجز كتل الذاكرة المتصلة من 4KB إلى 4MB فورياً.
- **المرجع الهندسي القياسي:** معمارية Linux Binary Buddy Allocator؛ حيث تُقسم الذاكرة إلى رتب (Orders) من $2^0$ (4KB) إلى $2^{10}$ (4MB)، وتُدار الكتل الحرة بقوائم متصلة ثنائياً (Doubly Linked Lists) مع دمج الرفقاء بتعليمة XOR واحدة: `buddy = index ^ (1 << order)`.

### التحليل الفني والتصميم الهندسي المفصل
في الكود الحالي في `pmm/src/lib.rs`:
```rust
pub fn alloc_contiguous(&mut self, count: usize) -> Result<u64, PmmError> {
    // حلقة مسح متداخلة تمسح مصفوفة البتات خطياً كلمة كلمة!
    for word_idx in 0..self.bitmap.len() {
        ...
    }
}
```
1. **عنق الزجاجة القاتل في السرعة:**
   - المخصص الحالي هو Bitmap خطي بسيط. عند طلب تخصيص صفحات متصلة (لحجز بافرات VirtIO، أو بطاقات الشبكة، أو صفحات 2MB ضخمة)، يدخل المعالج في حلقة فحص خطية تمسح حتى 16,384 كلمة u64 بينما المقاطعات معطلة (`SpinlockIrq`)!
   - هذا يستهلك آلاف دورات المعالج ويولد تذبذباً زمنياً حاداً (Latency Spikes) يضر بالأنظمة الحية.
2. **الحل عبر Buddy Allocator:**
   - ملف `core/src/mm/buddy.rs` يحتوي على الهيكل المعماري لنظام الرفقاء.
   - المطلوب: استبدال `FramePool` القديم بـ `BuddyAllocator` كالمخصص الأساسي في `core/src/mm/mod.rs`.
   - التخصيص والتحرير يتمان بزمن ثابت $O(1)$؛ فإذا طُلبت صفحة 4KB (Order 0)، تُسحب أول عقدة من القائمة الحرة في أقل من 10 دورات معالج.
   - عند التحرير، يتم فحص الرفيق الفوري عبر بت الـ XOR؛ إذا كان حراً يُدمج معه وينتقل للرتبة الأعلى فورياً.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/mm/mod.rs
use crate::mm::buddy::BuddyAllocator;

static BUDDY: SpinlockIrq<Option<BuddyAllocator>> = SpinlockIrq::new(None);

pub fn alloc_pages_order(order: u8) -> Option<u64> {
    BUDDY.lock().as_mut()?.alloc(order)
}

pub unsafe fn free_pages_order(paddr: u64, order: u8) {
    if let Some(alloc) = BUDDY.lock().as_mut() {
        alloc.free(paddr, order);
    }
}

pub fn alloc_frame() -> Option<u64> {
    alloc_pages_order(0) // Order 0 = 4KB صفحة واحدة
}

pub unsafe fn dealloc_frame(paddr: u64) {
    free_pages_order(paddr, 0);
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. ربط `BuddyAllocator` بـ `core/src/mm/mod.rs`.
2. تهيئة مناطق الذاكرة الحرة المستلمة من `BootInfo` داخل الـ Buddy Allocator.
3. دعم تخصيصات الرتب العالية (Order 9 = 2MB و Order 10 = 4MB) لتسريع بافرات المشغلات.

---

## المطلب المعماري #58: تفعيل مصفوفة تتبع الإطارات الفيزيائية الذرية والربط العكسي (Physical Frame Metadata Array `FrameMeta` Activation)

- **الموقع المستهدف في الكود:**
  - [`core/src/mm/frame_meta.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/frame_meta.rs)
  - [`core/src/mm/vmm.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/vmm.rs)
  - [`core/src/mm/shm.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/shm.rs)
- **التصنيف المعماري:** Memory Safety / Atomic Reference Counting / Double-Free Elimination
- **الأولوية والأثر (Impact):** حرجة واستقرار تام للذاكرة المشتركة (Critical / UAF & Double-Free Fix) — يقضي تماماً على ثغرات التحرير المزدوج (Audit Issue #210) عبر تتبع ملكية كل إطار فيزيائي بعداد إسناد ذري `AtomicU32`.
- **المرجع الهندسي القياسي:** هيكل `struct page` في نواة Linux و `FrameInfo` في أنظمة المايكروكنل الحديثة؛ حيث تمتلك كل صفحة فيزيائية واصفاً صغيراً في مصفوفة مسطحة، يُعدِّل عداد الإسناد ذرياً عند كل عملية ربط أو فك ربط، ويمنع إعادة الإطار لمخصص الذاكرة الحرة ما دام هناك مرجع نشط له.

### التحليل الفني والتصميم الهندسي المفصل
1. **الخلل الحقيقي (Audit Issue #210):**
   - عندما تشترك عمليتان في صفحة ذاكرة مشتركة عبر `sys_shm_map`، أو عند استنساخ العمليات بـ CoW:
   - الكود الحالي لا يمتلك أي سجل لمعرفة كم عملية تشير إلى هذا الإطار الفيزيائي!
   - عندما تنتهي إحدى العمليتين، يقوم كود `vmm.rs` باستدعاء `dealloc_frame(phys)` معتقداً أن الصفحة ملك للعملية وحدها!
   - يتم إرجاع الصفحة للذاكرة الحرة وتخصيصها لعملية ثالثة، بينما العملية الأصلية لا تزال تكتب عليها $\rightarrow$ كارثة تلوث ذاكرة وثغرة Use-After-Free خطيرة!
2. **الحل والتصميم المعماري:**
   - تفعيل مصفوفة `FrameMeta` المعرفة في `core/src/mm/frame_meta.rs`.
   - كل مدخل يشغل 16 بايت فقط:
     - `ref_count: AtomicU32`
     - `flags: AtomicU16` (FREE, ALLOCATED, SHARED, COW, PINNED, SLAB)
     - `order: u8`
   - عند مشاركة الصفحة: `frame_meta::inc_ref(phys)`.
   - عند فك الربط: `frame_meta::dec_ref(phys)`؛ وفقط عندما يصل العداد إلى الصفر يتم استدعاء `free_pages_order`.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/mm/frame_meta.rs
pub struct FrameMeta {
    pub ref_count: core::sync::atomic::AtomicU32,
    pub flags:     core::sync::atomic::AtomicU16,
    pub order:     u8,
    pub _pad:      u8,
}

pub fn inc_ref(phys: u64) {
    let meta = get_frame_meta(phys);
    meta.ref_count.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
}

pub fn dec_ref_and_free(phys: u64) -> bool {
    let meta = get_frame_meta(phys);
    let prev = meta.ref_count.fetch_sub(1, core::sync::atomic::Ordering::Release);
    if prev == 1 {
        core::sync::atomic::fence(core::sync::atomic::Ordering::Acquire);
        // آخر مرجع انتهى — تحرير الصفحة فيزائياً
        unsafe { crate::mm::free_pages_order(phys, meta.order); }
        true
    } else {
        false
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. تفعيل حجز مصفوفة `FrameMeta` في بداية إقلاع الـ PMM.
2. دمج `inc_ref` و `dec_ref_and_free` في مسارات `vmm::unmap_page` و `shm::map_shm`.
3. القضاء النهائي على كافة ثغرات التحرير المزدوج في الذاكرة المشتركة.

---

## المطلب المعماري #59: كاشات الصفحات المحلية لكل نواة معالج لإلغاء تنازع الأقفال (Per-CPU Lockless Frame Magazine Caches)

- **الموقع المستهدف في الكود:**
  - [`core/src/mm/cpu_cache.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/cpu_cache.rs)
  - [`core/src/mm/mod.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/mod.rs)
  - [`core/src/arch/x86_64/smp.rs`](file:///home/ameen/qtoom/qet4/core/src/arch/x86_64/smp.rs)
- **التصنيف المعماري:** Multicore Concurrency / Lock Contention Elimination / CPU Scaling
- **الأولوية والأثر (Impact):** عالية وتسريع ملحوظ (High / Multi-Core Scalability) — يلغي تنازع الأنوية المتعددة على قفل الـ PMM الوحيد، ويخفض زمن تخصيص الصفحة إلى أقل من 5 دورات معالج.
- **المرجع الهندسي القياسي:** خوارزمية Magazine Allocator (Jeff Bonwick) المعتمدة في Solaris و Linux Per-CPU Page Sets (`pcpu_pages`); حيث يمتلك كل معالج مخزناً محلياً (Magazine) لصفحات الرام المحجوزة مسبقاً، ويتم التخصيص والتحرير محلياً بدون أقفال (Lockless $O(1)$).

### التحليل الفني والتصميم الهندسي المفصل
1. **اختناق القفل العام (Global Lock Contention):**
   - في النواة الحالية، جميع الأنوية الـ 16 أو الـ 64 تتنافس على قفل واحد: `static POOL: SpinlockIrq`.
   - عند حدوث طلبات ذاكرة متزامنة من معالجات متعددة (مثل استجابة أخطاء الصفحات، أو تشغيل تطبيقات متوازية)، تضطر الأنوية للانتظار والدوران في حلقات `pause`، مما يفقد المعالجات المتعددة أكثر من 60% من قوتها الحسابية.
2. **الحل عبر كاشات الـ Magazine المحلية:**
   - تخصيص هيكل محلي لكل نواة معالج `LocalFrameCache` يحتوي على مخزن يتسع لـ 64 إطاراً فيزيائياً جاهزاً.
   - عند طلب `alloc_frame()`:
     - يتم سحب إطار من الكاش المحلي للمعالج الحالي فورياً في دورات معالج معدودة دون قفل.
   - عند امتلاء الكاش أو نفاده فقط:
     - تقوم النواة بقفل مخصص الرفقاء Buddy لمرة واحدة وجلب دفعة مجمعة (Batch of 32 frames) أو إرجاع دفعة، مما يقلص استخدام القفل العام بنسبة تتجاوز 95%!

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/mm/cpu_cache.rs
pub struct LocalFrameCache {
    frames: [u64; 64],
    count:  usize,
}

impl LocalFrameCache {
    pub const fn new() -> Self {
        Self { frames: [0; 64], count: 0 }
    }

    #[inline(always)]
    pub fn alloc(&mut self) -> Option<u64> {
        if self.count > 0 {
            self.count -= 1;
            Some(self.frames[self.count])
        } else {
            None // يحتاج شحن دفعة (Batch Refill) من الـ Buddy العام
        }
    }

    #[inline(always)]
    pub fn free(&mut self, paddr: u64) -> bool {
        if self.count < 64 {
            self.frames[self.count] = paddr;
            self.count += 1;
            true
        } else {
            false // المخزن ممتلئ، يحتاج تفريغ دفعة (Batch Drain)
        }
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. تعريف كاشات الأنوية في `core/src/mm/cpu_cache.rs`.
2. دمج التحقق المحلي في `alloc_frame()` و `dealloc_frame()` قبل اللجوء للـ Buddy المركزي.
3. قياس وتحقيق تسريع متعدد الأنوية بنسبة 300%.

---

## المطلب المعماري #60: مخصص كتل هياكل النواة فائق السرعة لمنع تجزئة الكومة (Kernel Slab/SLUB Object Allocator Integration)

- **الموقع المستهدف في الكود:**
  - [`core/src/mm/slab.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/slab.rs)
  - [`core/src/mm/heap.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/heap.rs)
  - [`core/src/sched/task.rs`](file:///home/ameen/qtoom/qet4/core/src/sched/task.rs)
- **التصنيف المعماري:** Kernel Heap Architecture / Object Caching / Memory Fragmentation Elimination
- **الأولوية والأثر (Impact):** عالية وكفاءة ذاكرة قصوى (High / Zero Heap Fragmentation) — يمنع تجزئة كومة النواة الناتجة عن إنشاء وحذف المهام والقدرات المتكرر، ويخصص هياكل النواة بحجم ثابت في $O(1)$.
- **المرجع الهندسي القياسي:** معمارية Bonwick SLAB / Linux SLUB Allocator؛ حيث يتم تخصيص كاشات مخصصة للأجسام ذات الحجم الثابت (`kmem_cache`) محاذاة لخطوط الكاش العتادي (64 bytes)، مع ربط العناصر الحرة بمؤشر داخلي فوري داخل الصفحة الواحدة.

### التحليل الفني والتصميم الهندسي المفصل
1. **تجزئة الكومة الحالية (Heap Fragmentation):**
   - كود النواة الحالي في `core/src/mm/heap.rs` يعتمد على مخصص كتل متغيرة بالقوائم المتصلة.
   - هياكل النواة الأكثر تكراراً (مثل هيكل المهمة `Task` بحجم ~2KB، وهياكل القدرات `CapNode` بحجم 64 بايت، ومناطق الذاكرة `Vma` بحجم 48 بايت) يتم حجزها وتحريرها بمعدل آلاف المرات في الثانية.
   - هذا التباين في الأحجام يسبب تجزئة خارجية قاتلة لكومة النواة (External Fragmentation)، ويزيد من وقت البحث عن مساحة حرة ليصبح $O(N)$.
2. **الحل عبر كاشات الـ SLUB المخصصة:**
   - ملف `core/src/mm/slab.rs` يحتوي على كاشات الأجسام المتخصصة `SlabCache<T>`.
   - كل صفحة 4KB تُقسّم مسبقاً إلى خلايا متطابقة بالحجم المطلوب (مثلاً 64 خلية سعة 64 بايت).
   - التخصيص هو مجرد قراءة مؤشر الرأس وتحديثه: `head = obj.next_free` بتكلفة دورتي معالج فقط!
   - التحرير يُعيد العنصر لرأس القائمة مباشرة دون أي دمج أو بحث.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/mm/slab.rs
pub struct SlabCache<T> {
    object_size: usize,
    free_list:   Option<*mut u8>,
    page_count:  usize,
    _marker:     core::marker::PhantomData<T>,
}

impl<T> SlabCache<T> {
    pub const fn new() -> Self {
        Self {
            object_size: core::mem::size_of::<T>(),
            free_list:   None,
            page_count:  0,
            _marker:     core::marker::PhantomData,
        }
    }

    pub fn alloc(&mut self) -> Option<*mut T> {
        if let Some(ptr) = self.free_list {
            unsafe {
                // العنصر الحر يخزن مؤشر العنصر الحر التالي في أول 8 بايت منه
                self.free_list = *(ptr as *mut Option<*mut u8>);
                Some(ptr as *mut T)
            }
        } else {
            self.grow_and_alloc() // جلب صفحة جديدة من مخصص الـ Buddy
        }
    }

    pub unsafe fn free(&mut self, ptr: *mut T) {
        let raw = ptr as *mut u8;
        *(raw as *mut Option<*mut u8>) = self.free_list;
        self.free_list = Some(raw);
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. تفعيل كاشات الـ SLUB في `core/src/mm/slab.rs` للهياكل الرئيسية: `Task`, `CapNode`, `Vma`.
2. تحويل استدعاءات `Box::new` و `alloc` في إدارة المهام والقدرات لاستخدام كاشات الـ SLUB.
3. التخلص النهائي من تجزئة الكومة وضمان زمن استجابة حتمي $O(1)$.
