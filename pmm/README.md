# 🧠 `qet4_pmm` — مدير الذاكرة الفيزيائية النقي (Physical Memory Manager)

> **المسار:** `pmm/`  
> **النوع:** مكتبة مجردة تماماً (`#![no_std]`)  
> **الترخيص:** LicenseRef-Custom (Qet4 Custom License)  
> **الاعتماديات الخارجية:** صفر (`[dependencies]` فارغة)  
> **حجم الإطار (Page Frame):** 4096 بايت (4KB)  
> **السعة القصوى:** إدارة حتى 4GB RAM (1,048,576 إطار فيزيائي) عبر شريحة بتات 128KB  

---

## 📌 نبذة عامة والوظيفة الهندسية (Overview & Architectural Role)

حزمة `qet4_pmm` هي المسؤولة حصرياً عن **إدارة وحجز وتحرير إطارات الذاكرة الفيزيائية (Physical Frames)** في النواة.

صُممت الحزمة وفق مبدأ **النقاء الرياضي المطلق (Pure Functional Engine)**:
* **صفر متغيرات عامة (`No static`):** لا توجد أي حالة داخلية مخفية أو متغيرات عامة في الكود.
* **صفر عمليات ذرية (`No atomics`):** كل الدوال تعمل على شرائح ذاكرة صريحة (`&mut [u64]`) يمررها المستدعي.
* **صفر مخصص ديناميكي (`Zero Alloc`):** لا تعتمد على الكومة (Heap) ولا على مكتبة `alloc`.
* **صفر طباعة أو عتاد (`No I/O`):** مفصولة تماماً عن أجهزة العرض أو المنافذ التسلسلية، مما يجعلها قابلة للاختبار بنسبة 100% على جهاز المطور (Host) وقابلة للإثبات الرياضي الرسمي عبر أداة **Kani**.

