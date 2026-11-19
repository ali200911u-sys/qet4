---
id: milestone-22
number: "22"
title: "المرحلة 22: حزمة qet4_vmm — تجريد جداول الصفحات 4-Level Paging عبر Traits"
date: "2026-10-25"
time: "03:21 PM"
timezone: "GMT+3"
tag: "memory"
tag_label: "الذاكرة الافتراضية"
summary: "تجريد جداول الذاكرة الافتراضية رباعية المستويات عبر واجهة PageTableOps ونقلها من الكود المبعثر إلى مكتبة نقية قابلة للاختبار الرياضي على الـ Host."
---

# 🏆 Milestone: qet4_vmm — Pure Virtual Memory Manager
> **التاريخ:** 2026-10-25 | **المرحلة:** Phase 23

---

## 📌 الهدف

تحويل إدارة الصفحات رباعية المستويات (4-Level Paging) من كود مبعثر في `kernel/mm/vmm.rs` يعتمد على `unsafe` مباشر ومؤشرات عشوائية، إلى مكتبة مستقلة ونقية تماماً (`no_std`, zero dependencies) قابلة للاختبار على الـ Host والتحقق رياضياً.

---

## 🏗️ الهيكل المُنشأ

```
vmm/
├── src/
│   ├── addr.rs     ← فهارس العنوان (pml4/pdp/pd/pt_idx) + canonical check + validate_user_range
│   ├── entry.rs    ← PageTableEntry (64-bit) + 9 أعلام PTE + ADDR_MASK + merge_flags
│   ├── error.rs    ← VmmError (6 أنواع صريحة)
│   ├── table.rs    ← FrameAllocator + PhysAccess traits + map/translate/unmap/update_flags
│   ├── space.rs    ← create_user_space + validate_user_buffer
│   └── lib.rs      ← pub exports + 16 اختبار + 5 إثباتات Kani
├── Cargo.toml          ← zero dependencies, LicenseRef-Custom
├── rust-toolchain.toml ← nightly-2025-03-02
├── .cargo/config.toml  ← build-std=[] (عزل workspace)
├── SPEC.md             ← مواصفات رياضية رسمية (5 invariants)
├── test.sh             ← اختبارات الوحدة من /tmp معزول
├── kani.sh             ← إثباتات Kani الرياضية
└── pack.sh             ← ضغط الحزمة بدون target/
```

---

## 🧱 المبدأ الأساسي: Trait-based Design

لا تعتمد المكتبة على عتاد مباشر — كل وصول للذاكرة الفيزيائية يمر عبر Traits:

```rust
trait FrameAllocator {
    fn alloc_frame(&mut self) -> Option<u64>;  // حجز إطار 4KB
    fn free_frame(&mut self, phys: u64);        // تحرير إطار
}

trait PhysAccess {
    fn read_entry(&self, phys: u64, idx: usize) -> PageTableEntry;
    fn write_entry(&mut self, phys: u64, idx: usize, entry: PageTableEntry);
    fn zero_frame(&mut self, phys: u64);        // ← القاعدة الذهبية
}
```

في النواة: `phys == virt` (Identity Map). في الاختبارات: `HashMap<u64, [u64;512]>`.

---

## ⚙️ الـ API

```rust
// ربط وفك ربط وترجمة
map_page(mem, alloc, pml4, virt, phys, flags) -> Result<(), VmmError>
translate(mem, pml4, virt)                    -> Option<u64>  // ← يُضيف الإزاحة
unmap_page(mem, pml4, virt)                   -> Option<u64>  // ← يُرجع الإطار
update_flags(mem, pml4, virt, new_flags)      -> ()

// إدارة فضاء العناوين
create_user_space(mem, alloc, boot_pml4)      -> Result<u64, VmmError>
validate_user_buffer(mem, pml4, ptr, len, write) -> bool

// فحص العناوين
is_canonical(addr)      -> bool
check_page_addr(addr)   -> Result<(), VmmError>
validate_user_range(ptr, len) -> bool
```

**VmmError:**
`NonCanonical | NotAligned | AlreadyMapped | OutOfFrames | NotMapped | InvalidUserPtr`

---

## 🔑 القاعدة الذهبية: تصفير الجداول الجديدة

```
أي إطار يُخصص لجدول وسيط → zero_frame() فوراً قبل أي استخدام.
بدون التصفير: الإدخالات القديمة مع PRESENT=1 → corruption صامت.
```

---

## 🔧 ما تم تغييره في النواة

| الملف | التغيير |
|-------|---------|
| `Cargo.toml` (جذر) | `qet4_vmm = { path = "vmm" }` |

> `kernel/mm/vmm.rs` يبقى كما هو — `qet4_vmm` تُستخدم كمرجع ومكتبة اختبار مستقلة. الدمج الكامل تدريجي في Phase 24.

---

## 🧪 نتائج الاختبارات

**16/16 unit tests** ✅ — `cargo +nightly-2025-03-02 test`

| الاختبار | |
|----------|-|
| test_index_extraction | ✅ |
| test_index_extraction_user | ✅ |
| test_non_canonical_rejected | ✅ |
| test_canonical_valid | ✅ |
| test_pte_flags_and_addr | ✅ |
| test_pte_addr_not_corrupted_by_flags | ✅ |
| test_map_single_page | ✅ |
| test_double_map_rejected | ✅ |
| test_translate_with_offset | ✅ |
| test_unmap_clears_entry | ✅ |
| test_out_of_frames | ✅ |
| test_merge_flags | ✅ |
| test_user_space_isolation | ✅ |
| test_validate_user_buffer_rejects_kernel_addr | ✅ |
| test_validate_user_buffer_overflow | ✅ |
| test_new_tables_zeroed | ✅ |

---

## 🔬 إثباتات Kani (5 إثباتات — `vmm/kani.sh`)

| الإثبات | الضمان الرياضي |
|---------|----------------|
| `proof_offset_preserved` | `translate(V) & 0xFFF == V & 0xFFF` |
| `proof_canonical_roundtrip` | `assemble(split(V)) == V` لأي عنوان كانوني |
| `proof_flags_dont_corrupt_addr` | الأعلام لا تشوّه العنوان في bits[12..51] |
| `proof_privilege_isolation` | إدخال بدون USER لا يُقرأ كـ user-accessible |
| `proof_unmap_determinism` | `unmap(V)` → `translate(V) == None` دائماً |

> تُشغَّل عند الطلب بـ `bash vmm/kani.sh` (unwind 2-3 لتجنب استهلاك الذاكرة).

---

## ✅ نتيجة QEMU

```
[mm] PMM: 447MB free / 4096MB total (114607 pages)
IDT: OK | PMM: OK | VMM: OK | Heap: OK
Memory: 447 MB free
```

---

## 🚀 كيفية التشغيل

```bash
bash vmm/test.sh   # 16 اختبار وحدة
bash vmm/kani.sh   # 5 إثباتات Kani (عند الطلب)
bash vmm/pack.sh   # تحزيم نظيف
```
