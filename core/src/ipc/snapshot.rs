// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.


/// # Req #30: Snapshot Engine & Time-Travel Rollback
///
/// يتيح أخذ لقطة آنية (Checkpoint) لحالة عملية كاملة:
/// - سياق المعالج (CpuContext)
/// - جذر فضاء العنونة (CR3)
/// - طابع زمني TSC
///
/// والتراجع إليها عند الفشل (Fault Rollback) بدلاً من الإنهاء الكامل.
/// المرجع: seL4 Checkpoint Restart & CRIU Linux Process Snapshots.

use crate::sched::{self, current_slot as sched_current_slot, SchedState};
use crate::sched::task::{TaskSnapshot, TaskState};
use crate::hal::{ActiveHalCpu, HalCpu};

// ── أخذ لقطة ────────────────────────────────────────────────────────────────

/// أخذ لقطة آنية للعملية الحالية
pub fn take_task_micro_snapshot(slot: usize) -> Result<(), &'static str> {
    sched::with_task_mut(slot, |task| {
        let tsc = ActiveHalCpu::read_tsc();
        let snap = TaskSnapshot {
            saved_context:  task.context,
            saved_cr3:      task.aspace_root,
            timestamp_tsc:  tsc,
            active:         true,
        };
        let pid = task.pid;
        task.snapshot = Some(snap);
        serial_log!("[snapshot] task slot={} PID={} — snapshot taken @ tsc={}\n",
            slot, pid, tsc);
    }).ok_or("snapshot: invalid slot")
}

/// التراجع لآخر لقطة محفوظة للعملية مع حيازة `SCHED_STATE` مسبقاً
pub fn rollback_task_to_snapshot_locked(st: &mut SchedState, slot: usize) -> Result<(), &'static str> {
    let task = st.task_mut(slot).ok_or("rollback: invalid slot")?;

    let snap = task.snapshot.as_ref().ok_or("rollback: no snapshot")?;
    if !snap.active {
        return Err("rollback: snapshot not active");
    }

    let saved_ctx = snap.saved_context;
    let saved_cr3 = snap.saved_cr3;

    // استعادة السياق وفضاء العنونة
    task.context      = saved_ctx;
    task.aspace_root  = saved_cr3;
    task.state        = TaskState::Ready;
    let prio = task.priority;
    let pid  = task.pid;

    if let Some(snap) = task.snapshot.as_mut() {
        snap.active = false;
    }

    // [NQ5] إدراج المهمة المسترجعة في RunQueue تحت القفل الممسوك بالفعل
    st.enqueue(slot, prio);
    sched::update_slot_aspace(slot, saved_cr3);

    // SAFETY: `saved_cr3` is the validated checkpoint address space root for this task; flushes TLB on CPU.
    unsafe {
        crate::arch::set_user_root(saved_cr3);
    }

    serial_log!("[snapshot] task slot={} PID={} — rolled back to tsc snapshot\n",
        slot, pid);
    Ok(())
}

/// التراجع لآخر لقطة محفوظة للعملية
pub fn rollback_task_to_snapshot(slot: usize) -> Result<(), &'static str> {
    sched::with_sched(|st| rollback_task_to_snapshot_locked(st, slot))
}

// ── Syscalls ─────────────────────────────────────────────────────────────────

/// sys_snapshot_take() → 0=ok, u64::MAX=err
pub fn sys_snapshot_take() -> u64 {
    let slot = sched_current_slot();
    match take_task_micro_snapshot(slot) {
        Ok(())   => 0,
        Err(msg) => {
            serial_log!("[snapshot] sys_snapshot_take failed: {}\n", msg);
            u64::MAX
        }
    }
}

/// sys_snapshot_rollback() → 0=ok, u64::MAX=err
pub fn sys_snapshot_rollback() -> u64 {
    let slot = sched_current_slot();
    match rollback_task_to_snapshot(slot) {
        Ok(())   => 0,
        Err(msg) => {
            serial_log!("[snapshot] sys_snapshot_rollback failed: {}\n", msg);
            u64::MAX
        }
    }
}

/// فحص ما إذا كانت العملية تملك لقطة نشطة
pub fn has_active_snapshot(slot: usize) -> bool {
    sched::with_task(slot, |task| {
        task.snapshot.as_ref().map_or(false, |s| s.active)
    }).unwrap_or(false)
}
