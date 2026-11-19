// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// vmm/src/error.rs
//
// VmmError — مصفوفة الأخطاء الصريحة

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmmError {
    /// العنوان الافتراضي غير كانوني (#GP في المعالج)
    NonCanonical,
    /// العنوان غير محاذٍ لـ 4KB
    NotAligned,
    /// الصفحة مربوطة مسبقاً (double-map)
    AlreadyMapped,
    /// نفاد الإطارات الفيزيائية لإنشاء جداول وسيطة
    OutOfFrames,
    /// الصفحة غير مربوطة (unmap على صفحة فارغة)
    NotMapped,
    /// مؤشر المستخدم يتجاوز حدود فضاء المستخدم أو يسبب overflow
    InvalidUserPtr,
}
