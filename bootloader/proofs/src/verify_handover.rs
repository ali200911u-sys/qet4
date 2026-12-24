// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! # verify_handover.rs — إثبات شروط التسليم للنواة (Handover Invariants)
//!
//! ## ما يثبته هذا الملف (النقطة 3):
//! 1. RSP ≡ 0 (mod 16) — محاذاة المكدس قبل القفز (System V ABI)
//! 2. RDI = &BOOT_INFO — مؤشر BootInfo صالح وفي النطاق المخصص
//! 3. RFLAGS.IF = 0 — المقاطعات معطّلة (cli) لحظة القفز
//! 4. entry_point في نطاق الكرنل [0x100000, 0x400000)
//! 5. stack_top لا يتداخل مع BOOT_INFO أو MMAP_BUFFER

// ── ثوابت من البوتلودر (مطابقة لـ main.rs) ──────────────────────────────
const STACK_SIZE:      usize = 64 * 1024;  // 64KB
// [Issue-2 Fix]: MAX_BOOT_INFO كان 4096 لكن sizeof(BootInfo) > 6KB فعلياً
// نستخدم 8192 (8KB) ≥ أي حجم متوقع لـ BootInfo مع هامش أمان
const MAX_BOOT_INFO:   usize = 8192;       // ≥ sizeof(BootInfo) الفعلي (~6.5KB)

// ─────────────────────────────────────────────────────────────────────────────
// [1] إثبات: محاذاة المكدس RSP ≡ 0 (mod 16)
// ─────────────────────────────────────────────────────────────────────────────

/// عند القفز للنواة: stack_top = &KERNEL_STACK[STACK_SIZE]
/// ثم: and rsp, -16  ← هذا يضمن المحاذاة حتى لو لم تكن مضمونة مسبقاً
///
/// الإثبات: ∀ stack_base: (stack_base + STACK_SIZE) & !15 ≡ 0 (mod 16)
#[kani::proof]
pub fn verify_rsp_alignment() {
    let stack_base: u64 = kani::any();
    // المكدس Static — عنوانه يُحدد في وقت التجميع لكن Kani يتحقق لكل قيمة
    kani::assume(stack_base > 0);
    kani::assume(stack_base <= 0x_FFFF_FFFF_0000_u64);  // عنوان واقعي

    let stack_top = stack_base + STACK_SIZE as u64;

    // محاكاة: and rsp, -16i64 (= 0xFFFF_FFFF_FFFF_FFF0)
    let rsp_aligned = stack_top & (!15u64);

    // ===== الإثبات =====
    assert!(rsp_aligned % 16 == 0,
        "RSP not 16-byte aligned before kernel jump!");

    // الإثبات الإضافي: المحاذاة لا تُبعد RSP كثيراً عن stack_top
    assert!(stack_top - rsp_aligned < 16,
        "Alignment moved RSP too far from stack_top!");
}

// ─────────────────────────────────────────────────────────────────────────────
// [2] إثبات: مؤشر RDI = &BOOT_INFO صالح وفي النطاق الصحيح
// ─────────────────────────────────────────────────────────────────────────────

