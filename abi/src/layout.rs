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

// ── النصف السفلي الكانوني (فضاء المستخدم — مشترك 128GB عبر x86_64/ARM64/RISC-V) ──

/// بداية كود المستخدم الافتراضية
pub const USER_CODE_BASE: u64 = 0x0000_0000_8000_0000; // 2GB

/// بداية نطاق كومة المستخدم المنخفضة
pub const USER_HEAP_BASE: u64 = 0x0000_0000_8100_0000;

/// عنوان تعيين initramfs (Q4RD) للقراءة فقط في مهمة الجذر (Ring 3)
pub const USER_INITRD_BASE: u64 = 0x0000_0000_8800_0000;

/// بداية حيز مكدسات المستخدم (256MB: 0x9000_0000 .. 0xA000_0000)
pub const USER_STACK_BASE: u64 = 0x0000_0000_9000_0000;

/// بداية نطاق الذاكرة الافتراضية الموسّع للمستخدم فوق فجوة 3..4GB
pub const USER_EXT_BASE: u64 = 0x0000_0001_0000_0000;

/// السقف النهائي لفضاء عناوين المستخدم (`128 GB`) — متوافق قانونياً مع `x86_64` و`AArch64` و`RISC-V Sv39/Sv48`
pub const USER_SPACE_END: u64 = 0x0000_0020_0000_0000;

// ── النصف العلوي الكانوني (Higher-Half Kernel — صالح لـ x86_64/ARM64/Sv39/Sv48) ──

/// قناع النصف العلوي (DPM) — يُضاف للعنوان الفيزيائي للوصول له من النصف العلوي
/// 0xFFFF_8000_0000_0000 = PML4[256] × 512GB
pub const KERNEL_DPM_BASE: u64 = 0xFFFF_8000_0000_0000;

/// عنوان الربط الافتراضي للنواة في النصف العلوي الكانوني
/// PML4[511] → PDPT_KERN[0..447]
pub const KERNEL_VIRT_BASE: u64 = 0xFFFF_FF80_0000_0000;

/// عنوان الـ Framebuffer في النصف العلوي (`PDPT_KERN[448]`) خارج فضاء المستخدم تماماً
pub const FB_VIRT_BASE: u64 = 0xFFFF_FFF0_0000_0000;

/// بداية كومة النواة في النصف العلوي (`PDPT_KERN[452]`)
pub const HEAP_START: u64 = 0xFFFF_FFF1_0000_0000;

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
    assert!(USER_CODE_BASE < USER_HEAP_BASE, "USER_CODE_BASE < USER_HEAP_BASE");
    assert!(USER_HEAP_BASE < USER_INITRD_BASE, "USER_HEAP_BASE < USER_INITRD_BASE");
    assert!(USER_INITRD_BASE < USER_STACK_BASE, "USER_INITRD_BASE < USER_STACK_BASE");
    assert!(USER_STACK_BASE < USER_EXT_BASE, "USER_STACK_BASE < USER_EXT_BASE");
    assert!(USER_EXT_BASE < USER_SPACE_END, "USER_EXT_BASE < USER_SPACE_END");
    assert!(USER_INITRD_BASE % PAGE_SIZE == 0,
        "USER_INITRD_BASE must be page-aligned");
    assert!(USER_SPACE_END % PAGE_SIZE == 0,
        "USER_SPACE_END must be page-aligned");
    assert!(KERNEL_DPM_BASE < KERNEL_VIRT_BASE, "DPM < KERNEL_VIRT_BASE");
    assert!(KERNEL_VIRT_BASE < FB_VIRT_BASE, "KERNEL_VIRT_BASE < FB_VIRT_BASE");
    assert!(FB_VIRT_BASE < HEAP_START, "FB_VIRT_BASE < HEAP_START");
};
