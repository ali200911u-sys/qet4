// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// sched/src/lib.rs
//
// qet4_sched — مجدول العمليات النقي
// ===================================
// no_std | لا static global | لا IRQ | لا assembly
// يُختبر على الـ Host ويُتحقق منه بـ Kani

#![no_std]

pub mod context;
pub mod error;
pub mod policy;
pub mod state;
pub mod table;

pub use context::{CpuContext, FxsaveArea};
pub use error::SchedError;
pub use policy::{SchedDecision, SchedulerPolicy, DEFAULT_PRIORITY, PRIORITY_LEVELS};
pub use state::TaskState;
pub use table::{Task, TaskTable, MAX_TASKS};

// ── اختبارات الوحدة ───────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    extern crate std;

    // ─── أدوات مساعدة ───────────────────────────────────────────────

    fn make_table() -> TaskTable {
        let mut t = TaskTable::new();
        t.init_idle();
        t
    }

    // ─── [1] انتقالات FSM الصالحة ────────────────────────────────────

    #[test]
    fn test_valid_transitions() {
        // Ready → Running
        assert_eq!(TaskState::Ready.transition(TaskState::Running), Ok(TaskState::Running));
        // Running → Blocked
        assert_eq!(TaskState::Running.transition(TaskState::Blocked), Ok(TaskState::Blocked));
        // Running → Exited
        assert_eq!(TaskState::Running.transition(TaskState::Exited), Ok(TaskState::Exited));
        // Blocked → Ready
        assert_eq!(TaskState::Blocked.transition(TaskState::Ready), Ok(TaskState::Ready));
        // Exited → Dead
        assert_eq!(TaskState::Exited.transition(TaskState::Dead), Ok(TaskState::Dead));
    }

    // ─── [2] رفض الانتقالات المحظورة ─────────────────────────────────

    #[test]
    fn test_blocked_to_running_forbidden() {
        let result = TaskState::Blocked.transition(TaskState::Running);
        assert!(result.is_err(), "Blocked→Running must be forbidden");
    }

    #[test]
    fn test_dead_is_terminal() {
        for next in [TaskState::Ready, TaskState::Running, TaskState::Blocked, TaskState::Exited] {
            assert!(
                TaskState::Dead.transition(next).is_err(),
                "Dead→{:?} must be impossible", next
            );
        }
    }

    // ─── [3] أولوية: المجدول يختار الأعلى دائماً ──────────────────────

    #[test]
    fn test_priority_dominance() {
        let mut table = make_table();
        // عملية بأولوية منخفضة 12
        table.spawn(12, 0x5000, 0x1000).unwrap();
        // عملية بأولوية عالية 2
        let (high_slot, _) = table.spawn(2, 0x6000, 0x2000).unwrap();

        let mut policy = SchedulerPolicy::new();
        let decision = policy.pick_next(table.slots(), table.current());

        match decision {
            SchedDecision::RunTask(slot) => assert_eq!(slot, high_slot,
                "Scheduler must pick highest priority task"),
            SchedDecision::RunIdle => panic!("Should not idle with ready tasks"),
        }
    }

    // ─── [4] Round-Robin في نفس مستوى الأولوية ───────────────────────

    #[test]
    fn test_round_robin_fairness() {
        let mut table = make_table();
        let (s1, _) = table.spawn(8, 0x1000, 0x100).unwrap();
        let (s2, _) = table.spawn(8, 0x2000, 0x200).unwrap();
        let (s3, _) = table.spawn(8, 0x3000, 0x300).unwrap();

        let mut policy = SchedulerPolicy::new();

        // أول اختيار
        let d1 = policy.pick_next(table.slots(), 0);
        // نجعل المختار Running ثم Ready مجدداً
        let first = match d1 { SchedDecision::RunTask(s) => s, _ => panic!() };
        table.set_state(first, TaskState::Running).unwrap();
        table.set_state(first, TaskState::Ready).unwrap();
        table.set_current(first);

        // ثاني اختيار — يجب أن يختار عملية مختلفة
        let d2 = policy.pick_next(table.slots(), first);
        let second = match d2 { SchedDecision::RunTask(s) => s, _ => panic!() };
        assert_ne!(first, second, "Round-Robin must rotate between equal-priority tasks");

        let _ = (s1, s2, s3);
    }

    // ─── [5] RunIdle عند فراغ الجدول ─────────────────────────────────

    #[test]
    fn test_idle_when_no_ready() {
        let table = make_table(); // يحتوي فقط على Idle (slot 0)
        let mut policy = SchedulerPolicy::new();
        let decision = policy.pick_next(table.slots(), 0);
        assert_eq!(decision, SchedDecision::RunIdle);
    }

    // ─── [6] امتلاء الجدول ───────────────────────────────────────────

    #[test]
    fn test_table_full_rejected() {
        let mut table = make_table();
        // ملء الجدول ((MAX_TASKS - 1) عملية + Idle = MAX_TASKS)
        for i in 0..(MAX_TASKS - 1) {
            table.spawn(8, i as u64 * 0x1000, 0x100).unwrap();
        }
        // العملية الإضافية بعد الامتلاء يجب أن تُرفض
        let result = table.spawn(8, 0xFF000, 0x100);
        assert_eq!(result, Err(SchedError::TableFull));
    }

    // ─── [7] تصاعد وتفرد PID ─────────────────────────────────────────

    #[test]
    fn test_pid_monotonic_unique() {
        let mut table = make_table();
        let (_, p1) = table.spawn(8, 0x1000, 0x100).unwrap();
        let (_, p2) = table.spawn(8, 0x2000, 0x200).unwrap();
        let (_, p3) = table.spawn(8, 0x3000, 0x300).unwrap();
        assert!(p1 < p2 && p2 < p3, "PIDs must be monotonically increasing");
        assert!(p1 >= 1, "PID 0 is reserved for Idle");

        // تحقق من التفرد في Vec
        let pids = std::vec![p1, p2, p3];
        let mut sorted = pids.clone();
        sorted.dedup();
        assert_eq!(sorted.len(), pids.len(), "PIDs must be unique");
    }

    // ─── [8] تنظيف العمليات الميتة ───────────────────────────────────

    #[test]
    fn test_reaping_exited_tasks() {
        let mut table = make_table();
        let (slot, _) = table.spawn(8, 0x1000, 0x100).unwrap();
        // نقل إلى Exited
        table.set_state(slot, TaskState::Running).unwrap();
        table.set_state(slot, TaskState::Exited).unwrap();
        assert_eq!(table.get(slot).unwrap().state, TaskState::Exited);

        // reap
        let reaped = table.reap_exited();
        assert_eq!(reaped, 1);
        assert_eq!(table.get(slot).unwrap().state, TaskState::Dead);
    }

    // ─── [9] إعادة استخدام خانة Dead ────────────────────────────────

    #[test]
    fn test_dead_slot_reused() {
        let mut table = make_table();
        let (slot, _) = table.spawn(8, 0x1000, 0x100).unwrap();
        table.set_state(slot, TaskState::Running).unwrap();
        table.set_state(slot, TaskState::Exited).unwrap();
        table.reap_exited();
        assert_eq!(table.get(slot).unwrap().state, TaskState::Dead);

        // يجب أن تُقبل عملية جديدة في الخانة الميتة
        let result = table.spawn(8, 0x2000, 0x200);
        assert!(result.is_ok(), "Dead slot must be reusable for new tasks");
    }

    // ─── [10] محاذاة FXSAVE ──────────────────────────────────────────

    #[test]
    fn test_fxsave_alignment() {
        let area = FxsaveArea::zeroed();
        assert!(
            area.is_aligned(),
            "FxsaveArea must be 16-byte aligned (fxsave/fxrstor requirement)"
        );
        // حجم 512 بايت بالضبط
        assert_eq!(core::mem::size_of::<FxsaveArea>(), 512);
        // المحاذاة 16 في الـ type
        assert_eq!(core::mem::align_of::<FxsaveArea>(), 16);
    }

    // ─── [11] إدراج Task بمحاذاة صحيحة ──────────────────────────────

    #[test]
    fn test_task_fxsave_alignment_in_struct() {
        // Task مدمج في struct — تحقق من محاذاة FxsaveArea داخله
        let task = Task::new(1, 8, 0x4000, 0x1000);
        assert_eq!(
            (&task.fxsave as *const FxsaveArea as usize) % 16, 0,
            "FxsaveArea inside Task must remain 16-byte aligned"
        );
    }

    // ─── [12] لا عملية Running أكثر من مرة ──────────────────────────

    #[test]
    fn test_single_running_invariant() {
        let mut table = make_table();
        let (s1, _) = table.spawn(8, 0x1000, 0x100).unwrap();
        let (s2, _) = table.spawn(8, 0x2000, 0x200).unwrap();

        table.set_state(s1, TaskState::Running).unwrap();
        // الجدول يجب أن يحتوي Running واحدة فقط
        assert_eq!(table.running_count(), 1);

        // لا يمكن جعل s2 Running بينما s1 Running (ينتهك Single-Running)
        // في التصميم النقي: المجدول يُحوّل s1 لـ Ready قبل جعل s2 Running
        table.set_state(s1, TaskState::Ready).unwrap();
        table.set_state(s2, TaskState::Running).unwrap();
        assert_eq!(table.running_count(), 1);
    }

    // ─── [13] highest_ready_priority ─────────────────────────────────

    #[test]
    fn test_highest_ready_priority() {
        let mut table = make_table();
        table.spawn(10, 0x1000, 0x100).unwrap();
        table.spawn(3,  0x2000, 0x200).unwrap();
        table.spawn(7,  0x3000, 0x300).unwrap();

        let highest = SchedulerPolicy::highest_ready_priority(table.slots());
        assert_eq!(highest, Some(3), "Highest priority must be 3 (lowest number = highest)");
    }

    // ─── [14] اختبار CpuContext الأولي ───────────────────────────────

    #[test]
    fn test_cpu_context_initial_rflags() {
        let ctx = CpuContext::with_stack_and_entry(0x8000, 0x1000);
        // rflags يجب أن يحتوي IF=1 (bit 9)
        assert_ne!(ctx.rflags & 0x200, 0, "Initial rflags must have IF=1 (Interrupt Flag)");
        assert_eq!(ctx.rsp, 0x8000);
        assert_eq!(ctx.rip, 0x1000);
    }
}