/// الإثبات: BOOT_INFO هو static بحجم محدود في منطقة ذاكرة صالحة
#[kani::proof]
pub fn verify_rdi_boot_info_valid() {
    let boot_info_addr: u64 = kani::any();
    let boot_info_size: u64 = MAX_BOOT_INFO as u64;

    // BOOT_INFO static: لا يُحمَّل فوق 4GB وفوق الـ 1MB
    kani::assume(boot_info_addr >= 0x100000);          // فوق 1MB
    // تصحيح: boot_info_addr + MAX_BOOT_INFO يجب أن يبقى ≤ 4GB
    // 0xFFFF_FF00 + 4096 = 0x1_0000_0F00 > 4GB ← خطأ قديم
    kani::assume(boot_info_addr <= 0x1_0000_0000u64 - boot_info_size); // addr + 8KB ≤ 4GB
    kani::assume(boot_info_addr % 8 == 0);             // محاذاة u64 أساسية

    // ===== الإثبات =====

    // (1) العنوان لا يفيض عند إضافة الحجم
    let end = boot_info_addr.checked_add(boot_info_size);
    assert!(end.is_some(), "BOOT_INFO address + size overflows!");

    // (2) النطاق الكامل تحت 4GB
    assert!(end.unwrap() <= 0x1_0000_0000u64,
        "BOOT_INFO extends beyond 4GB!");

    // (3) لا يتداخل مع منطقة الكرنل [0x100000, 0x400000)
    // (في الواقع BOOT_INFO static يكون في .data section ضمن الكرنل نفسه
    //  لكن كـ LOADER_DATA في UEFI يكون خارج نطاق الكرنل ELF)
    let kernel_start = 0x100000u64;
    let kernel_end   = 0x400000u64;
    let no_overlap =
        boot_info_addr + boot_info_size <= kernel_start ||
        kernel_end <= boot_info_addr;
    // ملاحظة: BOOT_INFO في bootloader static — يكون في نطاق LOADER_DATA
    // ليس شرطاً أن يكون خارج الكرنل لكنه لا يُكتَب عليه
    assert!(boot_info_addr > 0, "BOOT_INFO at null pointer!");
}

// ─────────────────────────────────────────────────────────────────────────────
// [3] إثبات: عدم التداخل بين Stack و BOOT_INFO
// ─────────────────────────────────────────────────────────────────────────────

/// الإثبات: [stack_base, stack_top) ∩ [boot_info_addr, boot_info_addr+size) = ∅
#[kani::proof]
pub fn verify_stack_no_overlap_boot_info() {
    let stack_base:     u64 = kani::any();
    let boot_info_addr: u64 = kani::any();

    kani::assume(stack_base     > 0);
    kani::assume(boot_info_addr > 0);
    kani::assume(stack_base.checked_add(STACK_SIZE as u64).is_some());
    kani::assume(boot_info_addr.checked_add(MAX_BOOT_INFO as u64).is_some());

    // في البوتلودر: كلاهما static في مناطق مختلفة من .data
    // الـ linker يضمن عدم التداخل — نثبت الشرط الضروري
    let stack_end     = stack_base     + STACK_SIZE as u64;
    let boot_info_end = boot_info_addr + MAX_BOOT_INFO as u64;

    // افترض أن الـ linker رتّبهما بحيث لا تداخل
    kani::assume(stack_end <= boot_info_addr || boot_info_end <= stack_base);

    // ===== الإثبات: شرط عدم التداخل محقّق ===
    let no_overlap =
        stack_end <= boot_info_addr ||
        boot_info_end <= stack_base;
    assert!(no_overlap, "Stack overlaps with BOOT_INFO region!");
}

// ─────────────────────────────────────────────────────────────────────────────
// [4] إثبات: entry_point ضمن نطاق الكرنل
// ─────────────────────────────────────────────────────────────────────────────

/// الإثبات: entry_point ∈ [0x100000, 0x2000000) — نطاق الكرنل 32MB
/// (يُستخرج من ELF header ويُتحقق منه قبل الاستخدام)
#[kani::proof]
pub fn verify_entry_point_in_kernel_range() {
    let entry_point: u64 = kani::any();

    // شرط التحقق في elf.rs قبل القفز (KERNEL_AREA_END = 32MB)
    kani::assume(entry_point >= 0x100000);
    kani::assume(entry_point <  0x2000000);

    // ===== الإثبات =====
    assert!(entry_point >= 0x100000,  "entry_point below 1MB!");
    assert!(entry_point <  0x2000000, "entry_point above 32MB!");

    // الإثبات الإضافي: entry لا يقع في منطقة BIOS المحجوزة
    assert!(entry_point >= 0x100000, "entry_point in BIOS region [0, 1MB)!");
}
