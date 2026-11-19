---
id: milestone-21
number: "21"
title: "المرحلة 21: حزمة qet4_heap — مخصص الكومة النقي مع دمج الكتل Coalescing"
date: "2026-10-25"
time: "02:43 PM"
timezone: "GMT+3"
tag: "memory"
tag_label: "مخصص الكومة (Heap)"
summary: "بناء مخصص كومة نقي خالٍ من تسريب مساحة الحشو (padding leak)، مع دمج ثنائي الاتجاه للكتل المتجاورة لمنع التفتت و5 إثباتات Kani رياضية."
---

# 🏆 Milestone: qet4_heap — Pure Heap Allocator
> **التاريخ:** 2026-10-25 | **المرحلة:** Phase 22

---

## 📌 الهدف

بناء مخصص كومة نقي (`no_std`, zero dependencies) يحل مشكلة تسريب مساحة الحشو (padding leak) التي كانت موجودة في الكود الأصلي، مع دعم الدمج ثنائي الاتجاه (bidirectional coalescing) للتخلص من التفتت.

---

## 🏗️ الهيكل المُنشأ

```
heap/
├── src/lib.rs          ← HeapAllocator + BlockHeader + FreeNode + اختبارات + إثباتات
├── Cargo.toml          ← zero dependencies, LicenseRef-Custom
├── rust-toolchain.toml ← nightly-2025-03-02
├── .cargo/config.toml  ← build-std=[] (عزل workspace)
├── SPEC.md             ← مواصفات رياضية رسمية (5 invariants)
├── test.sh             ← اختبارات الوحدة من /tmp معزول
├── kani.sh             ← إثباتات Kani (5 إثباتات)
└── pack.sh             ← ضغط الحزمة بدون target/
```

---

## 🔑 الإصلاح الجوهري: تسريب الحشو

### المشكلة
عند تخصيص ذاكرة بمحاذاة أكبر من 8 بايت، كان يُضاف حشو (padding) بين رأس الكتلة وبيانات المستخدم. عند التحرير، كانت هذه الحشو المساحة **تُهدر إلى الأبد** لأن الخوارزمية لا تعرف عنها.

### الحل: `BlockHeader.pad`
```
[block_start]
  ... padding (pad bytes) ...
[header: size(8B) | magic(4B) | pad(4B)]  ← pad يُخزَّن هنا
[data → يُرجَع للمستخدم]
```
عند `dealloc(ptr)`:
- `header_addr = ptr - HEADER_SIZE`
- `block_start = header_addr - header.pad`   ← استرجاع دقيق
- **100% من الذاكرة تُعاد**، بما فيها الحشو

---

## ⚙️ الـ API

```rust
HeapAllocator::new()                        -> HeapAllocator
allocator.init(base, size)                  -> Result<(), HeapError>
allocator.alloc(size, align)                -> Result<*mut u8, HeapError>
allocator.dealloc(ptr, size)                -> Result<(), HeapError>
allocator.free_bytes()                      -> usize
```

**HeapError:**
`OutOfMemory | InvalidSize | InvalidAlignment | CorruptHeader | NotInitialized`

---

## 🔧 التحسينات في الكود

| # | التحسين |
|---|---------|
| 1 | `total_needed` مُقرَّب لـ `align_of::<FreeNode>()` — يمنع misaligned FreeNode |
| 2 | `magic = 0x4845_4150` في كل BlockHeader — يكتشف corruption |
| 3 | دمج يسار + يمين عند كل `dealloc` — لا تفتت |
| 4 | `extern crate std` في وحدة الاختبارات لدعم `Vec` على host |

---

## 🔧 ما تم تغييره في النواة

| الملف | التغيير |
|-------|---------|
| `kernel/mm/heap.rs` | أُعيد كتابته: مغلّف خفيف حول `HeapAllocator` + `spin::Mutex` + IRQ save/restore |
| `Cargo.toml` (جذر) | `qet4_heap = { path = "heap" }` |

**ميزة IRQ:** `irq_save()` قبل قفل المخصص، `irq_restore()` بعده — يمنع deadlock من interrupt handlers.

---

## 🧪 نتائج الاختبارات

**13/13 unit tests** ✅ — `cargo +nightly-2025-03-02 test`

| الاختبار | |
|----------|-|
| test_basic_alloc_dealloc | ✅ |
| test_alignment_8 | ✅ |
| test_alignment_16 | ✅ |
| test_alignment_64 | ✅ |
| test_alignment_4096 | ✅ |
| test_padding_leak_zero | ✅ |
| test_multiple_allocs_different_sizes | ✅ |
| test_out_of_memory | ✅ |
| test_zero_size | ✅ |
| test_coalescing_no_fragmentation | ✅ |
| test_corrupt_header_detected | ✅ |
| test_invalid_alignment_not_pow2 | ✅ |
| test_driver_simulation | ✅ |

---

## 🔬 إثباتات Kani (5 إثباتات — `heap/kani.sh`)

| الإثبات | الضمان |
|---------|--------|
| `proof_no_overlap` | لا تداخل بين كتلتين مخصصتين |
| `proof_alignment_maintained` | `ptr % align == 0` دائماً |
| `proof_memory_conservation` | `free_before == free_after` بعد alloc+dealloc |
| `proof_coalescing_complete` | الكومة تعود لحجمها الأصلي بعد تحرير كتلتين متجاورتين |
| `proof_no_padding_leak` | الحشو يُسترجع 100% |

> تُشغَّل عند الطلب بـ `bash heap/kani.sh` — لا تعليق للجهاز.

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
bash heap/test.sh   # 13 اختبار وحدة
bash heap/kani.sh   # 5 إثباتات Kani (عند الطلب)
bash heap/pack.sh   # تحزيم نظيف
```
