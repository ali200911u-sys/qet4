// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
//! واجهة MMU لـ x86_64: جداول الصفحات والـ TLB
//!
//! هذا الملف هو المكان الوحيد في النواة الذي يحتوي
//! تعليمات CR3/CR2/INVLPG. بقية الكود يستدعي الدوال العامة.

/// قناع لاستخراج العنوان الفيزيائي من entry (bits 12..51)
const ADDR_MASK: u64 = 0x000F_FFFF_FFFF_F000;

// ── قراءة/كتابة جذر جدول الصفحات ────────────────────────

/// قراءة جذر جدول صفحات المستخدم الحالي
/// x86: CR3. ARM: TTBR0_EL1.
#[inline(always)]
pub unsafe fn user_root() -> u64 {
    let val: u64;
    core::arch::asm!("mov {}, cr3", out(reg) val);
    val & ADDR_MASK
}

/// تبديل جدول صفحات المستخدم
/// x86: CR3. ARM: TTBR0_EL1.
#[inline(always)]
pub unsafe fn set_user_root(phys: u64) {
    core::arch::asm!("mov cr3, {}", in(reg) phys, options(nostack));
}

// ── TLB ──────────────────────────────────────────────────

/// إبطال صفحة واحدة من TLB
#[inline(always)]
pub unsafe fn flush(virt: u64) {
    core::arch::asm!("invlpg [{}]", in(reg) virt, options(nostack, preserves_flags));
}

// ── عنوان خطأ الصفحة ─────────────────────────────────────

/// عنوان Page Fault (CR2 على x86, FAR_EL1 على ARM)
#[inline(always)]
pub unsafe fn fault_addr() -> u64 {
    let val: u64;
    core::arch::asm!("mov {}, cr2", out(reg) val);
    val
}

// ── ثوابت PTE — x86_64 فقط! ──────────────────────────────
// ⚠️ لا تنشرها خارج arch/ و vmm.rs
// المستقبل: MapFlags { write, user, exec, device } + encode_pte()

pub const PTE_PRESENT:  u64 = 1 << 0;
pub const PTE_WRITABLE: u64 = 1 << 1;
pub const PTE_USER:     u64 = 1 << 2;
/// PWT — Page Write-Through (bit 3)
/// في PAT index = 0×PAT + 1×PWT + 0×PCD → PAT[2]
/// بعد تفعيل PAT MSR: PAT[2] = WC (Write-Combining)
pub const PTE_PWT:      u64 = 1 << 3;
pub const PTE_PCD:      u64 = 1 << 4;
pub const PTE_HUGE:     u64 = 1 << 7;
pub const PTE_NO_EXEC:  u64 = 1 << 63;

/// Phase 37: Write-Combining لـ Framebuffer (PAT index 2 = PAT[2]=WC)
/// تعيين: PWT=1, PCD=0, PAT(bit7)=0 → index 2
/// بعد إعداد IA32_PAT بحيث PA[2] = WC (0x01)
pub const PTE_WC: u64 = PTE_PWT; // WC = PAT index 2 (PWT=1, PCD=0, PAT4KB=0)

pub const PAGE_SIZE:     usize = 4096;
pub const TABLE_ENTRIES: usize = 512;

/// استخراج العنوان الفيزيائي من PTE
#[inline]
pub fn pte_addr(entry: u64) -> u64 { entry & ADDR_MASK }

/// فحص هل PTE موجود (Present)
#[inline]
pub fn pte_present(entry: u64) -> bool { entry & PTE_PRESENT != 0 }
