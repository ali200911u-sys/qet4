---
id: "pmm"
order: 2
num: "02"
crate: "qet4_pmm"
icon: "💾"
title: "حزمة qet4_pmm — مدير الذاكرة الفيزيائية النقي وخوارزمية Bitmap Allocator"
subtitle: "Physical Memory Manager"
desc: "مكتبة no_std نقية بلا أي متغيرات عامة، تخصيص مصفوفي (Bitmap) حتى 4GB رام، وتعقيد زمني O(1) فائق السرعة عبر TZCNT."
lead: "إدارة حتى 4GB من الذاكرة العشوائية الفيزيائية (1,048,576 إطار 4KB) عبر شريحة بتات بحجم 128KB فقط، خالية 100% من أي متغير عام (Zero Static)، بلا عمليات ذرية (Zero Atomics)، وبلا أي سطر unsafe في الخوارزمية، مع 5 إثباتات رياضية رسمية بـ Kani."
target: "pmm.html"
tags:
  - "4KB Bitmap Frame Allocator"
  - "Zero Dynamic Allocation"
  - "Continuous Block Allocator"
  - "📐 5/5 إثباتات رياضية بـ Kani"
  - "🧪 14/14 اختبار وحدة على الـ Host"
specs:
  - icon: "🧱"
    label: "حجم الإطار الفيزيائي"
    value: "4096 بايت (4KB Page)"
  - icon: "📊"
    label: "السعة القصوى المدعومة"
    value: "4GB RAM (1,048,576 إطار)"
  - icon: "💾"
    label: "حجم خريطة البتات (Bitmap)"
    value: "128 كيلوبايت فقط (&[u64])"
  - icon: "🛡️"
    label: "التحقق الرياضي"
    value: "5 إثباتات رياضية كاملة بـ Kani"
  - icon: "⚡"
    label: "سرعة البحث"
    value: "O(1) لكلمة الـ u64 عبر trailing_ones()"
---

## 1. الفلسفة المعمارية: ثورة النقاء وطرد المتغيرات العامة (Zero-State Engine)

                

في النواة القديمة، كان مدير الذاكرة الفيزيائية يعتمد على مصفوفة ثابتة مع متغيرات عامة ومؤشرات ذرية `static AtomicU64` مدمجة في صلب الكرنل. كان ذلك التصميم يحمل عيوباً هيكلية خطيرة:

                
:::warning
**عيوب التصميم القديم:**
                    <ul class="rich-list" style="margin: 0.5rem 0 0 1rem;">
                        <li>**استحالة الاختبار المعزول:** لا يمكن اختبار الكود على الحاسوب المضيف (Host Testing) بسبب ارتباطه بالعتاد ومسجلات الكرنل.</li>
                        <li>**استحالة التحقق الرياضي بـ Kani:** العمليات الذرية والمتحولات العامة تُفجر شجرة الحالات في محللات SMT Solvers.</li>
                        <li>**سباقات التزامن غير المرئية:** تشارك الـ AtomicU64 بين أنوية المعالج المتعددة SMP كان يسبب اختناقات عتادية على ناقل الذاكرة (Bus Contention).</li>
                    </ul>
:::

                

**الحل في كيت4:** قمنا بتجريد PMM بالكامل داخل حزمة مستقلة نقية `qet4_pmm` تعتمد على فلسفة **State Injection**؛ حيث لا يملك الكائن أي حالة داخلية مخفية، بل يمرر المستدعي (النواة) شريحة الذاكرة `&mut [u64]` وشريحة الصفحات المحجوزة `&[u64]`، بينما تتولى النواة حماية الكائن خارجياً بقفل `SpinlockIrq&lt;FramePool&gt;`.

                
```rust:rust (pmm/src/lib.rs)
// هيكل إدارة الذاكرة الفيزيائية النقي — خالي 100% من static أو atomics أو unsafe
pub struct FramePool<'a> {
    bitmap:     &'a mut [u64], // bit=0 → حرة، bit=1 → مستخدمة
    reserved:   &'a [u64],     // bit=1 → محجوزة دائماً (كود النواة، جداول الصفحات، BIOS)
    free_count: usize,         // عداد دقيق للإطارات الحرة المتاحة
    max_frames: usize,         // الحد الأقصى للإطارات (bitmap.len() * 64)
}
```

                

## 2. خوارزمية البحث فائق السرعة عبر `trailing_ones()`

                

بدلاً من الفحص الغبي بت تلو الآخر، تستغل خوارزمية `alloc` تعليمة المعالج العتادية `TZCNT` (أو BSF) المدمجة عبر دالة `u64::trailing_ones()`:

                
:::note
**آلية العمل:** يتم فحص كل كلمة `u64` كاملة (والتي تمثل 64 صفحة = 256KB دفعة واحدة):
                    <br>1. إذا كانت الكلمة تساوي `u64::MAX` (جميع البتات 1)، يتم تجاوزها بخطوة واحدة `continue`.
                    <br>2. إذا وجد أي بت صفري، يتم استخراج موقعه في دورة ساعة معالج واحدة (Single CPU Cycle) عبر `word.trailing_ones()`.
                    <br>3. يتم حجز الإطار فورياً عبر العملية البتية الذكية: `*word |= 1u64 &lt;&lt; bit`، وتخفيض `free_count -= 1`.
