---
id: milestone-20
number: "20"
title: "المرحلة 20: حزمة qet4_pmm — مدير الذاكرة الفيزيائية النقي و Bitmap Allocator"
date: "2026-10-24"
time: "08:42 PM"
timezone: "GMT+3"
tag: "memory"
tag_label: "الذاكرة الفيزيائية"
summary: "فصل إدارة الذاكرة الفيزيائية إلى حزمة مستقلة نقية تماماً بلا حالة داخلية (zero-alloc)، مع 5 إثباتات رياضية بـ Kani وإدارة 4GB من الذاكرة."
---

# 🏆 Milestone: qet4_pmm — Physical Memory Manager
> **التاريخ:** 2026-10-24 | **المرحلة:** Phase 20

---

## 📌 الهدف

تحويل إدارة الذاكرة الفيزيائية من كود مدمج مع النواة يعتمد على `static AtomicU64`، إلى حزمة مستقلة ونقية لا تحتوي أي حالة داخلية، قابلة للاختبار على الـ Host والتحقق رياضياً بـ Kani.

---

## 🏗️ الهيكل المُنشأ

```
pmm/
├── src/lib.rs          ← FramePool + PmmError + اختبارات + إثباتات Kani
├── Cargo.toml          ← zero dependencies, LicenseRef-Custom
├── rust-toolchain.toml ← nightly-2025-03-02
├── .cargo/config.toml  ← build-std=[] (عزل workspace)
├── SPEC_PMM.md         ← مواصفات رياضية رسمية
├── test.sh             ← اختبارات الوحدة من /tmp معزول
├── kani.sh             ← إثباتات Kani الرياضية
└── pack.sh             ← ضغط الحزمة بدون target/
```

---

## ⚙️ الـ API

```rust
FramePool::new(bitmap: &mut [u64], reserved: &[u64]) -> FramePool
pool.alloc()                   -> Result<PhysAddr, PmmError>
pool.alloc_contiguous(n)       -> Result<PhysAddr, PmmError>
pool.dealloc(addr)             -> Result<(), PmmError>
pool.mark_range_free(s, e)     -> ()
pool.free_frames() / free_mb() -> usize / u64
```

**PmmError:**
`OutOfMemory | DoubleFree | PageReserved | UnalignedAddress | OutOfRange | InvalidSize | NoContiguousRegion`

---

## 🔧 ما تم تغييره في النواة

| الملف | التغيير |
|-------|---------|
| `kernel/mm/mod.rs` | أُعيد كتابته: مغلّف خفيف حول `qet4_pmm` + `spin::Mutex<FramePool>` |
| `kernel/mm/fb.rs` | نُقل منطق `FramebufferInfo` من mod.rs إلى ملف مستقل |
| `Cargo.toml` (جذر) | `qet4_pmm = { path = "pmm" }` |

**Bitmap قبل/بعد:**

| | قبل | بعد |
|--|-----|-----|
| حجم Bitmap | 4KB (128MB) | 128KB (4GB) |
| QEMU 512MB | 108MB free | **473MB free** ×4.4 🚀 |

---

## 🧪 نتائج الاختبارات

**13/13 unit tests** ✅ — `cargo +nightly-2025-03-02 test`

| الاختبار | |
|----------|-|
| test_initial_all_used | ✅ |
| test_mark_free_and_alloc | ✅ |
| test_alloc_dealloc_cycle | ✅ |
| test_double_free_rejected | ✅ |
| test_reserved_page_not_freed | ✅ |
| test_dealloc_reserved_rejected | ✅ |
| test_unaligned_address_rejected | ✅ |
| test_out_of_range_rejected | ✅ |
| test_out_of_memory | ✅ |
| test_alloc_contiguous_basic | ✅ |
| test_alloc_contiguous_fragmented | ✅ |
| test_free_count_invariant | ✅ |
| test_invalid_contiguous_size | ✅ |

---

## 🔬 إثباتات Kani (5/5 ✅)

| الإثبات | الضمان |
|---------|--------|
| `proof_free_count_matches_zero_bits` | عداد الحرة = البتات الصفرية دائماً |
| `proof_alloc_returns_aligned_free_frame` | التخصيص محاذٍ + يُحدّث العداد |
| `proof_dealloc_only_succeeds_for_used_non_reserved` | التحرير يرفض الحالات الخاطئة |
| `proof_reserved_pages_stay_used` | المحجوز لا يتحول لحر أبداً |
| `proof_contiguous_alloc_uses_free_frames` | الكتل المتصلة كانت حرة + العداد صحيح |

---

## ✅ نتيجة QEMU

```
[mm] PMM: 473MB free / 512MB total (121327 pages)
IDT: OK | PMM: OK | VMM: OK | Heap: OK
Memory: 473 MB free
```

---

## 🚀 كيفية التشغيل

```bash
bash pmm/test.sh   # 13 اختبار وحدة
bash pmm/kani.sh   # 5 إثباتات Kani
```

