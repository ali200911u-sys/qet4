// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// kernel/hal/boot.rs
//
// ⚠️ هذا الملف أصبح مجرد re-export من qet4_abi
// التعريفات الفعلية الوحيدة: abi/src/boot.rs
// لا تُعدّل هذا الملف — عدّل abi/src/boot.rs

pub use qet4_abi::boot::{
    BootInfo,
    MemoryKind,
};

// alias توافقي مع الكود القديم الذي يستخدم FramebufferBootInfo
pub use qet4_abi::boot::FramebufferInfo as FramebufferBootInfo;
