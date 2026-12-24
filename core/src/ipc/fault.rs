// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #19: Fault Reflection — عزل أعطال Ring 3 وإرسالها للمشرف
///
/// بدلاً من panic في النواة عند خطأ Ring 3، يُرسل رسالة FaultMessage لعملية المشرف.
/// المرجع: seL4 Fault Endpoint + L4Re Exception Handler.

use crate::sync::SpinlockIrq;
use crate::sched::task::MAX_TASKS;

// ── هيكل FaultMessage ──────────────────────────────────────────────────────
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FaultMessage {
    pub vector:     u8,   // رقم المتجه (0=#DE, 6=#UD, 13=#GP, 14=#PF …)
    pub error_code: u64,
    pub fault_addr: u64,  // CR2 للـ #PF، 0 لغيره
    pub rip:        u64,
    pub rsp:        u64,
    pub rflags:     u64,
    pub task_slot:  usize,
    pub pid:        u64,
}

impl FaultMessage {
    pub const fn zero() -> Self {
        Self {
            vector: 0, error_code: 0, fault_addr: 0,
            rip: 0, rsp: 0, rflags: 0,
            task_slot: 0, pid: 0,
        }
    }
}

// ── طابور أعطال ─────────────────────────────────────────────────────────────
struct FaultQueue {
    msgs:  [Option<FaultMessage>; MAX_TASKS],
    count: usize,
}

impl FaultQueue {
    const fn new() -> Self {
        Self { msgs: [None; MAX_TASKS], count: 0 }
    }
}

static FAULT_QUEUE: SpinlockIrq<FaultQueue> = SpinlockIrq::new(FaultQueue::new());

/// PID عملية المشرف (0 = لا مشرف مُسجَّل — الخطأ يُهلك العملية صامتاً)
static SUPERVISOR_SLOT: core::sync::atomic::AtomicUsize =
    core::sync::atomic::AtomicUsize::new(usize::MAX);

// ── API ─────────────────────────────────────────────────────────────────────

/// يُسجّل عملية مشرف للأعطال (تُستدعى من init عند الإقلاع)
pub fn register_supervisor(slot: usize) {
    SUPERVISOR_SLOT.store(slot, core::sync::atomic::Ordering::Relaxed);
    serial_log!("[fault] supervisor registered at slot={}\n", slot);
}

/// يُرسل إشعار خطأ للمشرف ويُعلّق العملية المُخطئة
pub fn send_fault_notification(msg: FaultMessage) {
    serial_log!(
        "[fault] Ring3 fault vec={} pid={} rip={:#x} cr2={:#x}\n",
        msg.vector, msg.pid, msg.rip, msg.fault_addr
    );

    // ── 1. تخزين FaultMessage في الطابور ──────────────────────────────────
    let sup_slot = SUPERVISOR_SLOT.load(core::sync::atomic::Ordering::Relaxed);
    {
        let mut q = FAULT_QUEUE.lock();
        // ابحث عن خانة فارغة
        for slot_ref in q.msgs.iter_mut() {
            if slot_ref.is_none() {
                *slot_ref = Some(msg);
                q.count += 1;
                break;
            }
        }
    }

    // ── 2. تعليق العملية المُخطئة أو التراجع للقطتها الآنية ─────────────────
    crate::sched::with_sched(|st| {
        let has_snap = st
            .task(msg.task_slot)
            .and_then(|t| t.snapshot.as_ref())
            .map_or(false, |s| s.active);
        if has_snap {
            let _ = crate::ipc::snapshot::rollback_task_to_snapshot_locked(st, msg.task_slot);
        } else if let Some(t) = st.task_mut(msg.task_slot) {
            t.state = crate::sched::task::TaskState::Faulted;
        }
    });

    // ── 3. إيقاظ المشرف إن كان منتظِراً ──────────────────────────────────
    if sup_slot != usize::MAX {
        crate::sched::wake_task(sup_slot);
    }
}

/// Syscall: sys_fault_recv — يقرأ FaultMessage التالي من الطابور
/// Returns: عنوان هيكل FaultMessage أو u64::MAX إن الطابور فارغ
pub fn sys_fault_recv(out_buf_vaddr: u64) -> u64 {
    // [NQ4] فحص الصلاحية: المستدعي يجب أن يكون SUPERVISOR_SLOT فقط
    let caller_slot = crate::sched::current_slot();
    let sup_slot = SUPERVISOR_SLOT.load(core::sync::atomic::Ordering::Relaxed);
    if sup_slot == usize::MAX || caller_slot != sup_slot {
        return u64::MAX - 1; // EPERM
    }
    // [NQ4] فحص out_buf_vaddr عبر validate_user_buffer
    let fault_msg_size = core::mem::size_of::<FaultMessage>();
    if !crate::mm::vmm::validate_user_buffer(out_buf_vaddr, fault_msg_size, true) {
        return u64::MAX; // EFAULT
    }
    let msg = {
        let mut q = FAULT_QUEUE.lock();
        let mut found = None;
        for slot_ref in q.msgs.iter_mut() {
            if slot_ref.is_some() {
                found = slot_ref.take();
                q.count = q.count.saturating_sub(1);
                break;
            }
        }
        found
    };

    match msg {
        None => u64::MAX, // EAGAIN — طابور فارغ
        Some(m) => {
            // انسخ FaultMessage إلى مخزن المستخدم
            // [NQ4] Safety: validate_user_buffer تحقق أن العنوان في مساحة المستخدم وقابل للكتابة
            unsafe {
                crate::mm::user_ptr::write_user(out_buf_vaddr, m);
            }
            0 // نجاح
        }
    }
}
