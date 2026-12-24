// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// CpuContext تعريفها في arch/x86_64/context.rs — قريباً من context_switch.asm
// تُستورد هنا لاستخدامها في Task struct
pub use crate::arch::CpuContext;
use crate::cap::CSpace;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Ready,
    Running,
    Blocked,
    /// Req #17: محجوب ينتظر Futex على عنوان مستخدم معين
    BlockedFutex(u64),
    Exited,
    Dead,
    /// Req #19: العملية تسببت في خطأ وتنتظر معالج المشرف
    Faulted,
}
/// Req #30: لقطة آنية لحالة العملية (Snapshot Engine)
#[derive(Clone, Copy)]
pub struct TaskSnapshot {
    /// سياق المعالج المحفوظ
    pub saved_context:  CpuContext,
    /// جذر فضاء العنونة (CR3) عند لحظة اللقطة
    pub saved_cr3:      u64,
    /// طابع زمني TSC عند لحظة اللقطة
    pub timestamp_tsc:  u64,
    /// هل هذه اللقطة نشطة وجاهزة للاستعادة
    pub active:         bool,
}

/// الحد الأقصى للعمليات — المصدر الوحيد لهذا الثابت
/// يُستورد من sched/mod.rs و ipc/mod.rs
pub const MAX_TASKS: usize = 256;

/// 🔴 CVE-N5: منفذ IPC — صلاحية تواصل مع عملية محددة
pub const MAX_PORTS: usize = 128;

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


// ── Req #44: Per-Process Memory Quota ────────────────────────────────────────

/// حجم الكوتا الافتراضية للخدمات العادية (64MB = 16384 صفحة × 4KB)
pub const DEFAULT_MEM_QUOTA_PAGES: usize = 16_384; // 64MB

/// حجم الكوتا للنواة وخوادم النظام (512MB)
pub const SYSTEM_MEM_QUOTA_PAGES: usize = 131_072; // 512MB

/// [NQ3] الحصة الزمنية الافتراضية — عدد دورات tick قبل إعادة الجدولة
pub const DEFAULT_TIME_SLICE: u8 = 4;

pub struct Task {
    pub pid: u64,
    pub state: TaskState,
    pub aspace_root: u64,
    pub kernel_stack_top: u64,
    pub context: CpuContext,
    pub ports: [IpcPort; MAX_PORTS],
    pub last_sender_pid: u64,
    /// [NQ4] الوسم الثابت للقدرة المُستخدمة في آخر رسالة IPC مستقبَلة
    pub last_badge: u64,
    pub arch_ctx: crate::arch::ArchContext,
    /// قناع بتات الإشعارات التي تنتظرها العملية (sys_wait_signal)
    pub wait_mask: u64,
    /// P72-fix: slot الابن الذي تنتظر خروجه (sys_waitpid) — مستقل عن wait_mask
    pub waitpid_slot: usize,
    /// ⑩ Capabilities
    pub caps: CSpace,
    /// ⑪ Priority: 0=أعلى, 15=أدنى (kernel=0, افتراضي=8)
    pub priority: u8,
    // ── Thread Groups & TLS (Section 2) ───────────────────────────────
    /// معرّف مجموعة الخيوط (PID للخيط القائد؛ متساوٍ بين خيوط العملية الواحدة)
    pub tgid: u64,
    /// فهرس `AspaceGroup` المشتركة للـ VMAs وعدّاد مراجع `aspace_root`
    pub tg_idx: usize,
    /// مؤشر TLS الأساسي الخاص بهذا الخيط (`IA32_FS_BASE` / `TPIDR_EL0` / `tp`)
    pub tls_base: u64,
    // ── Phase 38-C: Process Supervision ──────────────────────────────
    /// PID العملية الأم (0 = يتيمة / init)
    pub parent_pid:  u64,
    /// رمز الخروج — يُملأ لحظة استدعاء SYS_EXIT
    pub exit_code:   u64,
    /// سبب الخروج: 0=طبيعي, 1=قُتلت بـ PageFault, 2=قُتلت خارجياً
    pub exit_signal: u8,
    /// P106-fix: slot الذي تنتظر إرسال إليه (backpressure IPC block).
    pub ipc_blocked_dest: usize,
    /// P153-fix: الأولوية الأصلية قبل Interactive Boost.
    pub boost_saved_priority: u8,
    /// Priority Inheritance saved base priority (restored explicitly on IPC_OP_REPLY / Futex release).
    pub pi_saved_priority: u8,
    /// Req #16: عنوان صفحة الحراسة في أسفل مكدس المستخدم
    pub stack_guard_bottom: u64,
    /// Req #30: لقطة آنية للتراجع (Snapshot Rollback Engine)
    pub snapshot: Option<TaskSnapshot>,
    /// [NQ3] الحصة الزمنية المتبقية — تمنع Thrashing عند تساوي الأولويات
    pub time_slice: u8,
    /// موعد الاستيقاظ بالنانوثانية (`SYS_SLEEP` أو `SYS_FUTEX_WAIT` بمهلة؛ 0 = لا مهلة)
    pub sleep_deadline_ns: u64,
    /// هل استيقظت المهمة بسبب انتهاء المهلة الزمنية؟
    pub sleep_timed_out: bool,
}

impl Task {
    /// Allocate and initialize a `Box<Task>` directly on the kernel heap without staging ~7 KB on the stack.
    #[inline(never)]
    pub fn try_alloc_boxed(
        pid: u64,
        state: TaskState,
        priority: u8,
    ) -> Option<alloc::boxed::Box<Self>> {
        let layout = alloc::alloc::Layout::new::<Self>();
        // SAFETY: Allocate zeroed heap memory directly for `Task`; every non-zero scalar and
        // compound field (`context`, `arch_ctx`, `ports`, `caps`, `snapshot`) is explicitly
        // written below before constructing `Box<Self>`.
        let raw = unsafe { alloc::alloc::alloc_zeroed(layout) as *mut Self };
        if raw.is_null() {
            return None;
        }
        // SAFETY: `raw` is non-null, properly aligned, and exclusively owned before `Box::from_raw`.
        unsafe {
            core::ptr::addr_of_mut!((*raw).pid).write(pid);
            core::ptr::addr_of_mut!((*raw).state).write(state);
            core::ptr::addr_of_mut!((*raw).context).write(CpuContext::zero());
            core::ptr::addr_of_mut!((*raw).arch_ctx).write(crate::arch::ArchContext::zeroed());
            for i in 0..MAX_PORTS {
                core::ptr::addr_of_mut!((*raw).ports[i]).write(IpcPort::empty());
            }
            core::ptr::addr_of_mut!((*raw).waitpid_slot).write(usize::MAX);
            CSpace::init_at(core::ptr::addr_of_mut!((*raw).caps));
            core::ptr::addr_of_mut!((*raw).priority).write(priority);
            core::ptr::addr_of_mut!((*raw).tg_idx).write(crate::mm::aspace::INVALID_TG_IDX);
            core::ptr::addr_of_mut!((*raw).ipc_blocked_dest).write(usize::MAX);
            core::ptr::addr_of_mut!((*raw).snapshot).write(None);
            core::ptr::addr_of_mut!((*raw).time_slice).write(DEFAULT_TIME_SLICE);
            Some(alloc::boxed::Box::from_raw(raw))
        }
    }
}
