// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// sched/src/table.rs
//
// TaskTable — جدول العمليات (MAX_TASKS=32)
// ==========================================
// - توليد PID تصاعدي غير قابل للتكرار
// - تنظيف العمليات الميتة (Reaping)
// - مؤشر CURRENT للعملية الحالية

use crate::context::{CpuContext, FxsaveArea};
use crate::error::SchedError;
use crate::state::TaskState;

/// أقصى عدد للعمليات المتزامنة
pub const MAX_TASKS: usize = 256;

/// بنية عملية في الحزمة النقية (بدون kernel deps)
#[derive(Clone, Copy)]
pub struct Task {
    pub pid:      u64,
    pub state:    TaskState,
    pub priority: u8,
    pub context:  CpuContext,
    pub fxsave:   FxsaveArea,
}

impl Task {
    pub fn new(pid: u64, priority: u8, rsp: u64, rip: u64) -> Self {
        Task {
            pid,
            state:    TaskState::Ready,
            priority: priority.min(15),
            context:  CpuContext::with_stack_and_entry(rsp, rip),
            fxsave:   FxsaveArea::zeroed(),
        }
    }
}

/// جدول العمليات النقي
pub struct TaskTable {
    slots:    [Option<Task>; MAX_TASKS],
    current:  usize,
    next_pid: u64,
    count:    usize,   // عدد العمليات الحية (≠ Dead)
}

impl TaskTable {
    /// جدول جديد فارغ
    pub const fn new() -> Self {
        const NONE: Option<Task> = None;
        TaskTable {
            slots:    [NONE; MAX_TASKS],
            current:  0,
            next_pid: 1,  // PID 0 = Idle
            count:    0,
        }
    }

    /// تهيئة مهمة الخمول (Idle Task) في slot 0
    pub fn init_idle(&mut self) {
        self.slots[0] = Some(Task {
            pid:      0,
            state:    TaskState::Ready,
            priority: 15,
            context:  CpuContext::zero(),
            fxsave:   FxsaveArea::zeroed(),
        });
    }

    /// إضافة عملية جديدة — يُرجع الـ slot المخصص
    pub fn spawn(&mut self, priority: u8, rsp: u64, rip: u64)
        -> Result<(usize, u64), SchedError>
    {
        if self.count >= MAX_TASKS - 1 {
            return Err(SchedError::TableFull);
        }
        // إيجاد أول slot فارغ (slot 0 محجوز للـ Idle)
        let slot = (1..MAX_TASKS)
            .find(|&i| self.slots[i].is_none()
                || self.slots[i].as_ref().map_or(false, |t| t.state == TaskState::Dead))
            .ok_or(SchedError::TableFull)?;

        let pid = self.next_pid;
        self.next_pid += 1;  // ← تصاعدي، لا تكرار أبداً

        self.slots[slot] = Some(Task::new(pid, priority, rsp, rip));
        self.count += 1;
        Ok((slot, pid))
    }

    /// تعيين حالة عملية مع التحقق من صحة الانتقال
    pub fn set_state(&mut self, slot: usize, next: TaskState)
        -> Result<(), SchedError>
    {
        let task = self.slots[slot].as_mut().ok_or(SchedError::TaskNotFound)?;
        task.state = task.state.transition(next)?;
        Ok(())
    }

    /// تنظيف العمليات المنتهية: Exited → Dead
    /// يُرجع عدد العمليات التي نُظِّفت
    pub fn reap_exited(&mut self) -> usize {
        let mut reaped = 0;
        for slot in 1..MAX_TASKS {
            if let Some(ref mut task) = self.slots[slot] {
                if task.state == TaskState::Exited {
                    task.state = TaskState::Dead;
                    self.count = self.count.saturating_sub(1);
                    reaped += 1;
                }
            }
        }
        reaped
    }

    /// الوصول لمرجع لا متحول للـ slots (للمجدول)
    pub fn slots(&self) -> &[Option<Task>; MAX_TASKS] { &self.slots }

    /// الوصول لمرجع متحول للـ slots (للتحديث)
    pub fn slots_mut(&mut self) -> &mut [Option<Task>; MAX_TASKS] { &mut self.slots }

    /// slot العملية الحالية
    pub fn current(&self) -> usize { self.current }

    /// تحديث slot العملية الحالية
    pub fn set_current(&mut self, slot: usize) { self.current = slot; }

    /// عدد العمليات الحية
    pub fn count(&self) -> usize { self.count }

    /// الـ PID التالي الذي سيُمنح (للاختبارات)
    pub fn peek_next_pid(&self) -> u64 { self.next_pid }

    /// الوصول لمرجع لعملية محددة
    pub fn get(&self, slot: usize) -> Option<&Task> {
        self.slots[slot].as_ref()
    }

    /// الوصول لمرجع متحول لعملية محددة
    pub fn get_mut(&mut self, slot: usize) -> Option<&mut Task> {
        self.slots[slot].as_mut()
    }

    /// عدد العمليات في حالة Running في كل الجدول
    pub fn running_count(&self) -> usize {
        self.slots.iter()
            .filter(|t| t.as_ref().map_or(false, |t| t.state == TaskState::Running))
            .count()
    }
}