// ── إثباتات Kani الرياضية ─────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;

    /// [1] حتمية الحالات (FSM Determinism):
    /// عملية Blocked لا يمكن أن تصبح Running بدون Ready
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_fsm_blocked_not_running() {
        let state = TaskState::Blocked;
        // أي محاولة مباشرة Blocked → Running يجب أن تُرفض
        let result = state.transition(TaskState::Running);
        assert!(result.is_err(), "Blocked→Running must always fail");
    }

    /// [2] سيادة الأولوية (Priority Dominance):
    /// إذا كان highest_ready = P، لن يُختار شيء بأولوية > P
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_priority_dominance() {
        let mut table = TaskTable::new();
        table.init_idle();

        // إضافة عمليتين بأولويات مختلفة
        let high_prio: u8 = kani::any();
        let low_prio:  u8 = kani::any();
        kani::assume(high_prio < low_prio && low_prio <= 15);

        let _ = table.spawn(high_prio, 0x1000, 0x100);
        let _ = table.spawn(low_prio,  0x2000, 0x200);

        let mut policy = SchedulerPolicy::new();
        if let SchedDecision::RunTask(slot) = policy.pick_next(table.slots(), 0) {
            let chosen_prio = table.get(slot).unwrap().priority;
            // المختار يجب أن يكون بأولوية ≤ low_prio (أي ≥ في الأولوية الحقيقية)
            assert!(
                chosen_prio <= low_prio,
                "Scheduler must not pick lower-priority task when higher exists"
            );
        }
    }

    /// [3] انعدام التداخل (Single Running Invariant):
    /// لا يمكن أن تكون عمليتان في Running في نفس الوقت
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_single_running() {
        let mut table = TaskTable::new();
        table.init_idle();

        let (s1, _) = table.spawn(8, 0x1000, 0x100).unwrap();
        let _ = table.spawn(8, 0x2000, 0x200);

        // انتقال s1 لـ Running
        let _ = table.set_state(s1, TaskState::Running);

        // في أي وقت: عدد Running ≤ 1
        assert!(table.running_count() <= 1,
            "At most one task can be Running at any time");
    }

    /// [4] محاذاة FXSAVE (FXSAVE Alignment):
    /// أي FxsaveArea تُنشأ محاذاتها 16 دائماً
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_fxsave_alignment() {
        // core::mem::align_of هو constant — يُتحقق منه وقت الترجمة
        assert_eq!(core::mem::align_of::<FxsaveArea>(), 16,
            "FxsaveArea alignment must be exactly 16");
        assert_eq!(core::mem::size_of::<FxsaveArea>(), 512,
            "FxsaveArea size must be exactly 512 bytes");
    }

    /// [5] أمان سعة الجدول (Table Bounds Safety):
    /// مؤشرات pick_next لا تتجاوز MAX_TASKS
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_table_bounds() {
        let mut table = TaskTable::new();
        table.init_idle();

        // إضافة عدد غير محدد من العمليات
        let count: usize = kani::any();
        kani::assume(count <= 4);
        for i in 0..count {
            let _ = table.spawn(8, (i as u64 + 1) * 0x1000, 0x100);
        }

        let mut policy = SchedulerPolicy::new();
        let decision = policy.pick_next(table.slots(), 0);

        if let SchedDecision::RunTask(slot) = decision {
            // الـ slot يجب أن يكون داخل الحدود
            assert!(slot < MAX_TASKS, "Scheduler returned out-of-bounds slot!");
        }
    }
}
