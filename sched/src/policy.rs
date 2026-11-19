// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// sched/src/policy.rs
//
// SchedulerPolicy — خوارزمية الجدولة المزدوجة
// =============================================
// 16 مستوى أولوية + Round-Robin داخل كل مستوى
// أولوية 0 = أعلى (kernel/display), 8 = افتراضي, 15 = خلفية

use crate::state::TaskState;
use crate::table::{Task, MAX_TASKS};

/// عدد مستويات الأولوية
pub const PRIORITY_LEVELS: usize = 16;

/// الأولوية الافتراضية للعمليات العادية
pub const DEFAULT_PRIORITY: u8 = 8;

/// أعلى أولوية (kernel/خدمات حساسة)
pub const PRIORITY_REALTIME: u8 = 0;

/// أدنى أولوية (مهام الخلفية)
pub const PRIORITY_IDLE: u8 = 15;

/// نتيجة قرار الجدولة
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedDecision {
    /// تشغيل العملية في الـ slot المحدد
    RunTask(usize),
    /// لا مهام جاهزة — شغّل مهمة الخمول (PID=0, slot=0)
    RunIdle,
}

/// حالة السياسة — مؤشرات التناوب لكل مستوى أولوية
///
/// `round_robin[i]` = آخر slot اختُير من مستوى الأولوية i
/// يضمن التوزيع العادل بين العمليات من نفس المستوى
pub struct SchedulerPolicy {
    round_robin: [usize; PRIORITY_LEVELS],
}

impl SchedulerPolicy {
    pub const fn new() -> Self {
        SchedulerPolicy {
            round_robin: [0usize; PRIORITY_LEVELS],
        }
    }

    /// اختيار العملية التالية للتشغيل
    ///
    /// الخوارزمية:
    /// 1. ابحث من الأولوية 0 (أعلى) نزولاً
    /// 2. أول مستوى يحتوي عملية Ready → طبّق Round-Robin
    /// 3. إن لم يوجد شيء → RunIdle
    pub fn pick_next(
        &mut self,
        tasks: &[Option<Task>; MAX_TASKS],
        _current_slot: usize,
    ) -> SchedDecision {
        for prio in 0..PRIORITY_LEVELS {
            let prio_u8 = prio as u8;

            // اجمع slotss الجاهزة بهذا المستوى في مصفوفة ثابتة
            let mut ready = [0usize; MAX_TASKS];
            let mut ready_len = 0usize;
            for s in 1..MAX_TASKS {
                if tasks[s].as_ref().map_or(false, |t| {
                    t.state == TaskState::Ready && t.priority == prio_u8
                }) {
                    ready[ready_len] = s;
                    ready_len += 1;
                }
            }

            if ready_len == 0 { continue; }

            // Round-Robin: ابحث عن أول slot > last في هذا المستوى
            let last = self.round_robin[prio];
            let mut chosen = ready[0]; // افتراضي: الأول
            for i in 0..ready_len {
                if ready[i] > last {
                    chosen = ready[i];
                    break;
                }
            }
            self.round_robin[prio] = chosen;
            return SchedDecision::RunTask(chosen);
        }
        SchedDecision::RunIdle
    }

    /// فحص bitmap الأولوية — يُرجع أعلى مستوى يحتوي عملية Ready
    /// (استخدام مباشر لـ `pick_next` هو المفضل)
    pub fn highest_ready_priority(
        tasks: &[Option<Task>; MAX_TASKS],
    ) -> Option<u8> {
        for prio in 0..PRIORITY_LEVELS as u8 {
            let has_ready = tasks.iter().any(|t| {
                t.as_ref().map_or(false, |task| {
                    task.state == TaskState::Ready && task.priority == prio
                })
            });
            if has_ready { return Some(prio); }
        }
        None
    }
}


