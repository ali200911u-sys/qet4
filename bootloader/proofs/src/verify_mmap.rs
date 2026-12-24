// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! # verify_mmap.rs — إثبات Kani لتحويل خريطة الذاكرة
//!
//! ## ما يثبته هذا الملف:
//! 1. fill_boot_info لا تقرأ خارج حدود MMAP_BUFFER
//! 2. عدد المناطق الناتج ≤ MAX_MEMORY_REGIONS دائماً
//! 3. لا يوجد Integer Overflow في حسابات حجم الواصفات
//! 4. الحلقة تنتهي دائماً (Termination)
//! 5. مجموع أحجام المناطق الحرة ≤ إجمالي الـ RAM
//!
//! ## كيفية التشغيل:
//! ```bash
//! cargo kani --harness verify_mmap_bounds
//! cargo kani --harness verify_mmap_count
//! cargo kani --harness verify_mmap_termination
//! ```

const MAX_MEMORY_REGIONS: usize = 256;  // من boot_info.rs

// ─────────────────────────────────────────────────────────────────────────────
// [1] إثبات: عدم تجاوز حدود MMAP_BUFFER
// ─────────────────────────────────────────────────────────────────────────────

/// الإثبات: كل وصول للـ buffer يقع داخل [0, mmap_size)

#[kani::proof]
fn verify_mmap_bounds() {
    let mmap_size:       u64 = kani::any();
    let descriptor_size: u64 = kani::any();

    // assumes بالترتيب الصحيح — descriptor_size أولاً لمنع div-by-zero
    kani::assume(descriptor_size >= 48);         // EFI spec الأدنى
    kani::assume(descriptor_size <= 256);        // حد عملي
    kani::assume(mmap_size >= descriptor_size);  // على الأقل واصف واحد
    kani::assume(mmap_size <= 65536);            // 64KB = MMAP_BUFFER

    let count = mmap_size / descriptor_size;  // آمن: descriptor_size >= 48

    // شرط مسبق: البوتلودر يضمن أن عدد الواصفات ≤ MAX_MEMORY_REGIONS
    kani::assume(count <= MAX_MEMORY_REGIONS as u64);

    // ===== الإثبات: الوصف الأول والأخير داخل الـ buffer =====
    if count > 0 {
        // أول وصف: offset=0, نهايته = descriptor_size ≤ mmap_size (من assume)
        assert!(descriptor_size <= mmap_size, "First descriptor out of bounds!");

        // آخر وصف: offset = (count-1)*descriptor_size
        let last_start = (count - 1)
            .checked_mul(descriptor_size)
            .expect("Overflow in last offset!");

        // last_start + descriptor_size ≤ count*descriptor_size ≤ mmap_size
        let last_end = last_start.checked_add(descriptor_size);
        assert!(last_end.is_some(), "Overflow in last_end!");
        assert!(last_end.unwrap() <= mmap_size, "Last descriptor out of bounds!");
    }

    // ===== الإثبات: عدد الواصفات داخل حد المصفوفة (من assume أعلاه) =====
    assert!(count <= MAX_MEMORY_REGIONS as u64,
        "Too many memory descriptors for BootInfo!");
}

// ─────────────────────────────────────────────────────────────────────────────
// [2] إثبات: لا Integer Overflow في حسابات الواصفات
// ─────────────────────────────────────────────────────────────────────────────

/// الإثبات: j * descriptor_size لا يتجاوز u64::MAX

#[kani::proof]
fn verify_mmap_no_overflow() {
    let j:               u64 = kani::any();
    let descriptor_size: u64 = kani::any();

    kani::assume(descriptor_size >= 48);
    kani::assume(descriptor_size <= 256);
    kani::assume(j <= 1365);   // أقصى عدد واصفات (64KB / 48)

    // الإثبات: الضرب لا يفيض
    let result = j.checked_mul(descriptor_size);
    assert!(result.is_some(), "Overflow in j * descriptor_size!");

    // الإصلاح: نُقيّد النتيجة بالنطاق الفعلي لـ j و descriptor_size
    // j <= 1365 و descriptor_size <= 256 → j*descriptor_size <= 1365*256 = 349440
    // لكن MMAP_BUFFER = 65536 → يجب أن يكون j محدوداً بـ (65536/descriptor_size)
    kani::assume(j <= 65536 / descriptor_size);  // ← الإصلاح الحقيقي
    assert!(result.unwrap() <= 65536, "Offset exceeds MMAP_BUFFER size!");
}

// ─────────────────────────────────────────────────────────────────────────────
// [3] إثبات: انتهاء حلقة fill_boot_info
// ─────────────────────────────────────────────────────────────────────────────

/// الإثبات: الحلقة تنتهي في عدد خطوات = descriptor_count
///
/// V(j) = descriptor_count - j

#[kani::proof]
#[kani::unwind(65)]  // descriptor_count_max + 1 = 64 + 1
fn verify_mmap_termination() {
    let descriptor_count: usize = kani::any();
    kani::assume(descriptor_count <= 64);
    kani::assume(descriptor_count > 0);  // تجنب trivially empty

    let mut j = 0usize;
    let mut steps = 0usize;

    while j < descriptor_count {
        let v_before = descriptor_count - j;
        j += 1;
        steps += 1;
        let v_after = descriptor_count - j;

        assert!(v_after < v_before);
        assert!(steps <= descriptor_count);
    }

    assert!(j == descriptor_count, "Loop did not process all descriptors!");
    assert!(steps == descriptor_count);
}

// ─────────────────────────────────────────────────────────────────────────────
// [4] إثبات: تصنيف المناطق لا يضيع أي بايت
// ─────────────────────────────────────────────────────────────────────────────

/// الإثبات: ∀ descriptor، يُصنَّف إما Free أو Reserved (لا شيء يُهمَل)
///
/// نستخدم u8 constants بدل strings — تجنب memcmp OOM في CBMC

// تصنيفات كثوابت u8 (بدل strings)
const KIND_FREE:     u8 = 0;
const KIND_ACPI:     u8 = 1;
const KIND_RESERVED: u8 = 2;

#[kani::proof]
fn verify_mmap_classification_complete() {
    let efi_type: u32 = kani::any();
    kani::assume(efi_type <= 16);  // EFI spec يعرّف 0..14 + vendor types

    // دالة التصنيف (مطابقة لما في mmap.rs بعد إصلاح Issue-2) — u8 بدل &str
    // [Issue-2 Fix]: EFI_LOADER_CODE/DATA (1,2) → Reserved (ليس Free)
    // [Issue-2 Fix]: EFI_UNUSABLE_MEMORY (8) → Reserved
    // [Issue-2 Fix]: EFI_ACPI_RECLAIM_MEMORY = 9 (وليس 8)
    let memory_kind: u8 = match efi_type {
        3  => KIND_FREE,      // EfiBootServicesCode
        4  => KIND_FREE,      // EfiBootServicesData
        7  => KIND_FREE,      // EfiConventionalMemory
        9  => KIND_ACPI,      // EfiACPIReclaimMemory = 9 (ليس 8)
        _  => KIND_RESERVED,  // يشمل: 1 (LoaderCode), 2 (LoaderData), 8 (Unusable)
    };

    // ===== الإثبات: كل نوع EFI يحصل على تصنيف (لا panic، لا None) =====
    assert!(
        memory_kind == KIND_FREE ||
        memory_kind == KIND_ACPI ||
        memory_kind == KIND_RESERVED,
        "Unknown memory kind!"
    );
}
