// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// bootloader/src/boot_info.rs
//
// ⚠️ هذا الملف أصبح مجرد re-export من qet4_abi
// التعريفات الفعلية موجودة في: abi/src/boot.rs
// لا تُعدّل هذا الملف — عدّل abi/src/boot.rs

pub use qet4_abi::boot::{
    BootInfo,
    BootloaderKind,
    MemoryKind,
    FramebufferInfo as FramebufferBootInfo,
    KernelSegment,
};
