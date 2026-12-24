# وثيقة المطاليب المعمارية والهندسية لنواة Qet4 / Tamra OS (المرحلة 1: المطاليب #36 إلى #40)

تاريخ الاعتماد: 2026-11-22  
المعيار الهندسي: seL4 Microkernel Architecture & High-Performance Memory Subsystems  
الحالة: جاهز للتنفيذ البرمجي المباشر (Implementation Blueprint)

---

## المطلب المعماري #36: دعم الصفحات الضخمة 2MB في فضاء الذاكرة الافتراضية (VMM 2MB Huge Pages Architecture)

- **الموقع المستهدف في الكود:**
  - [`core/src/mm/vmm.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/vmm.rs)
  - [`core/src/mm/layout.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/layout.rs)
  - [`core/src/syscall/mmap.rs`](file:///home/ameen/qtoom/qet4/core/src/syscall/mmap.rs)
- **التصنيف المعماري:** Virtual Memory Optimization / TLB Efficiency / High-Throughput Memory Mapping
- **الأولوية والأثر (Impact):** عالية جداً (High / Approved Feature) — يقلص ضغط كاشات الترجمة المعمارية (TLB Footprint) بمقدار 512 ضعفاً، ويضاعف سرعة الوصول للذاكرة في مصفوفات الرام الكبيرة والذاكرة المشتركة والبافرات الرسومية.
- **المرجع الهندسي القياسي:** مواصفات معمارية x86_64 Long Mode Paging (Section 4.5: 2MB Page Translation via Page Directory Entry Bit 7 `PS=1`) ومعايير Linux HugeTLB؛ حيث يتم إنهاء ترجمة العنوان عند مستوى Page Directory (PD) مباشرة دون الحاجة لجدول الصفحات الأدنى (PT)، مما يوفر استهلاك 512 مدخلاً في كاش المعالج TLB لكل صفحة ضخمة واحدة.

### التحليل الفني والتصميم الهندسي المفصل
في الكود الحالي لـ `core/src/mm/vmm.rs`:
1. يدعم مدير الذاكرة فقط الصفحات الصغيرة التقليدية بحجم 4KB عبر نزول المستويات الأربعة كاملة: `PML4 -> PDPT -> PD -> PT`.
2. لرسم مساحة ذاكرة بحجم 1GB (مثل الذاكرة المشتركة بين العمليات، أو كاشات الملفات، أو البافر الرسومي Framebuffer):
   - تضطر النواة لإنشاء وحجز **262,144 صفحة جدول PT وسيطة**!
   - تستهلك النواة ميجابايتات عديدة من الذاكرة الفيزيائية فقط لتخزين هياكل جداول الصفحات.
   - يتشتت كاش الـ TLB في المعالج، وتتعرض كل عملية قراءة/كتابة لعقوبة بطء تسمى `TLB Miss` تستغرق عشرات الدورات المعالجة.
3. مع الصفحات الضخمة (2MB Huge Pages)، يغطي مدخل واحد في جدول الـ PD نفس المساحة التي كانت تتطلب 512 مدخلاً، مما يجعل ترجمة العناوين تتم بسرعة البرق.

**مواصفات التصميم المعماري المقترح:**
1. **وسم بت الصفحة الضخمة المعماري (`PTE_HUGE = 1 << 7`):**
   - عند توجيه أمر الرسم لعنوان محاذى لـ 2MB (`vaddr % 2MB == 0`) وحجم يقبل القسمة على 2MB:
     - يتم ضبط البت 7 (`PS - Page Size`) في مدخل جدول الـ PD.
     - يتم توجيه العنوان الفيزيائي مباشرة لكتلة 2MB فيزيائية متصلة محجوزة من الـ Buddy Allocator (Order 9).
     - يتم تجاوز تخصيص جدول الـ PT الأدنى بالكامل، مما يوفر 4KB من ذاكرة النواة لكل 2MB مرسومة.
2. **الشفافية في نداءات النظام (`MAP_HUGE_2MB`):**
   - تزويد نداء `sys_mmap` براية `MAP_HUGE_2MB` لتمكين خدمات المستخدم من طلب صفحات 2MB عند الحاجة لأداء فائق.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/mm/vmm.rs
pub const PAGE_HUGE_2MB: u64 = 1 << 7; // بت الصفحة الضخمة في مستوى PD

pub unsafe fn map_huge_2mb_page(cr3: u64, vaddr: u64, paddr: u64, flags: u64) -> Result<(), &'static str> {
    if vaddr % (2 * 1024 * 1024) != 0 || paddr % (2 * 1024 * 1024) != 0 {
        return Err("EINVAL: Unaligned 2MB virtual or physical address");
    }

    let pml4_idx = ((vaddr >> 39) & 0x1FF) as usize;
    let pdpt_idx = ((vaddr >> 30) & 0x1FF) as usize;
    let pd_idx   = ((vaddr >> 21) & 0x1FF) as usize;

    // النزول لمستوى PD عبر الدالة الوسيطة مع حجز الجداول إن لم تكن موجودة
    let pd_table = get_or_create_pd_table(cr3, pml4_idx, pdpt_idx)?;

    // رسم الصفحة الضخمة 2MB مباشرة في جدول PD مع تفعيل بت PS (Bit 7)
    let entry = paddr | flags | PAGE_HUGE_2MB | PAGE_PRESENT;
    (*pd_table)[pd_idx] = entry;

    // إبطال الكاش TLB للصفحة الضخمة
    core::arch::asm!("invlpg [{}]", in(reg) vaddr, options(nostack, preserves_flags));
    Ok(())
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. إضافة ثابت `PAGE_HUGE_2MB = 1 << 7` في `core/src/mm/layout.rs`.
2. بناء دالة `map_huge_2mb_page` داخل `core/src/mm/vmm.rs`.
3. تعديل `map_framebuffer` لاستخدام صفحات 2MB الضخمة وتسريع الرسم الرسومي.

---

## المطلب المعماري #37: تحرير قيود سعة الذاكرة الفيزيائية وكسر حاجز 4GB (Breaking 4GB PMM Barrier & Dynamic Memory Range Mapping)

- **الموقع المستهدف في الكود:**
  - [`core/src/mm/mod.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/mod.rs)
  - [`core/src/mm/pmm.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/pmm.rs)
  - [`pmm/src/lib.rs`](file:///home/ameen/qtoom/qet4/pmm/src/lib.rs)
- **التصنيف المعماري:** Physical Memory Scalability / Memory Capacity Expansion / Enterprise Server Support
- **الأولوية والأثر (Impact):** حرجة للغاية ونقص حقيقي (Critical / Major Deficiency) — يكسر السقف الصلب المتعسف في الكود الحالي الذي يتجاهل أي ذاكرة تتجاوز 4GB، ويمكّن Qet4 من إدارة حتى 512GB من الذاكرة الفيزيائية بسلاسة.
- **المرجع الهندسي القياسي:** معيار إدارة الذاكرة الفيزيائية في أنظمة x86_64 64-bit الحديثة؛ حيث يُحظر تقييد الذاكرة الفيزيائية بحدود 32-bit القديمة، بل يتم قراءة كامل خريطة الذاكرة الفيزيائية من الفيرموير (UEFI GetMemoryMap) وتخصيص مساحة الـ Bitmap أو شجرة الرفقاء ديناميكياً لتغطية كامل الرام المتوفر.

### التحليل الفني والتصميم الهندسي المفصل
في الكود الحالي في [`core/src/mm/mod.rs:28-35`](file:///home/ameen/qtoom/qet4/core/src/mm/mod.rs#L28-L35):
1. **السقف الثابت المتعسف (4GB Hardcoded Ceiling):**
   ```rust
   const MAX_PAGES: usize = 1_048_576; // 1M صفحة × 4KB = 4GB بالضبط!
   static mut BITMAP: [u64; BITMAP_WORDS] = [0u64; BITMAP_WORDS];
   ```
2. **الكارثة:** إذا شُغّل النظام على حاسوب شخصي به 16GB RAM أو سيرفر به 64GB RAM، فإن PMM يتوقف تماماً عند الإطار رقم 1,048,575، ويتجاهل ويسقط ما بين **75% إلى 94% من ذاكرة الجهاز الحقيقية** في الفراغ!
3. النظام حالياً يعامل الأجهزة كأنها تعمل بمعالجات 32-bit قديمة رغم كونه نظام تشغيل 64-bit بالكامل!

**مواصفات التصميم المعماري المقترح:**
1. **تحديد سعة الذاكرة القصوى ديناميكياً عند الإقلاع:**
   - يقرأ `pmm_init` أكبر عنوان فيزيائي متاح (`max_phys_addr`) من سجلات `BootInfo.regions`.
   - يتم احتساب عدد الإطارات الحقيقي: `total_frames = max_phys_addr / PAGE_SIZE`.
2. **وضع جدول الـ PMM في الذاكرة المتاحة:**
   - بدلاً من مصفوفة `static mut` ثابتة محدودة بـ 128KB، يتم وضع مصفوفة التتبع في أول صفحات حرة يعثر عليها البوتلودر بعد انتهاء كود النواة مباشرة.
   - دعم كامل لمدى عنونة فيزيائي يصل إلى 512GB (يتطلب 16MB من الرام فقط لتتبع 512GB كاملة).

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/mm/mod.rs
pub struct DynamicPmmTracker {
    pub base_bitmap_ptr: *mut u64,
    pub total_words:     usize,
    pub max_frames:      usize,
    pub highest_paddr:   u64,
}

pub static mut PMM_TRACKER: DynamicPmmTracker = DynamicPmmTracker {
    base_bitmap_ptr: core::ptr::null_mut(),
    total_words:     0,
    max_frames:      0,
    highest_paddr:   0,
};

pub unsafe fn init_dynamic_pmm(boot_info: &BootInfo) {
    let mut max_addr = 0u64;
    for i in 0..boot_info.region_count as usize {
        let reg = &boot_info.regions[i];
        if reg.base + reg.length > max_addr {
            max_addr = reg.base + reg.length;
        }
    }

    // احتساب الحجم الحقيقي بدقة تامة دون سقف 4GB
    let total_frames = (max_addr / 4096) as usize;
    let words_needed = (total_frames + 63) / 64;
    
    // وضع الـ Bitmap في أول مساحة حرة تسعها
    let bitmap_paddr = find_early_free_space(boot_info, words_needed * 8);
    let bitmap_slice = core::slice::from_raw_parts_mut(bitmap_paddr as *mut u64, words_needed);

    PMM_TRACKER.base_bitmap_ptr = bitmap_paddr as *mut u64;
    PMM_TRACKER.total_words     = words_needed;
    PMM_TRACKER.max_frames      = total_frames;
    PMM_TRACKER.highest_paddr   = max_addr;
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. حذف ثابت `MAX_PAGES = 1_048_576` من `core/src/mm/mod.rs`.
2. تهيئة مصفوفة الـ Bitmap ديناميكياً بالاعتماد على `boot_info.regions`.
3. تمكين النظام من استغلال كامل مساحة الرام على الأجهزة الحديثة.

---

## المطلب المعماري #38: بنية وصف وتتبع الإطارات الفيزيائية وعدادات الإسناد (Physical Frame Metadata Array & Atomic Refcounting - `FrameMeta`)

- **الموقع المستهدف في الكود:**
  - [`core/src/mm/frame_meta.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/frame_meta.rs) (مكون جديد)
  - [`core/src/mm/pmm.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/pmm.rs)
  - [`core/src/mm/vmm.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/vmm.rs)
  - [`core/src/mm/shm.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/shm.rs)
- **التصنيف المعماري:** Memory Lifecycle Tracking / Double-Free Prevention / Reference Counting Infrastructure
- **الأولوية والأثر (Impact):** حرجة جداً ونقص حقيقي (Critical / Missing Core Structure) — يحل السبب الجذري لكافة ثغرات الـ Double-Free و Use-After-Free في الذاكرة المشتركة (#210, #186)، ويوفر تتبعاً ذرياً دقيقاً لملكية كل إطار فيزيائي.
- **المرجع الهندسي القياسي:** معيار `struct page` في نواة لينكس ونموذج كائنات الإطارات الفيزيائية في seL4؛ حيث لا تكتفي النواة بمعرفة هل الصفحة محجوزة أم لا (0 أو 1)، بل يمتلك كل إطار فيزيائي كائناً صغيراً في مصفوفة موازية يسجل عداد الإسناد الذري (`ref_count`) ونوع الاستخدام (نواة، مكدس، مستخدم، ذاكرة مشتركة SHM، أو بافر DMA مثبت).

### التحليل الفني والتصميم الهندسي المفصل
في الوضع الحالي:
1. PMM يعرف فقط: هل البت 0 أم 1 في الـ Bitmap.
2. لا يوجد أي مكان في النواة يسجل: كم عدد العمليات التي تشترك في هذا الإطار الفيزيائي؟
3. هذا العمى هو السبب المباشر للكارثة المعمارية #210: عندما تخرج عملية تشترك في صفحة مع عملية أخرى، يقوم الكرنل باستدعاء `free_frame` فتتحول الخانة لـ 0، فيعيد الكرنل تخصيص الصفحة لمكدس عملية جديدة بينما العملية الأولى لا تزال تكتب عليها!

**مواصفات التصميم المعماري المقترح:**
1. **هيكل بيانات مدمج لكل إطار (`FrameMeta` بحجم 8 بايت فقط):**
   - `refcount: AtomicU32`: عداد إسناد ذري آمن.
   - `flags: u32`: وسوم الحالة (FREE, KERNEL, USER, SHM, COW, DMA_PINNED).
2. **العمليات الذرية السريعة في $O(1)$:**
   - `frame_get(paddr)`: زيادة العداد ذرياً `refcount.fetch_add(1)`.
   - `frame_put(paddr) -> bool`: إنقاص العداد ذرياً؛ وإذا أصبح العداد صفراً حصراً، يُعاد الإطار لمجمع الصفحات الحرة في PMM.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/mm/frame_meta.rs
use core::sync::atomic::{AtomicU32, Ordering};

pub const FRAME_FLAG_FREE:   u32 = 0;
pub const FRAME_FLAG_KERNEL: u32 = 1 << 0;
pub const FRAME_FLAG_USER:   u32 = 1 << 1;
pub const FRAME_FLAG_SHM:    u32 = 1 << 2;
pub const FRAME_FLAG_COW:    u32 = 1 << 3;
pub const FRAME_FLAG_PINNED: u32 = 1 << 4;

#[repr(C)]
pub struct FrameMeta {
    pub refcount: AtomicU32,
    pub flags:    u32,
}

static mut FRAME_META_ARRAY: *mut FrameMeta = core::ptr::null_mut();

pub fn frame_get(paddr: u64) {
    let frame_idx = (paddr / 4096) as usize;
    unsafe {
        let meta = &*FRAME_META_ARRAY.add(frame_idx);
        meta.refcount.fetch_add(1, Ordering::SeqCst);
    }
}

pub fn frame_put(paddr: u64) -> bool {
    let frame_idx = (paddr / 4096) as usize;
    unsafe {
        let meta = &mut *FRAME_META_ARRAY.add(frame_idx);
        if meta.refcount.fetch_sub(1, Ordering::SeqCst) == 1 {
            // آخر مرجع انتهى: تحرير الإطار الفيزيائي فوراً
            meta.flags = FRAME_FLAG_FREE;
            crate::mm::pmm::free_frame_raw(paddr);
            return true;
        }
    }
    false
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. إنشاء الملف `core/src/mm/frame_meta.rs`.
2. حجز مصفوفة `FRAME_META_ARRAY` في الذاكرة العليا المباشرة أثناء تهيئة الـ MM.
3. ربط كافة دوال الـ VMM و SHM بـ `frame_get` و `frame_put` لمنع أي UAF نهائياً.

---

## المطلب المعماري #39: تقسيم أقفال الذاكرة الفيزيائية الموزعة لكل معالج (Per-CPU Local Frame Caches & Fine-Grained PMM Locking)

- **الموقع المستهدف في الكود:**
  - [`core/src/mm/mod.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/mod.rs)
  - [`core/src/mm/pmm.rs`](file:///home/ameen/qtoom/qet4/core/src/mm/pmm.rs)
  - [`core/src/arch/x86_64/smp.rs`](file:///home/ameen/qtoom/qet4/core/src/arch/x86_64/smp.rs)
- **التصنيف المعماري:** Multiprocessor Scalability / Lock Contention Elimination / PMM Speedup
- **الأولوية والأثر (Impact):** عالية جداً (High / Speed Bottleneck) — يقضي تماماً على تجمد الأنوية المتعددة أثناء التنافس على قفل PMM الوحيد، ويخفض زمن تخصيص الصفحة في 99% من الحالات لأقل من 5 دورات معالج.
- **المرجع الهندسي القياسي:** معيار Per-CPU Page Frame Magazine Caches في Solaris ونظام `percpu_pageset` في نواة لينكس؛ حيث تحتفظ كل نواة معالج بكاش محلي صغير من الصفحات الحرة المحجوزة مسبقاً، مما يسمح بحجز الصفحات دون الحاجة لأي قفل مشترك بين المعالجات.

### التحليل الفني والتصميم الهندسي المفصل
في الكود الحالي لـ `core/src/mm/mod.rs:37-43`:
1. تشترك كافة أنوية المعالج (Cores 0, 1, 2, 3...) في قفل واحد محاط بـ `SpinlockIrq`:
   ```rust
   static POOL: SpinlockIrq<Option<FramePool<'static>>> = SpinlockIrq::new(None);
   ```
2. عند تشغيل برامج متعددة الخيوط على 4 أو 8 أنوية، تتسبب أخطاء الصفحات (Page Faults) المتزامنة في تصادم الأنوية على نفس القفل؛ تقف الأنوية في حلقات دوران مفرغة (Spinning) معطلة المقاطعات، مما يهدر طاقة المعالج ويضاعف زمن التخصيص 20 ضعفاً!

**مواصفات التصميم المعماري المقترح:**
1. **مخزن الصفحات المحلي لكل نواة (Per-CPU Frame Magazine):**
   - تخصص النواة لكل معالج مصفوفة محلية صغيرة تتسع لـ 64 إطاراً فيزيائياً مسبق التخصيص: `struct CpuLocalFrames { frames: [u64; 64], count: usize }`.
2. **التخصيص الفوري الخالي من الأقفال (Lockless $O(1)$ Allocation):**
   - عندما يحتاج المعالج لصفحة فيزيائية، يسحبها مباشرة من مصفوفته المحلية الخاصة به دون لمس أي قفل مشترك ودون تعطيل المقاطعات في أقل من 5 دورات معالج!
3. **إعادة التعبئة الجماعية (Batch Refill):**
   - فقط عندما تفرغ المصفوفة المحلية بالكامل، يدخل المعالج القفل العام مرة واحدة ليسحب دفعة من 32 صفحة دفعة واحدة، مما يقلل التنافس على القفل العام بنسبة 97%!

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/mm/pmm.rs
pub struct CpuFrameCache {
    pub frames: [u64; 64],
    pub count:  usize,
}

pub static mut CPU_FRAME_CACHES: [CpuFrameCache; 16] = [CpuFrameCache { frames: [0; 64], count: 0 }; 16];

pub fn alloc_frame_fast() -> Option<u64> {
    let cpu_id = crate::arch::x86_64::cpu::current_cpu_id();
    unsafe {
        let cache = &mut CPU_FRAME_CACHES[cpu_id];
        if cache.count > 0 {
            // سحب فوري من الكاش المحلي دون أي قفل
            cache.count -= 1;
            return Some(cache.frames[cache.count]);
        }
        
        // الكاش المحلي فارغ: سحب دفعة 32 صفحة من القفل العام دفعة واحدة
        refill_cpu_frame_cache(cache, 32);
        if cache.count > 0 {
            cache.count -= 1;
            Some(cache.frames[cache.count])
        } else {
            None
        }
    }
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. إنشاء بنية `CpuFrameCache` في `core/src/mm/pmm.rs`.
2. تعديل نداءات حجز الصفحات في `vmm.rs` لاستخدام `alloc_frame_fast`.
3. قياس اختفاء التنازع على الأقفال أثناء اختبارات المعالجات المتعددة SMP.

---

## المطلب المعماري #40: واجهة مشغلات فضاء المستخدم لبطاقات الشبكة والعتاد (User-Space Driver Capability & Direct I/O Framework)

- **الموقع المستهدف في الكود:**
  - [`core/src/syscall/io.rs`](file:///home/ameen/qtoom/qet4/core/src/syscall/io.rs)
  - [`core/src/syscall/irq.rs`](file:///home/ameen/qtoom/qet4/core/src/syscall/irq.rs)
  - [`core/src/cap/mod.rs`](file:///home/ameen/qtoom/qet4/core/src/cap/mod.rs)
  - [`core/src/drivers/pci.rs`](file:///home/ameen/qtoom/qet4/core/src/drivers/pci.rs)
- **التصنيف المعماري:** Microkernel Pure Architecture / User-Space Device Drivers / PCI & IRQ Virtualization
- **الأولوية والأثر (Impact):** أساسية ومعمارية نقية (Core Microkernel Principle) — يحقق الرؤية المعمارية الصارمة: **مشغلات الشبكة (Ethernet) والوسائط تعمل حصراً كخدمات مستخدم (Ring 3 User Services)** خارج صميم النواة، مع تزويد النواة بالواجهات الدنيا لتمكين المشغل من التحكم بالعتاد بأمان.
- **المرجع الهندسي القياسي:** معيار seL4 User-Level Device Drivers ونظام Fuchsia Driver Framework؛ حيث لا تحتوي النواة على كود مشغل كرت الشبكة ولا على بروتوكول TCP/IP، بل تقتصر النواة على توفير: ترخيص قراءة سجلات الـ PCI، ورسم سجلات الـ MMIO في فضاء المشغل، وتوجيه مقاطعات الكرت العتادية كإشعارات IPC لمشغل المستخدم.

### التحليل الفني والتصميم الهندسي المفصل
انطلاقاً من المبدأ الهندسي القاطع:
- مشغلات الشبكة (Ethernet / Wi-Fi) ومكدسات الإنترنت (TCP/UDP/IP) **مكانها الطبيعي والآمن هو فضاء المستخدم (Ring 3 User Space)** كخدمة مستقلة (`net_server`). إذا تعطل كرت الشبكة أو تعرض لهجوم حزم ملغومة، ينهار مشغل الشبكة فقط ويعيد تشغيل نفسه دون أدنى تأثير على نواة النظام.
- لكي يتمكن مشغل الشبكة في Ring 3 من أداء عمله، يحتاج من النواة 3 بدائيات أمنية محكومة بنظام الصلاحيات (Capabilities):
  1. **التحكم بسجلات الجهاز (`PCI Config Access`):** قراءة وكتابة سجلات التكوين عبر نداء نظام مرخص بقدرة `DeviceCap`.
  2. **رسم سجلات العتاد (`MMIO BAR Mapping`):** رسم سجلات كرت الشبكة العتادية مباشرة في فضاء المشغل بصلاحيات `Uncached (UC)`.
  3. **توجيه المقاطعات كإشعارات (`IRQ to IPC Notification`):** عندما يطلق كارت الإيثرنت مقاطعة، تحولها النواة فوراً لإشعار في الـ Waitset الخاص بالمشغل، فيستيقظ المشغل ويقرأ الحزم عبر الـ DMA!

**مواصفات التصميم المعماري المقترح:**
1. **نداء `sys_device_pci_op`:**
   - قراءة وكتابة سجلات تكوين PCI بعد التحقق من امتلاك العملية لقدرة الجهاز الحصرية.
2. **نداء `sys_device_map_mmio`:**
   - رسم نطاق سجلات العتاد (Base Address Register - BAR) في فضاء عنونة مشغل المستخدم.
3. **ربط مقاطعة الجهاز بمنفذ المشغل (`sys_irq_bind_endpoint`):**
   - ربط خط مقاطعة الجهاز بمنفذ استماع المشغل، بحيث يؤدي كل إطلاق لمقاطعة عتادية إلى إيقاظ خيط المشغل في فضاء المستخدم دون تنفيذ أي كود مشغل داخل Ring 0.

### دليل التصميم البرمجي (Code Blueprint)
```rust
// core/src/syscall/io.rs
pub fn sys_device_map_mmio(device_cap: u64, bar_paddr: u64, size: usize) -> Result<u64, &'static str> {
    // 1. التحقق من حيازة العملية لقدرة هذا الجهاز تحديداً
    crate::cap::verify_device_cap(crate::sched::current_pid(), device_cap)?;

    // 2. التحقق من أن العنوان الفيزيائي يتبع نطاق أجهزة PCI وليس الرام العادية
    if !crate::drivers::pci::is_valid_mmio_bar(bar_paddr, size) {
        return Err("EPERM: Address does not belong to authorized PCI MMIO BAR");
    }

    // 3. رسم النطاق في فضاء المشغل بصلاحيات Uncached (UC)
    let current_cr3 = crate::sched::current_task_cr3();
    let flags = crate::mm::vmm::PAGE_USER | crate::mm::vmm::PAGE_WRITE | (1 << 3) | (1 << 4); // PAT Uncached
    let vaddr = crate::mm::vmm::allocate_user_vma_range(current_cr3, size)?;
    crate::mm::vmm::map_range(current_cr3, vaddr, bar_paddr, size, flags)?;

    Ok(vaddr)
}

// في core/src/syscall/irq.rs
pub fn sys_irq_bind_endpoint(irq_line: u8, waitset_cap: u64) -> Result<(), &'static str> {
    crate::cap::verify_irq_access(crate::sched::current_pid(), irq_line)?;
    crate::irq::direct::register_user_irq_handler(irq_line, waitset_cap)
}
```

### خطوات التنفيذ والإنجاز البرمجي
1. توفير نداءات `sys_device_map_mmio` و `sys_irq_bind_endpoint`.
2. حماية نفاذ الأجهزة العتادية بنظام القدرات `DeviceCap`.
3. تجهيز النواة لاستقبال مشغل إيثرنت خارجي يعمل بالكامل في Ring 3.
