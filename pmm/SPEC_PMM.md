# 📐 مواصفات مخصص الذاكرة الفيزيائية — Formal Specification (`qet4_pmm`)

> **المكون:** `qet4_pmm` (`FramePool<'a>`)  
> **البيئة:** `#![no_std]` (Host Testable + Pure Kernel Driver)  
> **التبعيات:** صفر مكتبات خارجية (Zero Dependencies)  
> **حجم الإطار (Page Size):** 4096 بايت (4KB)  
> **النطاق الأقصى:** 4GB RAM (1,048,576 إطار فيزيائي) عبر شريحة بتات 128KB  

---

## 1. الهيكل المعماري (Architecture)

```rust
pub struct FramePool<'a> {
    pub(crate) bitmap:     &'a mut [u64], // 1 = مستخدم، 0 = حر
    pub(crate) reserved:   &'a [u64],     // 1 = محجوز دائماً (BIOS/Kernel)
    pub(crate) free_count: usize,         // عدد الصفحات الحرة المتاحة
    pub(crate) max_frames: usize,         // bitmap.len() * 64
}
```

### مبادئ التصميم:
1. **صفر متغيرات عامة (`No static`):** كل الحالة مخزنة في شرائح يمررها المستدعي.
2. **صفر عمليات ذرية (`No atomics`):** العمليات نقية، وتتولى النواة حمايتها عبر `SpinlockIrq`.
3. **صفر طباعة (`No I/O`):** لا تعتمد على `serial_log!` أو أي كود منصة.
4. **أخطاء صريحة (`Explicit Errors`):** استخدام `enum PmmError` بدون panics.

---

## 2. مصفوفة الأخطاء الصريحة (`PmmError`)

| الخطأ | السبب الرياضي / المعماري |
| :--- | :--- |
| `OutOfMemory` | عدد الإطارات الحرة `free_count == 0` أو لا يوجد بت صفري متاح. |
| `DoubleFree` | محاولة تحرير صفحة حرة بالفعل (البت يساوي `0`). |
| `PageReserved` | محاولة تحرير صفحة محجوزة في مصفوفة `reserved` (مثل نطاق BIOS/Kernel). |
| `UnalignedAddress` | العنوان الممرر غير محاذٍ لحدود الصفحة (`addr % 4096 != 0`). |
| `OutOfRange` | رقم الإطار يتجاوز الحد الأقصى للمصفوفة (`frame >= max_frames`). |
| `InvalidSize` | طلب تخصيص كتلة متصلة بحجم صفر أو حجم أكبر من السعة الكلية. |
| `NoContiguousRegion` | لا يوجد نطاق متصل بحجم `count` من الصفحات الحرة. |

---

## 3. الضمانات الرياضية المثبتة بـ Kani (Invariants)

1. **تطابق عداد الذاكرة (`Free Count Invariant`):**
   $$\text{free\_count} = \sum_{w \in \text{bitmap}} \text{count\_zeros}(w)$$
2. **محاذاة وسلامة التخصيص (`Alloc Correctness`):**
   $$\forall \text{addr} \in \text{alloc}(), \quad \text{addr} \equiv 0 \pmod{4096} \land \text{was\_free}(\text{addr}) \land \text{is\_used}(\text{addr})$$
3. **سلامة التحرير ومقاومة Double-Free (`Dealloc Correctness`):**
   $$\text{dealloc}(\text{addr}) = \text{Ok}(()) \iff \text{is\_used}(\text{addr}) \land \neg\text{is\_reserved}(\text{addr})$$
4. **مناعة الصفحات المحجوزة (`Reserved Page Immunity`):**
   $$\forall f \in \text{reserved}, \quad \text{mark\_range\_free}(...) \implies \text{is\_used}(f) = \text{true}$$
5. **تكامل التخصيص المتصل (`Contiguous Allocation Invariant`):**
   $$\text{alloc\_contiguous}(N) = \text{Ok}(\text{base}) \implies \forall i \in [0, N), \quad \text{is\_used}(\text{base} + 4096 \times i)$$
