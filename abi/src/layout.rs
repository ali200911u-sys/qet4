// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// abi/src/layout.rs
//
// الثوابت المعمارية الثابتة المشتركة بين البوتلودر والنواة
// يحسم هذا الملف نهاية نطاق النواة (32MB) مرة واحدة للجميع.

/// حجم الصفحة الواحدة بالبايت (x86_64 4KB normal pages)
pub const PAGE_SIZE: u64 = 4096;

/// نهاية عتاد النظام التقليدي (الـ BIOS legacy area)
pub const LEGACY_AREA_END: u64 = 0x10_0000; // 1MB

/// بداية نطاق النواة الفيزيائي (فوق legacy 1MB)
pub const KERNEL_AREA_START: u64 = 0x10_0000; // 1MB

/// نهاية نطاق النواة الفيزيائي — الحد الموحد للبوتلودر والكرنل
/// أي segment لنواة بعنوان فيزيائي ≥ هذه القيمة يُرفض
pub const KERNEL_AREA_END: u64 = 0x200_0000; // 32MB

/// الحد الأقصى لمناطق الذاكرة في BootInfo (رُفع من 64 إلى 256)
pub const MAX_MEMORY_REGIONS: usize = 256;

// ── ضمانات وقت الترجمة ───────────────────────────────────────────────────────

const _: () = {
    assert!(KERNEL_AREA_START < KERNEL_AREA_END,
        "KERNEL_AREA_START must be < KERNEL_AREA_END");
    assert!(KERNEL_AREA_START % PAGE_SIZE == 0,
        "KERNEL_AREA_START must be page-aligned");
    assert!(KERNEL_AREA_END % PAGE_SIZE == 0,
        "KERNEL_AREA_END must be page-aligned");
    assert!(LEGACY_AREA_END % PAGE_SIZE == 0,
        "LEGACY_AREA_END must be page-aligned");
};