تتولى النواة في [`kernel/mm/mod.rs`](file:///home/ameen/qtoom/qet4/kernel/mm/mod.rs) تغليف هذا المحرك النقي داخل قفل ذري آمن للمقاطعات متعدد الأنوية (`SpinlockIrq<FramePool>`).

```mermaid
flowchart TD
    subgraph Boot["مرحلة الإقلاع"]
        BI["BootInfo (qet4_abi)"] -->|قراءة المناطق الحرة| INIT["تحديد شريحة الـ Bitmap في النواة"]
    end

    subgraph PMM_Engine["محرك qet4_pmm النقي"]
        FP["FramePool<'a>"]
        BM["bitmap: &'a mut [u64]\n(1 = مستخدم، 0 = حر)"]
        RS["reserved: &'a [u64]\n(1 = محجوز كعتاد/نواة دائماً)"]
        FC["free_count: usize\n(عداد الصفحات الحرة)"]

        FP --- BM
        FP --- RS
        FP --- FC
    end

    subgraph Operations["العمليات الأساسية"]
        ALLOC["alloc() -> PhysAddr\n(البحث عن أول بت صفر عبر trailing_ones)"]
        CONTIG["alloc_contiguous(n) -> PhysAddr\n(تخصيص متصل لـ DMA/NVMe)"]
        DEALLOC["dealloc(PhysAddr)\n(فحص المحاذاة والـ DoubleFree والـ Reserved)"]
    end

    INIT --> FP
    FP --> ALLOC
    FP --> CONTIG
    FP --> DEALLOC
```

---

## 🏗️ الهيكل البرمجي والبيانات الأساسية

### بنية المخصص (`FramePool<'a>`):
```rust
pub struct FramePool<'a> {
    bitmap:     &'a mut [u64], // شريحة البتات الأساسية (bit=0: حر، bit=1: مستخدم)
    reserved:   &'a [u64],     // شريحة المناطق المحجوزة التي يمنع مسها
    free_count: usize,         // العداد المباشر للإطارات الحرة
    max_frames: usize,         // السعة الإجمالية (bitmap.len() * 64)
}
```

### مصفوفة الأخطاء الصريحة (`PmmError`):
تعتمد الحزمة على معالجة قطعية صارمة للأخطاء بدون أي `panic`:
```rust
pub enum PmmError {
    OutOfMemory,        // نفاد الذاكرة الفيزيائية الحرة
    DoubleFree,         // محاولة تحرير صفحة حرة بالفعل
    PageReserved,       // محاولة تحرير صفحة تنتمي للمنطقة المحجوزة عتادياً
    UnalignedAddress,   // العنوان غير محاذٍ على حدود 4096 بايت
    OutOfRange,         // رقم الصفحة يتجاوز حدود المصفوفة
    InvalidSize,        // حجم الطلب غير صالح (0 أو أكبر من السعة)
    NoContiguousRegion, // عدم العثور على كتلة متصلة بالحجم المطلوب
}
```

---

## ⚙️ الواجهة البرمجية (Public API)

```rust
// إنشاء مسبح الإطارات (تكون جميع الصفحات مستخدمة افتراضياً)
pub fn new(bitmap: &'a mut [u64], reserved: &'a [u64]) -> FramePool<'a>;

// فتح وتحرير نطاق فيزيائي صالح للاستخدام [phys_start, phys_end)
pub fn mark_range_free(&mut self, phys_start: u64, phys_end: u64);

// تخصيص إطار واحد بحجم 4KB
pub fn alloc(&mut self) -> Result<PhysAddr, PmmError>;

// تخصيص N إطارات متصلة فيزيائياً (مخصص لمشغلات الأقراص و DMA)
pub fn alloc_contiguous(&mut self, count: usize) -> Result<PhysAddr, PmmError>;

// تحرير إطار فيزيائي سبق تخصيصه
pub fn dealloc(&mut self, addr: PhysAddr) -> Result<(), PmmError>;

// دوال الاستعلام والمراقبة
pub fn free_frames(&self) -> usize;
pub fn total_frames(&self) -> usize;
pub fn free_mb(&self) -> u64;
pub fn is_frame_free(&self, frame: usize) -> bool;
```

---

## 🔬 الضمانات الرياضية المثبتة بـ Kani (Formal Proofs 5/5 ✅)

تم إثبات أمان وصحة خوارزميات المخصص رياضياً بنسبة 100% عبر أداة التحقق الرسمي **Kani**:

| اسم الإثبات (`Harness`) | الضمان الرياضي الصارم |
| :--- | :--- |
| `proof_free_count_matches_zero_bits` | **تطابق العداد:** يثبت رياضياً أن `free_count` يطابق دائماً وبدقة مجموع البتات الصفرية في مصفوفة الـ bitmap دون أي انحراف. |
| `proof_alloc_returns_aligned_free_frame` | **سلامة التخصيص:** يثبت أن دالة `alloc` تُرجع دائماً عنواناً محاذياً لـ 4096 بايت، وكان حراً قبل النداء وأصبح مستخدماً بعده، مع إنقاص العداد بـ 1 بالضبط. |
| `proof_dealloc_only_succeeds_for_used_non_reserved` | **مناعة التحرير:** يثبت استحالة نجاح تحرير أي صفحة ما لم تكن مستخدمة بالفعل وغير محجوزة، ورفض الـ Double-Free قطعياً. |
| `proof_reserved_pages_stay_used` | **حصانة المناطق المحجوزة:** يثبت أن صفحات الـ BIOS/Kernel المحجوزة يستحيل تحريرها أو تخصيصها مهما استُدعيت دالة `mark_range_free`. |
| `proof_contiguous_alloc_uses_free_frames` | **تكامل الكتل المتصلة:** يثبت أن `alloc_contiguous(N)` يحجز سلسلة متصلة متتالية كانت حرة جميعها ويحدث العداد بدقة `before - N`. |

---

## 🧪 اختبارات الوحدة (Unit Tests 13/13 ✅)

تغطي اختبارات الوحدة كافة سيناريوهات الحالات الحدية (Edge Cases):
1. `test_initial_all_used`: التحقق من أن حالة الإنشاء تبدأ بذاكرة محجوزة بالكامل.
2. `test_mark_free_and_alloc`: فتح نطاق والتخصيص منه والتأكد من المحاذاة.
3. `test_alloc_dealloc_cycle`: دورة تخصيص وتحرير متكررة والعودة لنفس العنوان (First-Fit).
4. `test_double_free_rejected`: رفض التحرير المزدوج وإرجاع `DoubleFree`.
5. `test_reserved_page_not_freed`: حماية الصفحة المحجوزة من التحرير العرضي.
6. `test_dealloc_reserved_rejected`: رفض تحرير العناوين المحجوزة وإرجاع `PageReserved`.
7. `test_unaligned_address_rejected`: رفض العناوين غير المحاذاة (مثل 1 و 4095).
8. `test_out_of_range_rejected`: رفض العناوين التي تتجاوز سعة الذاكرة.
9. `test_out_of_memory`: إرجاع `OutOfMemory` فور نفاد الإطارات الحرة.
10. `test_alloc_contiguous_basic`: تخصيص كتلة متصلة بنجاح والتأكد من التتابع.
11. `test_alloc_contiguous_fragmented`: رفض التخصيص المتصل إذا كانت الذاكرة مجزأة (Fragmented).
12. `test_free_count_invariant`: استنزاف الذاكرة بالكامل ثم تحريرها بالكامل وتطابق العداد الأولي.
13. `test_invalid_contiguous_size`: رفض تخصيص حجم 0 أو حجم أكبر من السعة.

---

## 🚀 كيفية الاختبار والتحقق

يحتوي المجلد على سكربتات تشغيل معزولة تعمل في بيئة الـ Host:

```bash
# تشغيل اختبارات الوحدة الـ 13 (Unit Tests):
bash pmm/test.sh

# تشغيل الإثباتات الرياضية الـ 5 بـ Kani:
bash pmm/kani.sh

# حزم المكتبة وتجهيزها:
bash pmm/pack.sh
```
