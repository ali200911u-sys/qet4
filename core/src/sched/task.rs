// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
// CpuContext تعريفها في arch/x86_64/context.rs — قريباً من context_switch.asm
// تُستورد هنا لاستخدامها في Task struct
pub use crate::arch::CpuContext;
use core::sync::atomic::AtomicU64;
use crate::cap::{CSpace, empty_cspace};
use crate::mm::vma::{VmaRegion, MAX_VMAS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Ready,
    Running,
    Blocked,
    Exited,
    Dead,
}

/// الحد الأقصى للعمليات — المصدر الوحيد لهذا الثابت
/// يُستورد من sched/mod.rs و ipc/mod.rs
pub const MAX_TASKS: usize = 32;

/// 🔴 CVE-N5: منفذ IPC — صلاحية تواصل مع عملية محددة
///
/// بدل إرسال رسالة لأي PID، العملية تملك "منافذ" محددة.
/// كل منفذ يشير لـ slot عملية أخرى.
/// المنافذ تُمنح فقط من النواة — لا يمكن تزويرها.
/// ⚠️ هذا هو السقف الفعلي لعدد الخدمات — kernel_grant_port_pair
///    يفشل بصمت عند نفاد المنافذ، تاركاً عمليات يتيمة بلا رابط لـ init
pub const MAX_PORTS: usize = 16;

#[derive(Clone, Copy)]
pub struct IpcPort {
    pub target_slot: usize,    // slot العملية المستهدفة
    pub active: bool,          // هل المنفذ مفعّل
}

impl IpcPort {
    pub const fn empty() -> Self {
        IpcPort { target_slot: 0, active: false }
    }
}

pub struct Task {
    pub pid: u64,
    pub state: TaskState,
    pub aspace_root: u64,
    pub kernel_stack_top: u64,
    pub context: CpuContext,
    pub ports: [IpcPort; MAX_PORTS],
    pub last_sender_pid: u64,
    pub arch_ctx: crate::arch::ArchContext,
    /// ⑦ Notifications
    pub notifications: AtomicU64,
    /// قناع بتات الإشعارات التي تنتظرها العملية (sys_wait_signal)
    pub wait_mask: u64,
    /// P72-fix: slot الابن الذي تنتظر خروجه (sys_waitpid) — مستقل عن wait_mask
    /// usize::MAX = لا تنتظر أحداً حالياً
    /// يمنع تفسير إشارة signal_bit==slot رقمياً كإيقاظ من waitpid
    pub waitpid_slot: usize,
    /// ⑩ Capabilities
    pub caps: CSpace,
    /// ⑪ Priority: 0=أعلى, 15=أدنى (kernel=0, افتراضي=8)
    pub priority: u8,
    /// ⑮ VMAs — مناطق الذاكرة الديناميكية لهذه العملية (sys_mmap)
    pub vma: [Option<VmaRegion>; MAX_VMAS],
    // ── Phase 38-C: Process Supervision ──────────────────────────────
    /// PID العملية الأم (0 = يتيمة / init)
    pub parent_pid:  u64,
    /// رمز الخروج — يُملأ لحظة استدعاء SYS_EXIT
    pub exit_code:   u64,
    /// سبب الخروج: 0=طبيعي, 1=قُتلت بـ PageFault, 2=قُتلت خارجياً
    pub exit_signal: u8,
    /// P106-fix: slot الذي تنتظر إرسال إليه (backpressure IPC block).
    /// usize::MAX = ليست محجوبة بسبب IPC send.
    /// يمنع wake_sender_for من إيقاظ مهام محجوبة لأسباب أخرى (waitpid, signal).
    pub ipc_blocked_dest: usize,
    /// P142-fix: slot الذي يُتوقع منه الرد (sys_recv → يُسجّل المُرسِل).
    /// usize::MAX = لا ينتظر ردًّا حالياً.
    /// sys_reply يتحقق أن caller_slot == expected_reply_from قبل إيصال الرد.
    pub expected_reply_from: usize,
    /// P153-fix: الأولوية الأصلية قبل Interactive Boost.
    /// 0 = لا boost نشط حالياً (القيمة الافتراضية).
    /// boost_task_priority تضبطه، tick_inner يستعيد الأولوية الأصلية بعد الكوانتوم.
    pub boost_saved_priority: u8,
}
