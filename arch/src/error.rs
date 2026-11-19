// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// arch/src/error.rs
//
// أخطاء حزمة qet4_arch

/// أخطاء معمارية قابلة للتعيين (no panic, no alloc)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchError {
    /// فهرس GDT خارج النطاق [0, 6]
    GdtIndexOutOfRange,
    /// فهرس IDT خارج النطاق [0, 255]
    IdtIndexOutOfRange,
    /// مستوى صلاحيات غير صالح (ليس 0 أو 3)
    InvalidPrivLevel,
    /// حجم TSS غير صحيح (يُستخدم في وقت التحقق)
    InvalidTssSize,
    /// محاذاة مكدس IST خاطئة (يجب 16 بايت)
    BadStackAlignment,
}

