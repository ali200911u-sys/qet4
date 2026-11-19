// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// sched/src/state.rs
//
// TaskState — آلة حالات العملية (Task FSM)
// ==========================================
// الحالات الخمس وقواعد الانتقال الصارمة.

use crate::error::SchedError;

/// حالات دورة حياة العملية
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    /// مؤهلة للتشغيل، في طابور انتظار المجدول
    Ready,
    /// تملك المعالج وتنفذ حالياً
    Running,
    /// تنتظر حدثاً (IPC / مؤقت / إشارة عتادية)
    Blocked,
    /// أنهت تنفيذها — مواردها لم تُنظَّف بعد
    Exited,
    /// مواردها حُرِّرت — الخانة جاهزة لعملية جديدة
    Dead,
}

impl TaskState {
    /// هل هذه الحالة تسمح بالجدولة؟
    pub fn is_schedulable(self) -> bool {
        matches!(self, TaskState::Ready)
    }

    /// التحقق من صحة الانتقال وتطبيقه
    ///
    /// # قواعد الانتقال الصارمة
    /// - Blocked  → Running  : **ممنوع** (يجب المرور بـ Ready)
    /// - Dead     → أي حالة  : **مستحيل** (لا إعادة إحياء)
    /// - Running  → Running  : **ممنوع** (تكرار)
    pub fn transition(self, next: TaskState) -> Result<TaskState, SchedError> {
        match (self, next) {
            // ✅ انتقالات صالحة
            (TaskState::Ready,   TaskState::Running) => Ok(next),
            (TaskState::Running, TaskState::Ready)   => Ok(next),
            (TaskState::Running, TaskState::Blocked) => Ok(next),
            (TaskState::Running, TaskState::Exited)  => Ok(next),
            (TaskState::Blocked, TaskState::Ready)   => Ok(next),
            (TaskState::Exited,  TaskState::Dead)    => Ok(next),

            // ❌ Blocked → Running: يجب المرور بـ Ready
            (TaskState::Blocked, TaskState::Running) =>
                Err(SchedError::InvalidTransition { from: self, to: next }),

            // ❌ Dead → أي شيء
            (TaskState::Dead, _) =>
                Err(SchedError::InvalidTransition { from: self, to: next }),

            // ❌ أي انتقال غير مذكور
            _ => Err(SchedError::InvalidTransition { from: self, to: next }),
        }
    }
}
