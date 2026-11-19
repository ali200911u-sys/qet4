// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! ArchContext — AArch64 stub
//! سيحتوي FPSIMD state (32×128-bit V registers + FPCR + FPSR)

#[repr(C, align(16))]
pub struct ArchContext {
    _placeholder: [u8; 528], // 32*16 + 4 + 4 = 520, محاذاة 16 → 528
}

impl ArchContext {
    pub const fn zeroed() -> Self {
        ArchContext { _placeholder: [0u8; 528] }
    }
    pub fn save_ptr(&mut self) -> *mut u8 {
        self._placeholder.as_mut_ptr()
    }
    pub fn restore_ptr(&self) -> *const u8 {
        self._placeholder.as_ptr()
    }
}
