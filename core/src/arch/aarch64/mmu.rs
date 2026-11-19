// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! MMU primitives — AArch64 stub
//!
//! ## ⚠️ P30-fix: غير مُنفَّذ
//! يتطلب تهيئة TTBR0_EL1/TTBR1_EL1 وTLBI وMAIR_EL1.

pub unsafe fn user_root() -> u64 {
    crate::serial_log!("[arm64] FATAL: user_root() not implemented — TTBR0_EL1 read required");
    loop { core::hint::spin_loop(); }
}
pub unsafe fn set_user_root(_root: u64) {
    crate::serial_log!("[arm64] FATAL: set_user_root() not implemented — TTBR0_EL1 write required");
    loop { core::hint::spin_loop(); }
}
pub unsafe fn flush(_virt: u64) {
    crate::serial_log!("[arm64] FATAL: flush() not implemented — TLBI VAAE1IS required");
    loop { core::hint::spin_loop(); }
}
pub unsafe fn fault_addr() -> u64 {
    crate::serial_log!("[arm64] FATAL: fault_addr() not implemented — FAR_EL1 read required");
    loop { core::hint::spin_loop(); }
}

// ── ثوابت PTE (ARM64 Stage 1 descriptors) ──────────────
pub const PTE_PRESENT:  u64 = 1 << 0;  // Valid bit
pub const PTE_WRITABLE: u64 = 0;       // ARM: writable by default, AP bits restrict
pub const PTE_USER:     u64 = 1 << 6;  // AP[1] = EL0 access
pub const PTE_PCD:      u64 = 0;       // No direct equivalent — use MAIR index
pub const PTE_HUGE:     u64 = 0;       // Block descriptor (level-dependent)
pub const PTE_NO_EXEC:  u64 = 1 << 54; // UXN

pub const PAGE_SIZE: usize = 4096;
