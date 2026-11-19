// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
// kernel/hal/boot.rs
//
// ⚠️ هذا الملف أصبح مجرد re-export من qet4_abi
// التعريفات الفعلية الوحيدة: abi/src/boot.rs
// لا تُعدّل هذا الملف — عدّل abi/src/boot.rs

pub use qet4_abi::boot::{
    BootInfo,
    BootloaderKind,
    MemoryKind,
    MemoryRegion,
    FramebufferInfo,
    BootValidateError,
    BOOT_MAGIC,
    ABI_VERSION,
};

// alias توافقي مع الكود القديم الذي يستخدم FramebufferBootInfo
pub use qet4_abi::boot::FramebufferInfo as FramebufferBootInfo;

// Re-export layout constants
pub use qet4_abi::layout::{
    MAX_MEMORY_REGIONS,
    PAGE_SIZE,
    KERNEL_AREA_START,
    KERNEL_AREA_END,
};
