// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// sched/src/error.rs
//
// SchedError — مصفوفة الأخطاء الصريحة

use crate::state::TaskState;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedError {
    /// انتقال حالة غير مسموح به
    InvalidTransition { from: TaskState, to: TaskState },
    /// جدول العمليات ممتلئ (MAX_TASKS = 32)
    TableFull,
    /// الـ PID غير موجود في الجدول
    TaskNotFound,
    /// المهمة في حالة لا تسمح بالعملية المطلوبة
    InvalidState,
    /// محاذاة خاطئة (FXSAVE تتطلب 16 بايت)
    Misaligned,
}
