// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # تخطيط الذاكرة الافتراضية — مصدر الحقيقة الوحيد
///
/// كل الثوابت المتعلقة بتخطيط الذاكرة مُعرّفة هنا.
/// لا تكتب أرقام عناوين مباشرة في ملفات أخرى!
///
/// ## الخريطة الجديدة (Higher-Half Architecture — Req #1):
/// ```text
/// ── Lower-Half (فضاء المستخدم) ──────────────────────────────
/// 0x0000_0000_0000_0000 ─ 0x0000_7FFF_FFFF_FFFF  (0 .. 128TB)
///   0x8000_0000 ─ 0x8FFF_FFFF  (2 GB)   كود المستخدم (USER_CODE_BASE)
///   0x9000_0000 ─ 0x9FFF_FFFF  (2.25GB) مكدسات المستخدم (USER_STACK_BASE)
///   0xA000_0000                          سقف مساحة المستخدم (USER_SPACE_END)
/// ── Upper-Half (فضاء النواة) ─────────────────────────────────
/// 0xFFFF_8000_0000_0000  KERNEL_DPM_BASE  — خريطة فيزيائية مباشرة DPM
///                          phys → virt عبر: virt = KERNEL_DPM_BASE + phys
/// 0xFFFF_FF80_0000_0000  KERNEL_WINDOW_BASE — نافذة PML4[511] للنواة
///   0xFFFF_FFFF_8000_0000  KERNEL_KSTACK_BASE — مكدسات النواة (بعد HHDM migration)
/// 0x4444_4444_0000        HEAP_START — كومة النواة (محتفظ بها للتوافق)
/// ```

pub use qet4_abi::layout::{
    USER_CODE_BASE, USER_HEAP_BASE, USER_INITRD_BASE, USER_STACK_BASE,
    USER_EXT_BASE, USER_SPACE_END, FB_VIRT_BASE, HEAP_START,
    KERNEL_DPM_BASE,
};

/// Phase 38-A: حجم منطقة مكدس المستخدم الافتراضية (2MB لكل عملية)
/// الصفحات تُحجز on-demand بواسطة Page Fault handler
pub const USER_STACK_VIRT_SIZE: u64 = 0x20_0000; // 2MB
/// عدد الصفحات المُحجزة مبدئياً عند spawn (4 صفحات = 16KB)
pub const USER_STACK_INITIAL_PAGES: usize = 4;

/// عدد صفحات مكدس النواة لكل عملية
pub const KERNEL_STACK_PAGES: usize = 8;

/// حجم مكدس النواة لكل عملية (بالبايت)
pub const KERNEL_STACK_SIZE: usize = KERNEL_STACK_PAGES * 4096; // 32KB

/// بداية مكدسات النواة في النصف العلوي (`PDPT_KERN[510]`)
/// كل slot يحصل على: `KERNEL_KSTACK_BASE + slot * (KERNEL_STACK_SIZE + 4096)`
pub const KERNEL_KSTACK_BASE: u64 = 0xFFFF_FFFF_8000_0000;

/// تحويل عنوان فيزيائي إلى افتراضي عبر DPM (`virt = KERNEL_DPM_BASE + phys`)
#[inline(always)]
pub const fn phys_to_virt(phys: u64) -> u64 {
    KERNEL_DPM_BASE + phys
}

/// التحقق أن النطاق داخل فضاء عناوين المستخدم الصالحة (تستثني فجوة المكدسات ومنطقة APIC/IOAPIC)
#[inline]
pub const fn is_valid_user_vma_range(start: u64, end: u64) -> bool {
    if start >= end || (start & 0xFFF) != 0 || (end & 0xFFF) != 0 {
        return false;
    }
    (start >= USER_HEAP_BASE && end <= USER_STACK_BASE)
        || (start >= USER_EXT_BASE && end <= USER_SPACE_END)
}
