// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// cap/src/error.rs — أخطاء نظام القدرات الصريحة

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapError {
    /// جدول القدرات ممتلئ (64 خانة)
    CSpaceFull,
    /// لم تُوجد الصلاحية المطلوبة
    NotFound,
    /// الحقوق المطلوبة تفوق الحقوق الممنوحة
    InsufficientRights,
    /// الهدف لا يطابق الصلاحية الموجودة
    TargetMismatch,
    /// محاولة اشتقاق حقوق تفوق الصلاحية الأصل (Privilege Escalation)
    EscalationAttempt,
}