:::

                
```rust:rust (خوارزمية التخصيص في pmm/src/lib.rs)
pub fn alloc(&mut self) -> Result<PhysAddr, PmmError> {
    if self.free_count == 0 { 
        return Err(PmmError::OutOfMemory); 
    }
    
    // فحص الكلمات بمعدل 64 إطار لكل قفزة
    for (idx, word) in self.bitmap.iter_mut().enumerate() {
        if *word == u64::MAX { continue; } // جميع الـ 64 إطار مستخدمة
        
        let bit   = word.trailing_ones() as usize; // موقع أول إطار حر بـ O(1)
        let frame = idx * 64 + bit;
        if frame >= self.max_frames { break; }
        
        *word |= 1u64 << bit;       // تعليم الإطار كمستخدم
        self.free_count -= 1;
        return Ok((frame as u64) * PAGE_SIZE); // إرجاع العنوان الفيزيائي
    }
    Err(PmmError::OutOfMemory)
}
```

                <!-- توثيق دوال PMM بالتفصيل -->
                

## 3. المرجع البرمجي الشامل لدوال مدير الذاكرة الفيزيائية (PMM API Functions)

                

يوضح الجدول التالي كافة الدوال والعمليات المنفذة في كائن `FramePool` مع شروط عملها الدقيقة ومردودها الرياضي:

                

| الدالة والتوقيع (Function Signature) | النوع | الوظيفة والمسؤولية | الضمانات وحالات الخطأ (PmmError) |
| --- | --- | --- | --- |
| `pub fn new(bitmap: &amp;'a mut [u64], reserved: &amp;'a [u64]) -&gt; Self` | منشئ (Constructor) | إنشاء كائن مخصص الذاكرة، وضبط كافة البتات على مستخدمة (`u64::MAX`) ابتداءً، وتصفير `free_count = 0`. | يشترط تطابق طول الشريحتين `bitmap.len() == reserved.len()`. |
| `pub fn mark_range_free(&amp;mut self, phys_start: u64, phys_end: u64)` | تهيئة النطاقات | فتح نطاق الذاكرة الفيزيائية المتاح وتحرير البتات غير المحجوزة، وزيادة `free_count`. | يتجاهل الصفحات المسجلة في مصفوفة `reserved` لحماية كود النواة من الدهس. |
| `pub fn alloc(&amp;mut self) -&gt; Result&lt;PhysAddr, PmmError&gt;` | تخصيص فردي | تخصيص إطار فيزيائي واحد بحجم 4KB وإرجاع عنوانه الفيزيائي المحاذى. | يرمي `OutOfMemory` في حال نفاذ الذاكرة أو عدم توفر أي إطار حر. |
| `pub fn alloc_contiguous(&amp;mut self, count: usize) -&gt; Result&lt;PhysAddr, PmmError&gt;` | تخصيص متصل | تخصيص نطاق متصل من الإطارات المتجاورة (مطلوب لأرتال NVMe، وبطاقات الشبكة، و DMA). | يرمي `InvalidSize` إذا كان الحجم صفراً، ويرمي `NoContiguousRegion` إذا كانت الذاكرة مجزأة. |
| `pub fn dealloc(&amp;mut self, addr: PhysAddr) -&gt; Result&lt;(), PmmError&gt;` | تحرير الذاكرة | تحرير إطار فيزيائي وإعادته للخدمة، وتصفير بته في الـ bitmap وزيادة عداد الذاكرة الحرة. | يفحص المحاذاة (`UnalignedAddress`)، ويمنع `DoubleFree`، ويحمي الصفحات المحجوزة `PageReserved`. |
| `pub fn free_frames(&amp;self) -&gt; usize` | استعلام | إرجاع عدد الإطارات الفيزيائية الحرة المتاحة حالياً فوراً بـ O(1). | مطابق دائماً لمجموع البتات الصفرية في خريطة الذاكرة (Invariance). |
| `pub fn total_frames(&amp;self) -&gt; usize` | استعلام | إرجاع إجمالي عدد الإطارات التي تديرها الشريحة (`bitmap.len() * 64`). | قيمة ثابتة لا تتغير طوال دورة حياة الكائن. |
| `pub fn free_mb(&amp;self) -&gt; u64` | استعلام | حساب الذاكرة الفيزيائية الحرة المتبقية بالميغابايت (MB). | تحسب عبر المعادلة: `(free_count * 4096) / (1024 * 1024)`. |
| `pub fn is_frame_free(&amp;self, f: usize) -&gt; bool` | استعلام | التحقق مما إذا كان إطار فيزيائي محدد برقم الفهرس حراً أو مستخدماً. | ترجع `false` إذا كان الفهرس خارج النطاق أو كان البت يساوي 1. |
| `pub fn get_bit(&amp;self, frame: usize) -&gt; bool` | دالة داخلية | قراءة البت المحدد من مصفوفة الـ bitmap: `(word &gt;&gt; (frame % 64)) &amp; 1 == 1`. | دالة محاذية مضمنة `#[inline]` بدون أي قفزات دالية. |
| `pub fn is_reserved(&amp;self, frame: usize) -&gt; bool` | دالة داخلية | فحص ما إذا كان الإطار يقع ضمن النطاقات المحمية دائماً في شريحة `reserved`. | تمنع تحرير صفحات الـ BIOS أو الجداول الأساسية تحت أي ظرف. |

                

