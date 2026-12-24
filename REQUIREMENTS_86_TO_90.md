# مراجعة المتطلبات المعمارية - الدفعة 18 (Requirements #86 to #90)
## تحصين وتطوير مدير الذاكرة الفيزيائية (PMM & Buddy Architecture) وكسر القيود

تاريخ التحديث: 22 نوفمبر 2026  
الحالة: **جاهزة للتنفيذ والمراجعة (Ready for Implementation & Audit)**  
النطاق: `core/src/mm/` (إدارة الذاكرة الفيزيائية PMM في نواة QOS / Qet4 Microkernel)

---

### الفهرس
1. [REQ-86: كسر حاجز الـ 4GB وتحرير كامل سعة الرام الفيزيائية حتى 512GB (Breaking 4GB Barrier & Full Physical RAM Support)](#req-86)
2. [REQ-87: تطهير مؤشرات الـ PMM وتأمين الوصول عبر DPM / HHDM (Safe DPM Access & Physical Pointer Sanitization)](#req-87)
3. [REQ-88: توحيد مسار التخصيص الرئيسي عبر كاشات الأنوية والـ Buddy (Unified Fastpath PMM via Per-CPU Caches & Buddy)](#req-88)
4. [REQ-89: تفعيل تخصيص وتحرير الصفحات الضخمة 2MB و 4MB (Huge Page 2MB/4MB Orders & Continuous DMA Blocks)](#req-89)
5. [REQ-90: اختبار الإجهاد الذاتي وسلامة حدود الذاكرة عند الإقلاع (PMM Early Stress-Testing & Integrity Verification)](#req-90)

---

<a name="req-86"></a>
### REQ-86: كسر حاجز الـ 4GB وتحرير كامل سعة الرام الفيزيائية حتى 512GB (Breaking 4GB Barrier & Full Physical RAM Support)
- **الهدف المعماري:**
  القضاء التام على السقف الثابت القديم في `core/src/mm/mod.rs` (`MAX_PAGES = 1_048_576` ومصفوفة `BITMAP` الثابتة بحجم 128KB المحدودة بـ 4GB)، وتمكين النواة من استيعاب وإدارة كامل سعة الذاكرة الفيزيائية المكتشفة من قبل البوتلودر (16GB، 64GB، وحتى 512GB) دون إهدار بايت واحد، مع الحفاظ على حجز ثقوب العتاد والـ MMIO المعمارية.
- **المواصفات التقنية والتعاقد:**
  1. **إلغاء السقف الثابت وتحديث عدادات الإطارات:**
     - إلغاء قيد `.min(MAX_PAGES)` في `core/src/mm/mod.rs:115`؛ حيث يجب أن يحسب `detected_total` كامل الإطارات الفيزيائية الحقيقية من `BootInfo.memory_regions`.
     - تسجيل العدد الكلي الفعلي في `TOTAL_FRAMES`.
  2. **تحرير النطاقات الفيزيائية العليا:**
     - تمكين استيعاب العناوين الفيزيائية التي تقع فوق `0x1_0000_0000` (4GB) في مخصص الذاكرة وإزالة أي قيود تعسفية على مدى الفهرسة.
  3. **الحفاظ على حماية ثقوب العتاد (MMIO Holes Protection):**
     - الإبقاء على حجز المناطق المعمارية الحرجة في `RESERVED` أو ككتل غير قابلة للتخصيص:
       - `0x000A_0000 .. 0x0010_0000` (Legacy VGA & BIOS ROM).
       - `0xE000_0000 .. 0xF000_0000` (PCI Hole / Framebuffer MMIO).
       - `0xFEC0_0000 .. 0xFED0_0000` (IOAPIC Registers).
       - `0xFEE0_0000 .. 0xFEF0_0000` (Local APIC Registers).
       - `0xFFF0_0000 .. 0x1_0000_0000` (Firmware SPI ROM Top).
- **معايير القبول والتحقق:**
  - قراءة سعة الذاكرة الكاملة في بيئات 16GB أو 64GB بنجاح وطباعة السعة الحقيقية في سجلات الإقلاع دون تقييدها بـ 4096MB.
  - عدم تخصيص أي إطار فيزيائي يقع في نطاقات الـ MMIO المحجوزة.

---

<a name="req-87"></a>
### REQ-87: تطهير مؤشرات الـ PMM وتأمين الوصول عبر DPM / HHDM (Safe DPM Access & Physical Pointer Sanitization)
- **الهدف المعماري:**
  القضاء على الخلل المعماري الخطير المتمثل في محاولة فك إسناد العناوين الفيزيائية المباشرة (`paddr as *mut FreeBlock` أو `paddr as *mut FrameMeta`) أثناء عمل النواة في النصف العلوي (Higher-Half Paging)، مما يسبب انهياراً فورياً باستثناء خطأ الصفحة (#PF)، وضمان أن كافة عمليات الوصول تتم حصراً عبر نافذة الذاكرة الفيزيائية المباشرة (DPM / HHDM).
- **المواصفات التقنية والتعاقد:**
  1. **تطهير كود مخصص الرفقاء (`core/src/mm/buddy.rs`):**
     - عند إضافة أو إزالة كتلة حرة في القوائم `free_lists[order]`:
       - ممنوع تحويل `paddr` مباشرة إلى مؤشر (`let block = paddr as *mut FreeBlock` - غير آمن).
       - يجب تحويل العنوان الفيزيائي إلى عنوان افتراضي في النصف العلوي عبر DPM:
         ```rust
         let block_virt = crate::mm::phys_to_virt_ptr(paddr) as *mut FreeBlock;
         (*block_virt).next = self.free_lists[order];
         (*block_virt).order = order;
         self.free_lists[order] = Some(block_virt);
         ```
     - عند سحب كتلة من القائمة الحرة، يُستخرج العنوان الفيزيائي الصحيح عبر دالة العكس:
       ```rust
       let paddr = crate::mm::virt_to_phys_dpm(block_virt as u64);
       ```
  2. **تطهير كود مصفوفة تتبع الإطارات (`core/src/mm/frame_meta.rs`):**
     - مؤشر `FRAME_META_ARRAY` يجب أن يحتوي عنواناً افتراضياً في النصف العلوي:
       ```rust
       let virt_ptr = crate::mm::phys_to_virt_ptr(paddr) as *mut FrameMeta;
       FRAME_META_ARRAY = virt_ptr;
       ```
     - عملية التصفير الأولي `write_bytes` وقراءة الخانات في `get_frame_meta` تتم بأمان كامل عبر المؤشر الافتراضي.
  3. **القاعدة المعمارية الصارمة:**
     - لا يجوز لأي سطر في النواة قراءة أو كتابة أي بايت دون إضافة قاعدة `KERNEL_DPM_BASE (0xFFFF_8000_0000_0000)` بمجرد تفعيل التصفح.
- **معايير القبول والتحقق:**
  - خلو الكود من أي تحويل مباشر `paddr as *mut T` لكتابة الذاكرة.
  - نجاح تشغيل الـ Buddy Allocator وتصفير `frame_meta` في الذاكرة العليا دون إطلاق أي استثناء `#PF`.

---

<a name="req-88"></a>
### REQ-88: توحيد مسار التخصيص الرئيسي عبر كاشات الأنوية والـ Buddy (Unified Fastpath PMM via Per-CPU Caches & Buddy)
- **الهدف المعماري:**
  إنهاء التعارض بين مخصص الـ Bitmap القديم والـ Buddy Allocator، وتوحيد دورة التخصيص والتحرير الفيزيائي في مسار فائق السرعة يعتمد على كاشات الصفحات المحلية لكل معالج (Per-CPU Magazine Caches) لتخصيص الذاكرة في أقل من 5 دورات معالج دون أقفال، مع الرجوع للـ Buddy عند نفاد الكاش.
- **المواصفات التقنية والتعاقد:**
  1. **توحيد دالة `alloc_frame()`:**
     - استبدال السحب من `POOL.lock()` بالمسار السريع:
       ```rust
       pub fn alloc_frame() -> Option<u64> {
           if BUDDY_READY.load(Ordering::Acquire) {
               alloc_frame_fast() // مسار O(1) السريع بدون أقفال مشتركة
           } else {
               POOL.lock().as_mut()?.alloc().ok() // مسار التمهيد الأولي فقط
           }
       }
       ```
  2. **إعادة تعبئة الكاش المحلي من الـ Buddy (Refill & Flush):**
     - في `cpu_cache.rs`: عندما ينفد الكاش المحلي لنواة المعالج (`count == 0`):
       - يتم سحب دفعة `REFILL_BATCH` (32 إطاراً) مباشرة من `BUDDY.lock().alloc_pages_order(0)`.
     - عند امتلاء الكاش المحلي أثناء التحرير (`count == CPU_CACHE_SIZE`):
       - يتم تصريف 32 إطاراً دفعة واحدة إلى `BUDDY.lock().free_pages_order(paddr, 0)`.
  3. **تكامل عدادات الإسناد الذرية في `frame_meta`:**
     - عند كل تخصيص ناجح: ضبط حالة الإطار إلى `FRAME_FLAG_KERNEL` وتعيين `refcount` إلى 1.
     - عند التحرير: التحقق من أن `refcount` كان 1 وخفضه إلى 0 لتفادي ثغرات التحرير المزدوج (Double-Free).
- **معايير القبول والتحقق:**
  - عمل `alloc_frame()` بسرعة فائقة عبر الكاش المحلي في أكثر من 95% من الطلبات.
  - اختفاء التنازع على القفل المشترك `POOL` بين الأنوية المتعددة تماماً.

---

<a name="req-89"></a>
### REQ-89: تفعيل تخصيص وتحرير الصفحات الضخمة 2MB و 4MB (Huge Page 2MB/4MB Orders & Continuous DMA Blocks)
- **الهدف المعماري:**
  توفير واجهات برمجية صريحة فائقة السرعة $O(1)$ لتخصيص كتل الذاكرة الضخمة والمتصلة فيزيائياً بمحاذاة 2MB و 4MB، لاستخدامها في جداول الصفحات الكبيرة (2MB Huge Pages) وعوازل الـ DMA لمشغلات الأقراص والشبكة، بدلاً من البحث الخطي البطيء $O(N)$ المعرض للتجزئة.
- **المواصفات التقنية والتعاقد:**
  1. **واجهة تخصيص وتحرير الصفحات الضخمة 2MB (Order 9):**
     - توفير دالة:
       ```rust
       pub fn alloc_huge_frame_2m() -> Option<u64>
       pub fn free_huge_frame_2m(paddr: u64)
       ```
     - تعتمد على `buddy_alloc_order(9)` و `buddy_free_order(paddr, 9)`.
     - ضمان المحاذاة الفيزيائية الصارمة للعنوان: `paddr & 0x1F_FFFF == 0`.
  2. **واجهة تخصيص عوازل الـ DMA الكتلية:**
     - تحسين دالة `alloc_contiguous(page_count: usize) -> Option<u64>`:
       - حساب الرتبة الصغرى التي تستوعب `page_count`:
         $2^{\text{order}} \ge \text{page\_count}$.
       - تخصيص الكتلة في $O(1)$ من الـ Buddy.
       - وسم كافة صفحات الكتلة في `frame_meta` بالراية `FRAME_FLAG_PINNED`.
  3. **محرك الدمج التلقائي (Automatic Buddy Coalescing):**
     - عند تحرير كتلة 2MB أو صفحات متجاورة، يقوم المخصص بدمج الرفقاء المتطابقين فوراً لمنع تشتت الذاكرة.
- **معايير القبول والتحقق:**
  - نجاح تخصيص صفحات 2MB متصلة بمحاذاة صحيحة وزمن استجابة $O(1)$.
  - دمج الكتل المحررة بنجاح مع رفقائها لتشكيل كتل أكبر دون تسريب أو تجزئة.

---

<a name="req-90"></a>
### REQ-90: اختبار الإجهاد الذاتي وسلامة حدود الذاكرة عند الإقلاع (PMM Early Stress-Testing & Integrity Verification)
- **الهدف المعماري:**
  بناء نظام فحص إجهاد ومصادقة ذاتية حتمي يعمل داخل النواة أثناء الإقلاع لاختبار كافة مسارات الـ PMM والـ Buddy وتأكيد سلامة المؤشرات والـ DPM وعدم حدوث أي Double-Free أو تداخل في العناوين قبل بدء تشغيل البرامج.
- **المواصفات التقنية والتعاقد:**
  1. **محرك اختبار الإجهاد الذاتي (`pmm_self_test`):**
     - يُستدعى مباشرة في نهاية `core/src/mm/mod.rs:init()`:
       - **الاختبار الأول (Single Allocation & Refcount):** تخصيص 100 صفحة متفرقة والتحقق من أن عناوينها صالحة وتحديث `FrameMeta.refcount` لكل منها، ثم تحريرها والتأكد من عودتها لحالة `FREE`.
       - **الاختبار الثاني (Huge Pages Alignment):** تخصيص 4 كتل ضخمة بحجم 2MB والتحقق من محاذاتها لـ `0x200000` واختبار الكتابة والقراءة فيها عبر DPM بنمط بتات اختباري (`0xAA55_AA55_AA55_AA55`).
       - **الاختبار الثالث (Per-CPU Cache Overflow & Refill):** تخصيص 128 صفحة متتالية لإجبار الكاش المحلي (سعة 64) على النفاد وإجراء عمليتي Refill من الـ Buddy، ثم تحريرها لإجبار الكاش على عمل Flush.
       - **الاختبار الرابع (High Memory DPM Access):** تخصيص إطار يقع فوق 4GB والتحقق من أن القراءة والكتابة عبر `phys_to_virt_ptr` تعمل بسلاسة دون `#PF`.
       - **الاختبار الخامس (Double-Free Rejection):** محاولة تحرير إطار مرتين عمداً والتأكد من أن الـ PMM يكتشف الخطأ ويرفضه بأمان دون إفساد القوائم الحرة.
  2. **التقرير والتوثيق عبر المنفذ التسلسلي:**
     - طباعة تقرير فحص تفصيلي عبر `serial_log!`:
       `"[pmm_test] ALL 5 INVARIANTS VERIFIED: PMM is 100% hardened and operational\n"`.
     - إيقاف النظام بـ `panic!` واضح إذا فشل أي اختبار مع طباعة العنوان المسبب للتلف.
- **معايير القبول والتحقق:**
  - اجتياز الاختبارات الخمسة بالكامل عند الإقلاع دون أي انهيار.
  - استقرار الذاكرة بعد الاختبارات وعودة كامل الإطارات المؤقتة إلى القوائم الحرة بنسبة 100%.

---

### خريطة التدفق المعماري الشاملة لمدير الذاكرة الفيزيائية الموحد (الدفعة 18)

```mermaid
flowchart TD
    subgraph Boot_Discovery ["1. اكتشاف الذاكرة الفيزيائية الكاملة (REQ-86)"]
        BootInfo["خريطة الذاكرة من البوتلودر BootInfo"]
        RAM_Full["كسر حاجز 4GB واكتشاف كامل السعة حتى 512GB"]
        Holes_Res["استثناء وحماية ثقوب الـ MMIO وعتاد المنصة"]
        BootInfo --> RAM_Full
        RAM_Full --> Holes_Res
    end

    subgraph DPM_Sanitization ["2. تأمين الوصول عبر النصف العلوي (REQ-87)"]
        Phys_Addr["العناوين الفيزيائية paddr"]
        DPM_Convert["تحويل العناوين عبر phys_to_virt_ptr\n(KERNEL_DPM_BASE + paddr)"]
        Phys_Addr --> DPM_Convert
        DPM_Convert --> Safe_Pointers["مؤشرات FreeBlock و FrameMeta الآمنة دون #PF"]
    end

    subgraph Unified_Allocator ["3. منظومة التخصيص الموحدة فائقة السرعة (REQ-88 & REQ-89)"]
        CPU_Cache["كاش الأنوية المحلي CpuFrameCache\n(تخصيص O(1) في < 5 دورات)"]
        Buddy_Core["مخصص الرفقاء Buddy Allocator\n(Order 0=4KB حتى Order 10=4MB)"]
        Huge_Pages["الصفحات الضخمة 2MB و 4MB وعوازل DMA (REQ-89)"]
        Frame_Meta["مصفوفة التتبع الذرية FrameMeta\n(منع Double-Free وحساب Refcount)"]
        
        CPU_Cache -- "عند نفاد الكاش (Refill 32)" --> Buddy_Core
        CPU_Cache -- "عند امتلاء الكاش (Flush 32)" --> Buddy_Core
        Buddy_Core --> Huge_Pages
        CPU_Cache <--> Frame_Meta
        Buddy_Core <--> Frame_Meta
    end

    subgraph Verification_Gate ["4. بوابة المصادقة واختبار الإجهاد (REQ-90)"]
        Self_Test["اختبار الإجهاد الذاتي عند الإقلاع pmm_self_test"]
        Invariants{"اجتياز اختبارات الـ 5 Invariants\n(Refcount, Alignment, DPM, Coalesce)"}
        Pass_Kernel["إتاحة PMM للنواة بكامل استقراره وسرعته"]
        
        Holes_Res --> DPM_Convert
        Safe_Pointers --> Unified_Allocator
        Unified_Allocator --> Self_Test
        Self_Test --> Invariants
        Invariants -- "نجاح تام" --> Pass_Kernel
        Invariants -- "فشل" --> Panic["إيقاف آمن للنظام مع تقرير الخطأ"]
    end
```