## 4. مصفوفة الأخطاء الصريحة (Explicit PmmError Matrix)

                

يلتزم `qet4_pmm` بمبدأ **الصفر هلع (Zero Panic Policy)**؛ حيث لا تحتوي أي دالة على `unwrap()` أو `panic!()`، بل تُرجع أخطاء صريحة عبر `Result&lt;T, PmmError&gt;`:

                

| نوع الخطأ | السبب العتادي والمعماري | الإجراء الوقائي المتخذ |
| --- | --- | --- |
| `PmmError::OutOfMemory` | عداد الإطارات الحرة `free_count == 0`، أو لا يوجد أي بت صفري شاغر. | رفض التخصيص الفوري وإعلام النواة لاتخاذ إجراءات كـ OOM Killer أو ضغط الصفحات. |
| `PmmError::DoubleFree` | محاولة تحرير عنوان فيزيائي بته يساوي `0` بالفعل (محرر سابقاً). | منع التحرير المزدوج لحماية جدول الذاكرة من التلف والفساد الأمني. |
| `PmmError::PageReserved` | محاولة تحرير صفحة تقع ضمن نطاقات العتاد المحجوزة أو كود الكرنل. | حظر التحرير فوراً لضمان عدم تسليم ذاكرة النواة لتطبيقات المستخدم. |
| `PmmError::UnalignedAddress` | العنوان الممرر للتحرير غير محاذٍ لحدود الصفحات: `addr % 4096 != 0`. | رفض العناوين العشوائية غير المتوافقة مع حدود إطارات المعالج. |
| `PmmError::OutOfRange` | رقم الإطار الفيزيائي يتجاوز النطاق الذي تغطيه الشريحة (`frame &gt;= max_frames`). | منع تجاوز حدود المصفوفة (Out-of-Bounds Memory Safety). |
| `PmmError::NoContiguousRegion` | فشل العثور على كتلة متصلة بحجم `count` نتيجة لتفتت الذاكرة (Fragmentation). | إعلام سائق العتاد (مثل NVMe) لتقسيم الطلب عبر قوائم Scatter-Gather (PRP/SGL). |

                

## 5. الضمانات الرياضية الخمس المثبتة بـ Kani (Formal Proofs)

                

تم إثبات خمس خواص رياضية مطلقة على مستوى البتات باستخدام **Kani Model Checker**، تضمن رياضياً استحالة حدوث أي خلل في إدارة الذاكرة:

                

| رقم الإثبات | الاسم البرمجي للـ Harness | الصيغة الرياضية المثبتة رسمياً |
| --- | --- | --- |
| **الإثبات 1** | `proof_free_count_matches_zero_bits` | $$\text{free\_count} = \sum_{w \in \text{bitmap}} \text{count\_zeros}(w)$$<br>عداد الذاكرة الحرة يطابق دائماً وبدقة 100% عدد البتات الصفرية في الشريحة. |
| **الإثبات 2** | `proof_alloc_returns_aligned_free_frame` | $$\forall a \in \text{alloc}(), \quad a \equiv 0 \pmod{4096} \land \text{was\_free}(a) \land \text{is\_used}(a)$$<br>كل عنوان يتم تخصيصه محاذٍ لـ 4KB، وكان حراً وتحول لمستخدم قطيعاً. |
| **الإثبات 3** | `proof_dealloc_clears_bit_and_increments` | $$\text{dealloc}(a) = \text{Ok}(()) \implies \neg\text{is\_used}(a) \land \Delta\text{free\_count} = +1$$<br>التحرير الناجح يصفر البت بدقة ويزيد العداد بواحد مستحيلاً تكرار التحرير. |
| **الإثبات 4** | `proof_reserved_pages_never_freed` | $$\forall f \in \text{reserved}, \quad \text{mark\_range\_free}(...) \implies \text{is\_used}(f) = \text{true}$$<br>الصفحات المحجوزة منيعة رياضياً ضد التحرير حتى لو شملها نطاق تحرير واسع. |
| **الإثبات 5** | `proof_alloc_contiguous_guarantees_block` | $$\text{alloc\_contiguous}(N) = \text{Ok}(b) \implies \forall i \in [0, N), \quad \text{is\_used}(b + 4096 \times i)$$<br>التخصيص المتصل يضمن متتالية مستمرة وخالية من أي فجوات لجميع الإطارات المطلوبة. |
