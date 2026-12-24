// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # جدولة العمليات (Scheduler) — Round-Robin
///
/// ## المكونات:
/// - قائمة عمليات ثابتة (MAX_TASKS)
/// - `tick()` يُستدعى من Timer IRQ → context switch
/// - `spawn_user_task()` ينشئ عملية Ring 3 جديدة
///
/// ## الأمان:
/// - كل عملية تحصل على مكدس نواة خاص (8KB)
/// - مكدس النواة يُصفّر عند الإنشاء (لمنع تسريب بيانات النواة)
/// - TSS.rsp0 وpercpu.kernel_rsp يُحدّثان عند كل context switch

pub mod task;

/// إنشاء عمليات من ELF (4.4 rollback)
pub mod spawn;
pub use spawn::spawn_from_elf;

/// Req #3: Per-CPU O(1) Run Queue
pub mod queue;
use queue::LocalRunQueue;

use task::{Task, TaskState, CpuContext, MAX_TASKS};
use crate::mm;
use crate::mm::vmm;

use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use crate::sync::SpinlockIrq;

// MAX_TASKS مستورد من task.rs — المصدر الوحيد

use crate::mm::layout::KERNEL_STACK_PAGES;

// SpinlockIrq مُستورد أعلاه — يستبدل IrqProtected القديم (P11-fix)

// ── تبديل السياق الفعلي مُعرَّف عبر crate::arch::{context_switch, switch_to_light} ──

pub struct SchedState {
    pub occupied: [bool; MAX_TASKS],
    pub tasks: [Option<alloc::boxed::Box<Task>>; MAX_TASKS],
    pub rq: LocalRunQueue,
}

impl SchedState {
    const fn new() -> Self {
        Self {
            occupied: [false; MAX_TASKS],
            tasks: [const { None }; MAX_TASKS],
            rq: LocalRunQueue::new(),
        }
    }

    pub fn install_idle_slot(&mut self, mut task: alloc::boxed::Box<Task>, root: u64) {
        self.occupied[0] = true;
        task.aspace_root = root;
        self.tasks[0] = Some(task);
    }

    pub fn alloc_slot_with(
        &mut self,
        task: alloc::boxed::Box<Task>,
    ) -> Result<usize, alloc::boxed::Box<Task>> {
        let Some(slot) = self.occupied.iter().position(|&used| !used) else {
            return Err(task);
        };
        self.occupied[slot] = true;
        self.tasks[slot] = Some(task);
        Ok(slot)
    }

    #[inline]
    pub fn take_slot(&mut self, slot: usize) -> Option<alloc::boxed::Box<Task>> {
        if slot < MAX_TASKS {
            self.occupied[slot] = false;
            let mut old = self.tasks[slot].take();
            if let Some(ref mut t) = old {
                t.pid = 0;
                t.state = TaskState::Dead;
            }
            old
        } else {
            None
        }
    }

    #[inline]
    pub fn task(&self, slot: usize) -> Option<&Task> {
        if slot < MAX_TASKS && self.occupied[slot] {
            self.tasks[slot].as_deref()
        } else {
            None
        }
    }

    #[inline]
    pub fn task_mut(&mut self, slot: usize) -> Option<&mut Task> {
        if slot < MAX_TASKS && self.occupied[slot] {
            self.tasks[slot].as_deref_mut()
        } else {
            None
        }
    }

    pub fn find_slot(&self, pid: u64) -> Option<usize> {
        (0..MAX_TASKS).find(|&s| {
            self.occupied[s] && self.tasks[s].as_deref().map_or(false, |t| t.pid == pid)
        })
    }

    #[inline]
    pub fn is_alive(&self, slot: usize) -> bool {
        self.task(slot).map_or(false, |t| {
            t.state != TaskState::Exited && t.state != TaskState::Dead
        })
    }

    #[inline]
    pub fn enqueue(&mut self, slot: usize, prio: u8) {
        self.rq.enqueue(slot, prio);
    }

    /// Wake `slot` under the already-held scheduler lock; returns `true` if `broadcast_reschedule` should run after unlock.
    pub fn wake_slot(&mut self, slot: usize) -> bool {
        if slot >= MAX_TASKS || !self.occupied[slot] { return false; }
        let SchedState { occupied: _, tasks, rq } = self;
        let Some(t) = tasks[slot].as_deref_mut() else { return false; };
        if t.state == TaskState::Blocked || matches!(t.state, TaskState::BlockedFutex(_)) {
            let prio = t.priority;
            t.sleep_deadline_ns = 0;
            t.state = TaskState::Ready;
            if ON_CPU[slot].load(Ordering::Acquire) == 0xFF && !rq.in_queue[slot] {
                rq.enqueue(slot, prio);
            }
            return true;
        }
        false
    }

    pub fn check_cap(&self, slot: usize, cap_type: crate::cap::CapType, required_rights: u8) -> bool {
        self.task(slot)
            .map_or(false, |t| crate::cap::lookup_cap(&t.caps, cap_type, required_rights))
    }

    pub fn check_cap_target(
        &self,
        slot: usize,
        cap_type: crate::cap::CapType,
        target: u64,
        required_rights: u8,
    ) -> bool {
        self.task(slot).map_or(false, |t| {
            crate::cap::lookup_cap_target(&t.caps, cap_type, target, required_rights)
        })
    }

    pub fn resolve_port(&self, sender_slot: usize, port_index: usize) -> Option<usize> {
        if port_index >= task::MAX_PORTS { return None; }
        let t = self.task(sender_slot)?;
        let port = &t.ports[port_index];
        if port.active { Some(port.target_slot) } else { None }
    }
}

/// قفل موحد يحمي جدول المهام وطابور التشغيل (zero unlocked raw table access)
static SCHED_STATE: SpinlockIrq<SchedState> = SpinlockIrq::new(SchedState::new());

/// حقول ذرية متزامنة للقراءة/الكتابة الخالية من الأقفال في مسارات #PF و IRQ السريعة
static SLOT_PIDS: [AtomicU64; MAX_TASKS] = [const { AtomicU64::new(0) }; MAX_TASKS];
static SLOT_ASPACE: [AtomicU64; MAX_TASKS] = [const { AtomicU64::new(0) }; MAX_TASKS];
static SLOT_TG_IDX: [AtomicUsize; MAX_TASKS] =
    [const { AtomicUsize::new(crate::mm::aspace::INVALID_TG_IDX) }; MAX_TASKS];
static TASK_NOTIFICATIONS: [AtomicU64; MAX_TASKS] = [const { AtomicU64::new(0) }; MAX_TASKS];

/// slot العملية الحالية
static CURRENT: AtomicUsize = AtomicUsize::new(0);
/// منح PID فريد
static NEXT_PID: AtomicU64 = AtomicU64::new(1);
/// هل اكتملت تهيئة الجدولة؟
static INITIALIZED: AtomicBool = AtomicBool::new(false);
/// عداد ticks
static TICK_COUNT: AtomicU64 = AtomicU64::new(0);
/// ⑪ Priority Bitmap
static PRIORITY_BITMAP: core::sync::atomic::AtomicU16 = core::sync::atomic::AtomicU16::new(0);

/// عداد التبديلات الناتجة عن yield (نسخة الاختبار فقط)
#[cfg(feature = "abi-test-input")]
static SWITCH_COUNT: AtomicU64 = AtomicU64::new(0);

/// قفل تسلسل تنظيف المهام الميتة لمنع التنافس عند استدعاء reap_pending_dead من أي معالج
static REAP_LOCK: SpinlockIrq<()> = SpinlockIrq::new(());

/// تنفيذ عملية آمنة تحت قفل الجدولة الموحد (`SCHED_STATE`).
/// ⚠️ يجب ألا تُستدعى دوال `sched::*` المقيدة بالقفل من داخل الإغلاق — استخدم أساليب `&mut SchedState`.
#[inline]
pub fn with_sched<R>(f: impl FnOnce(&mut SchedState) -> R) -> R {
    let mut st = SCHED_STATE.lock();
    f(&mut st)
}

#[inline]
pub fn with_task<R>(slot: usize, f: impl FnOnce(&Task) -> R) -> Option<R> {
    SCHED_STATE.lock().task(slot).map(f)
}

#[inline]
pub fn with_task_mut<R>(slot: usize, f: impl FnOnce(&mut Task) -> R) -> Option<R> {
    SCHED_STATE.lock().task_mut(slot).map(f)
}

#[inline]
pub(crate) fn set_slot_meta(slot: usize, pid: u64, aspace: u64) {
    if slot < MAX_TASKS {
        SLOT_PIDS[slot].store(pid, Ordering::Release);
        SLOT_ASPACE[slot].store(aspace, Ordering::Release);
        TASK_NOTIFICATIONS[slot].store(0, Ordering::Release);
    }
}

#[inline]
pub(crate) fn set_slot_tg(slot: usize, tg_idx: usize) {
    if slot < MAX_TASKS {
        SLOT_TG_IDX[slot].store(tg_idx, Ordering::Release);
    }
}

#[inline]
pub fn slot_tg_idx(slot: usize) -> usize {
    if slot >= MAX_TASKS {
        crate::mm::aspace::INVALID_TG_IDX
    } else {
        SLOT_TG_IDX[slot].load(Ordering::Acquire)
    }
}

#[inline]
pub fn current_slot_tls() -> u64 {
    with_task(current_slot(), |t| t.tls_base).unwrap_or(0)
}

#[inline]
pub fn set_current_tls(tls_base: u64) {
    let slot = current_slot();
    with_task_mut(slot, |t| {
        t.tls_base = tls_base;
    });
    // SAFETY: Caller verified `tls_base` is a valid canonical user address or 0.
    unsafe { crate::arch::write_tls_base(tls_base); }
}

/// تحديث مرآة `aspace_root` الذرية (عند rollback مثلاً)
#[inline]
pub fn update_slot_aspace(slot: usize, aspace: u64) {
    if slot < MAX_TASKS {
        SLOT_ASPACE[slot].store(aspace, Ordering::Release);
    }
}

/// [NQ2] إدراج مهمة في RunQueue تحت SCHED_STATE
pub fn enqueue_task_locked(slot: usize, prio: u8) {
    let mut st = SCHED_STATE.lock();
    st.rq.enqueue(slot, prio);
}

static AP_DUMMY_RSP: [AtomicU64; 8] = [const { AtomicU64::new(0) }; 8];

/// P225-fix: Per-task active CPU ownership (0xFF = idle/safe to pick or reap, 0..7 = currently running on CPU c).
static ON_CPU: [core::sync::atomic::AtomicU8; MAX_TASKS] =
    [const { core::sync::atomic::AtomicU8::new(0xFF) }; MAX_TASKS];
/// P225-fix: Deferred context_switch handoff — prevents releasing old task stack before RSP switch completes.
static PENDING_PREV: [AtomicUsize; 8] = [const { AtomicUsize::new(usize::MAX) }; 8];
static PENDING_REQUEUE: [AtomicBool; 8] = [const { AtomicBool::new(false) }; 8];

#[inline]
fn is_slot_in_use_on_any_cpu(slot: usize) -> bool {
    if ON_CPU[slot].load(Ordering::Acquire) != 0xFF {
        return true;
    }
    if CURRENT.load(Ordering::Acquire) == slot {
        return true;
    }
    for c in 0..8usize {
        if crate::arch::get_ap_current_slot(c) == slot {
            return true;
        }
        if PENDING_PREV[c].load(Ordering::Acquire) == slot {
            return true;
        }
    }
    false
}

/// Complete an in-flight context switch on the destination stack (`IF=0` guaranteed).
#[no_mangle]
pub unsafe extern "C" fn finish_task_switch() {
    let cpu = crate::arch::current_logical_cpu_id().min(7);
    let prev = PENDING_PREV[cpu].swap(usize::MAX, Ordering::AcqRel);
    if prev != usize::MAX && prev < MAX_TASKS {
        let make_ready = PENDING_REQUEUE[cpu].swap(false, Ordering::AcqRel);
        let mut st = SCHED_STATE.lock();
        let SchedState { occupied, tasks, rq } = &mut *st;
        if occupied[prev] {
            if let Some(t) = tasks[prev].as_deref_mut() {
                if make_ready && t.state == TaskState::Running {
                    t.state = TaskState::Ready;
                }
                if t.state == TaskState::Ready && !rq.in_queue[prev] {
                    rq.enqueue(prev, t.priority);
                }
            }
        }
        ON_CPU[prev].store(0xFF, Ordering::Release);
    }
}

/// 🔴 CVE-N2: تتبع العناوين الفيزيائية لمكدسات النواة
/// كل kernel stack يُربط في كل CR3 جديد
static KSTACK_PHYS: SpinlockIrq<[[u64; KERNEL_STACK_PAGES]; MAX_TASKS]> =
    SpinlockIrq::new([[0u64; KERNEL_STACK_PAGES]; MAX_TASKS]);

#[inline]
pub(crate) fn set_kstack_phys(slot: usize, pages: &[u64; KERNEL_STACK_PAGES]) {
    if slot < MAX_TASKS {
        KSTACK_PHYS.lock()[slot] = *pages;
    }
}

#[inline]
pub fn get_kstack_top_phys(slot: usize) -> u64 {
    if slot >= MAX_TASKS { return 0; }
    KSTACK_PHYS.lock()[slot][KERNEL_STACK_PAGES - 1] + 4096
}

#[inline]
pub(crate) fn take_kstack_phys(slot: usize) -> [u64; KERNEL_STACK_PAGES] {
    if slot >= MAX_TASKS { return [0u64; KERNEL_STACK_PAGES]; }
    let mut guard = KSTACK_PHYS.lock();
    let copy = guard[slot];
    guard[slot] = [0u64; KERNEL_STACK_PAGES];
    copy
}

/// تهيئة الجدولة — تسجيل kernel_main كـ idle task (PID 0)
pub fn init() {
    let root = mm::vmm::current_root();
    let idle_task = Task::try_alloc_boxed(0, TaskState::Running, 15)
        .expect("sched::init: failed to allocate idle task");
    {
        SCHED_STATE.lock().install_idle_slot(idle_task, root);
    }
    set_slot_meta(0, 0, root);
    ON_CPU[0].store(0, Ordering::Release);
    CURRENT.store(0, Ordering::Relaxed);
    INITIALIZED.store(true, Ordering::Relaxed);
}

/// عدد العمليات النشطة
pub fn task_count() -> usize {
    SCHED_STATE.lock().occupied.iter().filter(|&&used| used).count()
}

/// تغيير حالة العملية الحالية لـ Exited (Phase 38-C: يُعلم الأب)
pub fn exit_current_task() {
    // P110-fix: استخدام current_slot() (per-CPU gs:[32]) بدل CURRENT العالمي (BSP-only)
    let cur = current_slot();
    let mut parent_pid = 0u64;
    let mut dying_pid = 0u64;
    let mut exit_code = 0u64;
    let mut woke_parent = false;

    {
        let mut st = SCHED_STATE.lock();
        let SchedState { occupied, tasks, rq } = &mut *st;
        if cur < MAX_TASKS && occupied[cur] {
            if let Some(t) = tasks[cur].as_deref_mut() {
                t.state = TaskState::Exited;
                t.exit_signal = 0; // خروج طبيعي
                parent_pid = t.parent_pid;
                dying_pid = t.pid;
                exit_code = t.exit_code;
            }
        }

        // P145-fix: إعادة تبني الأبناء اليتامى (Orphan Reparenting)
        if dying_pid != 0 {
            for s in 0..MAX_TASKS {
                if s == cur || !occupied[s] { continue; }
                if let Some(child) = tasks[s].as_deref_mut() {
                    if child.parent_pid == dying_pid {
                        child.parent_pid = 0;
                        if child.state == TaskState::Exited {
                            child.state = TaskState::Dead;
                        }
                    }
                }
            }
        }

        // إيقاظ الأب إن كان محظوراً بانتظار هذا الابن
        if parent_pid != 0 {
            for s in 0..MAX_TASKS {
                if !occupied[s] { continue; }
                if let Some(parent) = tasks[s].as_deref_mut() {
                    if parent.pid == parent_pid && parent.state == TaskState::Blocked {
                        if parent.waitpid_slot == cur {
                            parent.state = TaskState::Ready;
                            parent.waitpid_slot = usize::MAX;
                            if ON_CPU[s].load(Ordering::Acquire) == 0xFF && !rq.in_queue[s] {
                                rq.enqueue(s, parent.priority);
                            }
                            woke_parent = true;
                        }
                        break;
                    }
                }
            }
        }
    }

    if dying_pid != 0 {
        crate::ipc::waitset::notify_process_exit(dying_pid, exit_code);
    }

    if woke_parent {
        // SAFETY: Called after releasing SCHED_STATE to alert sibling CPUs.
        unsafe { crate::platform::broadcast_reschedule(); }
    }
}

/// إنهاء جميع خيوط مجموعة `tg_idx` الحالية ذرياً (`SYS_EXIT_GROUP`)
pub fn exit_thread_group(exit_code: u64) {
    let cur = current_slot();
    let cur_tg_idx = slot_tg_idx(cur);
    let mut woke_any = false;
    let mut parent_pid = 0u64;
    let mut leader_slot = cur;
    let mut leader_pid = 0u64;
    let mut exited_pids = [0u64; 16];
    let mut exited_count = 0usize;

    {
        let mut st = SCHED_STATE.lock();
        let SchedState { occupied, tasks, rq } = &mut *st;
        if cur < MAX_TASKS && occupied[cur] {
            if let Some(cur_t) = tasks[cur].as_deref() {
                leader_pid = cur_t.tgid;
                parent_pid = cur_t.parent_pid;
            }
        }
        for s in 1..MAX_TASKS {
            if !occupied[s] { continue; }
            let Some(t) = tasks[s].as_deref_mut() else { continue; };
            let same_group = if cur_tg_idx != crate::mm::aspace::INVALID_TG_IDX {
                t.tg_idx == cur_tg_idx
            } else {
                s == cur
            };
            if same_group {
                if rq.in_queue[s] {
                    rq.remove(s);
                }
                t.exit_code = exit_code;
                t.exit_signal = 0;
                t.sleep_deadline_ns = 0;
                if t.state != TaskState::Dead {
                    t.state = TaskState::Exited;
                }
                if t.pid != 0 && exited_count < exited_pids.len() {
                    exited_pids[exited_count] = t.pid;
                    exited_count += 1;
                }
                if leader_pid != 0 && t.pid == leader_pid {
                    leader_slot = s;
                    parent_pid = t.parent_pid;
                } else if s != cur && t.tgid != t.pid {
                    // الخيوط العمّالية غير القائدة تُحصد تلقائياً بعد نزولها من المعالج
                    t.parent_pid = 0;
                }
                woke_any = true;
            } else if leader_pid != 0 && t.parent_pid == leader_pid {
                t.parent_pid = 0;
                if t.state == TaskState::Exited {
                    t.state = TaskState::Dead;
                }
            }
        }

        if parent_pid != 0 {
            for s in 0..MAX_TASKS {
                if !occupied[s] { continue; }
                let Some(parent) = tasks[s].as_deref_mut() else { continue; };
                if parent.pid == parent_pid && parent.state == TaskState::Blocked {
                    if parent.waitpid_slot == cur || parent.waitpid_slot == leader_slot {
                        parent.state = TaskState::Ready;
                        parent.waitpid_slot = usize::MAX;
                        if ON_CPU[s].load(Ordering::Acquire) == 0xFF && !rq.in_queue[s] {
                            rq.enqueue(s, parent.priority);
                        }
                        woke_any = true;
                    }
                    break;
                }
            }
        }
    }

    for &pid in &exited_pids[..exited_count] {
        crate::ipc::waitset::notify_process_exit(pid, exit_code);
    }

    if woke_any {
        // SAFETY: Called after releasing SCHED_STATE so sibling cores immediately drop exited threads.
        unsafe { crate::platform::broadcast_reschedule(); }
    }
}

/// تبديل فوري للعملية التالية — يستخدم tick_inner على BSP و ap_schedule على APs
pub fn yield_now() {
    if crate::arch::current_logical_cpu_id() == 0 {
        tick_inner(true);
    } else {
        ap_schedule_inner(true);
    }
}

/// حظر العملية الحالية (Blocked — تنتظر رسالة IPC)
pub fn block_current_task() {
    let cur = current_slot();
    let mut st = SCHED_STATE.lock();
    if let Some(t) = st.task_mut(cur) {
        if t.state == TaskState::Running {
            t.state = TaskState::Blocked;
        }
    }
}

/// تسجيل نوم المهمة حتى `deadline_ns` تحت قفل الجدولة (يعيد `false` إذا انتهى الوقت بالفعل)
pub fn sleep_until_ns(slot: usize, deadline_ns: u64) -> bool {
    if slot >= MAX_TASKS || deadline_ns == 0 { return false; }
    let mut st = SCHED_STATE.lock();
    if crate::platform::monotonic_ns() >= deadline_ns {
        return false;
    }
    if let Some(t) = st.task_mut(slot) {
        t.sleep_deadline_ns = deadline_ns;
        t.sleep_timed_out = false;
        t.state = TaskState::Blocked;
        let cur = NEXT_SLEEP_WAKEUP_NS.load(Ordering::Acquire);
        if deadline_ns < cur {
            NEXT_SLEEP_WAKEUP_NS.store(deadline_ns, Ordering::Release);
        }
        return true;
    }
    false
}

/// التحقق مما إذا كانت المهمة استيقظت بسبب انتهاء المهلة ومسح الراية ذرياً
pub fn consume_sleep_timed_out(slot: usize) -> bool {
    let mut st = SCHED_STATE.lock();
    if let Some(t) = st.task_mut(slot) {
        let to = t.sleep_timed_out;
        t.sleep_timed_out = false;
        t.sleep_deadline_ns = 0;
        return to;
    }
    false
}

/// تعيين حالة العملية كـ `BlockedFutex(uaddr)` مع مهلة زمنية اختيارية (`0` = بلا مهلة)
pub fn set_task_blocked_futex_timed(slot: usize, uaddr: u64, deadline_ns: u64) {
    let mut st = SCHED_STATE.lock();
    if let Some(t) = st.task_mut(slot) {
        t.sleep_deadline_ns = deadline_ns;
        t.sleep_timed_out = false;
        t.state = TaskState::BlockedFutex(uaddr);
        if deadline_ns != 0 {
            let cur = NEXT_SLEEP_WAKEUP_NS.load(Ordering::Acquire);
            if deadline_ns < cur {
                NEXT_SLEEP_WAKEUP_NS.store(deadline_ns, Ordering::Release);
            }
        }
    }
}

/// إيقاظ عملية منتظرة على `futex_wake` مع مسح راية المهلة
pub fn wake_futex_slot(slot: usize) {
    if slot >= MAX_TASKS { return; }
    let woke = {
        let mut st = SCHED_STATE.lock();
        if let Some(t) = st.task_mut(slot) {
            t.sleep_deadline_ns = 0;
            t.sleep_timed_out = false;
        }
        st.wake_slot(slot)
    };
    if woke {
        // SAFETY: Called after releasing SCHED_STATE to signal idle cores.
        unsafe { crate::platform::broadcast_reschedule(); }
    }
}

/// التحقق من وجود VMA كسولة (`PROT_LAZY`) تغطي `page_virt` في `root_phys` لصالح Demand Paging
pub fn resolve_lazy_vma(root_phys: u64, page_virt: u64, need_write: bool) -> Option<u8> {
    crate::mm::aspace::resolve_lazy_vma(root_phys, page_virt, need_write)
}

/// إيقاظ عملية محظورة (بعد وصول رسالة IPC)
pub fn wake_task(slot: usize) {
    if slot >= MAX_TASKS { return; }
    let woke = SCHED_STATE.lock().wake_slot(slot);
    if woke {
        // SAFETY: Called after releasing SCHED_STATE to wake idle CPUs.
        unsafe { crate::platform::broadcast_reschedule(); }
    }
}

/// إشعال بت إشعار ذري وإيقاظ المستقبل مباشرة — خالٍ من الأقفال عند الضبط
#[inline]
pub fn notify_and_wake(slot: usize, bits: u64) {
    if slot >= MAX_TASKS { return; }
    TASK_NOTIFICATIONS[slot].fetch_or(bits, Ordering::Release);
    wake_task(slot);
    crate::ipc::waitset::notify_signal_bits(slot, bits);
}

/// توصيل مقاطعة IRQ غير سريعة: ضبط البت الذري + إيقاظ المنتظر على wait_mask + رفع الأولوية إن كان تفاعلياً
pub fn notify_legacy_irq(slot: usize, signal_bit: u64, is_interactive: bool) {
    if slot >= MAX_TASKS { return; }
    TASK_NOTIFICATIONS[slot].fetch_or(signal_bit, Ordering::Release);
    let mut resched = false;
    {
        let mut st = SCHED_STATE.lock();
        let SchedState { occupied, tasks, rq } = &mut *st;
        if occupied[slot] {
            if let Some(task) = tasks[slot].as_deref_mut() {
                if is_interactive && task.boost_saved_priority == 0 {
                    task.boost_saved_priority = task.priority;
                }
                if is_interactive {
                    task.priority = 2;
                }
                if task.state == TaskState::Blocked && (task.wait_mask & signal_bit) != 0 {
                    task.state = TaskState::Ready;
                    let p = task.priority;
                    if ON_CPU[slot].load(Ordering::Acquire) == 0xFF && !rq.in_queue[slot] {
                        rq.enqueue(slot, p);
                    }
                    resched = true;
                } else if is_interactive && task.state == TaskState::Ready && rq.in_queue[slot] {
                    rq.remove(slot);
                    rq.enqueue(slot, 2);
                }
            }
        }
    }
    if resched {
        // SAFETY: Called after releasing SCHED_STATE to reschedule woken task.
        unsafe { crate::platform::broadcast_reschedule(); }
    }
}

/// إرسال إشارة إلى `target_slot` مع فحص صلاحية Endpoint وإيقاظ المنتظر (sys_signal)
pub fn send_signal_to_slot(caller_slot: usize, target_slot: usize, bits: u64) -> u64 {
    if target_slot >= MAX_TASKS { return u64::MAX; }
    let has_cap = {
        let st = SCHED_STATE.lock();
        let target_pid = st.task(target_slot).map(|t| t.pid).unwrap_or(0);
        match st.task(caller_slot) {
            Some(t) => {
                if t.pid == 1 {
                    true
                } else if target_pid != 0 {
                    crate::cap::lookup_cap_target(
                        &t.caps,
                        crate::cap::CapType::Endpoint,
                        target_pid,
                        crate::cap::CAP_WRITE,
                    )
                } else {
                    false
                }
            }
            None => false,
        }
    };
    if !has_cap {
        return u64::MAX;
    }

    TASK_NOTIFICATIONS[target_slot].fetch_or(bits, Ordering::Release);

    let mut woke = false;
    let found = {
        let mut st = SCHED_STATE.lock();
        let SchedState { occupied, tasks, rq } = &mut *st;
        if occupied[target_slot] {
            if let Some(task) = tasks[target_slot].as_deref_mut() {
                if task.state == TaskState::Blocked && (task.wait_mask & bits) != 0 {
                    task.state = TaskState::Ready;
                    let prio = task.priority;
                    if ON_CPU[target_slot].load(Ordering::Acquire) == 0xFF && !rq.in_queue[target_slot] {
                        rq.enqueue(target_slot, prio);
                    }
                    woke = true;
                }
                true
            } else {
                false
            }
        } else {
            false
        }
    };
    if !found { return u64::MAX; }
    crate::ipc::waitset::notify_signal_bits(target_slot, bits);
    if woke {
        // SAFETY: Called after releasing SCHED_STATE to wake target CPU.
        unsafe { crate::platform::broadcast_reschedule(); }
    }
    0
}

/// فحص سريع ذري بدون قفل ومسح البتات المطابقة من `TASK_NOTIFICATIONS`
#[inline]
pub fn try_consume_notifications(slot: usize, mask: u64) -> u64 {
    if slot >= MAX_TASKS { return 0; }
    let current = TASK_NOTIFICATIONS[slot].load(Ordering::Acquire);
    let matched = current & mask;
    if matched != 0 {
        TASK_NOTIFICATIONS[slot].fetch_and(!matched, Ordering::AcqRel);
    }
    matched
}

/// تفعيل الانتظار لإشارة على `slot` تحت `SCHED_STATE` وإغلاق سباق Lost-Wakeup ذرياً
pub fn arm_wait_signal(slot: usize, mask: u64) -> Option<u64> {
    if slot >= MAX_TASKS { return Some(0); }
    let mut st = SCHED_STATE.lock();
    let task = match st.task_mut(slot) {
        Some(t) => t,
        None => return Some(0),
    };
    task.wait_mask = mask;
    task.state = TaskState::Blocked;

    let after = TASK_NOTIFICATIONS[slot].load(Ordering::Acquire);
    let matched_after = after & mask;
    if matched_after != 0 {
        task.state = TaskState::Running;
        task.wait_mask = 0;
        TASK_NOTIFICATIONS[slot].fetch_and(!matched_after, Ordering::AcqRel);
        Some(matched_after)
    } else {
        None
    }
}

pub fn switch_to_task(target_slot: usize) {
    if !INITIALIZED.load(Ordering::Relaxed) { return; }
    if target_slot >= MAX_TASKS { return; }

    // SAFETY: Balanced with `irq_restore` on every return path before touching scheduler state.
    let saved_irq = unsafe { crate::arch::irq_save() };
    let cpu_id = crate::arch::current_logical_cpu_id();
    let cpu_idx = cpu_id.min(7);
    let cur = current_slot();

    if target_slot == cur {
        let should_yield = {
            let st = SCHED_STATE.lock();
            st.task(cur).map_or(false, |t| t.state != TaskState::Running)
        };
        // SAFETY: Matches `irq_save` above.
        unsafe { crate::arch::irq_restore(saved_irq); }
        if should_yield { yield_now(); }
        return;
    }

    let mut guard = SCHED_STATE.lock();

    let can_switch = guard.task(target_slot).map_or(false, |t| {
        ON_CPU[target_slot].load(Ordering::Acquire) == 0xFF
            && (t.state == TaskState::Ready
                || t.state == TaskState::Blocked
                || matches!(t.state, TaskState::BlockedFutex(_)))
    });

    if !can_switch {
        let SchedState { occupied, tasks, rq } = &mut *guard;
        let mut woke = false;
        if occupied[target_slot] {
            if let Some(t) = tasks[target_slot].as_deref_mut() {
                if t.state == TaskState::Blocked || matches!(t.state, TaskState::BlockedFutex(_)) {
                    t.state = TaskState::Ready;
                    if ON_CPU[target_slot].load(Ordering::Acquire) == 0xFF && !rq.in_queue[target_slot] {
                        rq.enqueue(target_slot, t.priority);
                    }
                    woke = true;
                }
            }
        }
        let cur_still_running = cur < MAX_TASKS
            && occupied[cur]
            && tasks[cur].as_deref().map_or(false, |t| t.state == TaskState::Running);
        drop(guard);
        if woke {
            // SAFETY: Called after releasing SCHED_STATE.
            unsafe { crate::platform::broadcast_reschedule(); }
        }
        // SAFETY: Matches `irq_save` at entry.
        unsafe { crate::arch::irq_restore(saved_irq); }
        if !cur_still_running {
            yield_now();
        }
        return;
    }

    if guard.rq.in_queue[target_slot] {
        guard.rq.remove(target_slot);
    }

    let (new_rsp, new_cr3, new_kstack, new_fxsave, new_tls) = match guard.task_mut(target_slot) {
        Some(t) => {
            t.state = TaskState::Running;
            t.time_slice = task::DEFAULT_TIME_SLICE;
            (t.context.rsp, t.aspace_root, t.kernel_stack_top, t.arch_ctx.restore_ptr(), t.tls_base)
        }
        None => {
            drop(guard);
            // SAFETY: Matches `irq_save` at entry.
            unsafe { crate::arch::irq_restore(saved_irq); }
            return;
        }
    };

    let (old_rsp_ptr, old_fxsave, old_was_running, old_tls) = match guard.task_mut(cur) {
        Some(t) => (&mut t.context.rsp as *mut u64, t.arch_ctx.save_ptr(), t.state == TaskState::Running, t.tls_base),
        None => {
            let SchedState { occupied, tasks, rq } = &mut *guard;
            if occupied[target_slot] {
                if let Some(t) = tasks[target_slot].as_deref_mut() {
                    t.state = TaskState::Ready;
                    rq.enqueue(target_slot, t.priority);
                }
            }
            drop(guard);
            // SAFETY: Matches `irq_save` at entry.
            unsafe { crate::arch::irq_restore(saved_irq); }
            return;
        }
    };

    ON_CPU[target_slot].store(cpu_idx as u8, Ordering::Release);
    PENDING_PREV[cpu_idx].store(cur, Ordering::Release);
    PENDING_REQUEUE[cpu_idx].store(old_was_running, Ordering::Release);
    crate::arch::set_ap_current_slot(cpu_id, target_slot);
    if cpu_id == 0 {
        CURRENT.store(target_slot, Ordering::Relaxed);
    }
    drop(guard);

    // SAFETY: IF=0 guaranteed; `new_rsp`, `new_cr3`, `new_kstack` belong to target task with ON_CPU=cpu_idx.
    unsafe {
        if new_tls != old_tls {
            crate::arch::write_tls_base(new_tls);
        }
        crate::arch::set_kernel_stack(new_kstack);
        crate::arch::context_switch(old_rsp_ptr, new_rsp, new_cr3, new_kstack, old_fxsave, new_fxsave);
        finish_task_switch();
        crate::arch::irq_restore(saved_irq);
    }
}

pub fn boost_task_priority(slot: usize) {
    if slot >= MAX_TASKS { return; }
    let woke = {
        let mut st = SCHED_STATE.lock();
        let SchedState { occupied, tasks, rq } = &mut *st;
        let mut w = false;
        if occupied[slot] {
            if let Some(t) = tasks[slot].as_deref_mut() {
                if t.boost_saved_priority == 0 {
                    t.boost_saved_priority = t.priority;
                }
                t.priority = 2;
                if t.state == TaskState::Blocked || matches!(t.state, TaskState::BlockedFutex(_)) {
                    t.state = TaskState::Ready;
                    if ON_CPU[slot].load(Ordering::Acquire) == 0xFF && !rq.in_queue[slot] {
                        rq.enqueue(slot, 2);
                    }
                    w = true;
                } else if t.state == TaskState::Ready && rq.in_queue[slot] {
                    rq.remove(slot);
                    rq.enqueue(slot, 2);
                }
            }
        }
        w
    };
    if woke {
        // SAFETY: Called after releasing SCHED_STATE.
        unsafe { crate::platform::broadcast_reschedule(); }
    }
}

/// Donate higher caller priority (`donor_prio` < `target.priority`) to a server/owner task until reply/release.
pub fn donate_priority(target_slot: usize, donor_prio: u8) {
    if target_slot == 0 || target_slot >= MAX_TASKS {
        return;
    }
    let clamped_donor = donor_prio.clamp(1, 14);
    let mut st = SCHED_STATE.lock();
    let SchedState { occupied, tasks, rq } = &mut *st;
    if !occupied[target_slot] {
        return;
    }
    if let Some(t) = tasks[target_slot].as_deref_mut() {
        if clamped_donor < t.priority {
            if t.pi_saved_priority == 0 {
                t.pi_saved_priority = t.priority;
            }
            t.priority = clamped_donor;
            if t.state == TaskState::Ready && rq.in_queue[target_slot] {
                rq.remove(target_slot);
                rq.enqueue(target_slot, clamped_donor);
            }
        }
    }
}

/// Restore a task's original priority saved prior to Priority Inheritance donation.
pub fn restore_donated_priority(slot: usize) {
    if slot == 0 || slot >= MAX_TASKS {
        return;
    }
    let mut st = SCHED_STATE.lock();
    let SchedState { occupied, tasks, rq } = &mut *st;
    if !occupied[slot] {
        return;
    }
    if let Some(t) = tasks[slot].as_deref_mut() {
        if t.pi_saved_priority != 0 {
            let orig = t.pi_saved_priority;
            t.pi_saved_priority = 0;
            t.priority = orig;
            if t.state == TaskState::Ready && rq.in_queue[slot] {
                rq.remove(slot);
                rq.enqueue(slot, orig);
            }
        }
    }
}

pub fn find_task_slot(pid: u64) -> Option<usize> {
    SCHED_STATE.lock().find_slot(pid)
}

#[inline]
pub fn slot_pid(slot: usize) -> u64 {
    if slot >= MAX_TASKS { return 0; }
    SLOT_PIDS[slot].load(Ordering::Acquire)
}

#[inline]
pub fn current_pid() -> u64 {
    slot_pid(current_slot())
}

#[inline]
pub fn current_aspace() -> u64 {
    let cur = current_slot();
    if cur >= MAX_TASKS { return 0; }
    SLOT_ASPACE[cur].load(Ordering::Acquire)
}

pub fn current_slot() -> usize {
    crate::arch::current_task_slot()
}

/// قراءة عداد ticks منذ الإقلاع (للـ HAL Timer Trait)
pub fn tick_count() -> u64 {
    TICK_COUNT.load(Ordering::Relaxed)
}

#[inline]
pub fn is_task_alive(slot: usize) -> bool {
    SCHED_STATE.lock().is_alive(slot)
}

#[inline]
pub fn is_task_blocked(slot: usize) -> bool {
    SCHED_STATE.lock().task(slot).map_or(false, |t| t.state == TaskState::Blocked)
}

#[inline]
pub fn task_state(slot: usize) -> Option<TaskState> {
    SCHED_STATE.lock().task(slot).map(|t| t.state)
}

#[inline]
pub fn task_stack_guard_bottom(slot: usize) -> u64 {
    SCHED_STATE.lock().task(slot).map_or(0, |t| t.stack_guard_bottom)
}

#[inline]
pub fn task_kstack_top(slot: usize) -> Option<u64> {
    SCHED_STATE.lock().task(slot).map(|t| t.kernel_stack_top)
}

/// تحضير طلب Fastpath IPC تحت قفل واحد (resolve_port + target alive + caller pid)
pub fn fastpath_prepare_call(my_slot: usize, port_index: usize) -> Option<(usize, u64)> {
    let st = SCHED_STATE.lock();
    let dest_slot = st.resolve_port(my_slot, port_index)?;
    if !st.is_alive(dest_slot) {
        return None;
    }
    let sender_pid = st.task(my_slot).map_or(0, |t| t.pid);
    Some((dest_slot, sender_pid))
}

/// تحضير `sys_fastpath_reply_recv` تحت قفل واحد: `(dest_slot_if_blocked, my_pid, my_kstack)`
pub fn fastpath_prepare_reply(target_pid: u64, my_slot: usize) -> (Option<usize>, u64, u64) {
    let st = SCHED_STATE.lock();
    let dest = if target_pid != 0 && target_pid != u64::MAX {
        st.find_slot(target_pid).filter(|&d| {
            st.task(d).map_or(false, |t| t.state == TaskState::Blocked)
        })
    } else {
        None
    };
    let (my_pid, my_kstack) = st
        .task(my_slot)
        .map_or((0, 0), |t| (t.pid, t.kernel_stack_top));
    (dest, my_pid, my_kstack)
}

/// التحقق من خيط Embryo (Blocked) وجلب حدود مكدس النواة الخاص به
pub fn get_embryo_kstack(target_slot: usize) -> Option<(u64, u64)> {
    let kstack_top = {
        let st = SCHED_STATE.lock();
        let t = st.task(target_slot)?;
        if t.state != TaskState::Blocked {
            return None;
        }
        t.kernel_stack_top
    };
    let kstack_top_phys = get_kstack_top_phys(target_slot);
    Some((kstack_top, kstack_top_phys))
}

/// تفعيل خيط Embryo بسياقه الأولي ونقله إلى Ready + RunQueue
pub fn activate_embryo_task(target_slot: usize, init_ctx: CpuContext) -> bool {
    if target_slot >= MAX_TASKS { return false; }
    let mut st = SCHED_STATE.lock();
    let SchedState { occupied, tasks, rq } = &mut *st;
    if occupied[target_slot] {
        if let Some(t) = tasks[target_slot].as_deref_mut() {
            t.context = init_ctx;
            t.state = TaskState::Ready;
            rq.enqueue(target_slot, t.priority);
            return true;
        }
    }
    false
}

/// تفعيل مهمة مُنشأة عبر `sys_spawn` بعد اكتمال ربط المنافذ وإرسال IPI للأنوية
pub fn activate_spawned_task(slot: usize) {
    if slot >= MAX_TASKS { return; }
    {
        let mut st = SCHED_STATE.lock();
        let SchedState { occupied, tasks, rq } = &mut *st;
        if occupied[slot] {
            if let Some(t) = tasks[slot].as_deref_mut() {
                t.state = TaskState::Ready;
                rq.enqueue(slot, t.priority);
            }
        }
    }
    // SAFETY: Broadcast reschedule after releasing SCHED_STATE.
    unsafe { crate::platform::broadcast_reschedule(); }
}

/// إبطال مهمة Embryo قبل تشغيلها عند فشل الإعداد (توضع في `Dead` ليحصدها المجدول)
pub fn abort_embryo_task(slot: usize) {
    if let Some(t) = SCHED_STATE.lock().task_mut(slot) {
        t.state = TaskState::Dead;
    }
}

/// Req #6: مرجع لقفل الـ Spawn (للاستخدام في task_primitives.rs)
pub fn spawn_lock_acquire() -> impl Drop {
    spawn::SPAWN_LOCK_PUB.lock()
}

/// Req #6: إنشاء خانة مهمة جديدة (Embryo/Blocked) بمكدس نواة محجوز وفضاء عنونة.
///
/// مثل `spawn_from_elf` لكن بدون تحليل ELF — ينشئ هيكل المهمة فقط.
/// يُعيد PID الجديد أو `u64::MAX` عند نفاد الموارد.
pub fn allocate_embryo_task(
    aspace_cr3: u64,
    priority: u8,
    caller_pid: u64,
    caller_slot: usize,
) -> u64 {
    use crate::mm::{alloc_frame, dealloc_frame, vmm::PTE_WRITABLE, layout::*};

    let caller_cr3 = with_task(caller_slot, |t| t.aspace_root).unwrap_or(0);
    let caller_tg_idx = slot_tg_idx(caller_slot);
    let (tg_idx, existing_tgid) = match crate::mm::aspace::attach_thread(
        aspace_cr3,
        caller_pid,
        caller_cr3,
        caller_tg_idx,
    ) {
        Some(v) => v,
        None    => return u64::MAX,
    };

    // 1. تخصيص بنية المهمة خارج الأقفال ثم حجز خانة ذرياً
    let boxed_task = match Task::try_alloc_boxed(0, TaskState::Dead, priority) {
        Some(b) => b,
        None => {
            let _ = crate::mm::aspace::release_thread_ref(tg_idx);
            return u64::MAX;
        }
    };
    let slot = {
        let _g = spawn::SPAWN_LOCK_PUB.lock();
        let res = SCHED_STATE.lock().alloc_slot_with(boxed_task);
        match res {
            Ok(found) => found,
            Err(unused) => {
                drop(_g);
                drop(unused);
                let _ = crate::mm::aspace::release_thread_ref(tg_idx);
                return u64::MAX;
            }
        }
    };

    // 2. تخصيص مكدس النواة (نفس منطق spawn_from_elf)
    let mut kstack_pages = [0u64; KERNEL_STACK_PAGES];
    let kstack_hh = KERNEL_KSTACK_BASE + (slot as u64) * (KERNEL_STACK_SIZE as u64 + 4096);

    for i in 0..KERNEL_STACK_PAGES {
        let phys = match alloc_frame() {
            Some(f) => f,
            None => {
                for j in 0..i {
                    // SAFETY: Cleaning up partially allocated kernel stack pages belonging to reserved `slot`.
                    unsafe {
                        vmm::unmap_page(kstack_hh + 4096 + (j as u64) * 4096);
                        dealloc_frame(kstack_pages[j]);
                    }
                }
                let removed = SCHED_STATE.lock().take_slot(slot);
                drop(removed);
                let _ = crate::mm::aspace::release_thread_ref(tg_idx);
                return u64::MAX;
            }
        };
        // SAFETY: `phys` is a freshly allocated, exclusive 4KB physical frame reachable via DPM.
        unsafe { core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(phys), 0, 4096); }
        kstack_pages[i] = phys;
        let page_virt_hh = kstack_hh + 4096 + (i as u64) * 4096;
        // SAFETY: `page_virt_hh` lies inside slot's exclusive higher-half kernel stack region.
        let mapped = unsafe {
            crate::mm::vmm::map_page(page_virt_hh, phys, PTE_WRITABLE | crate::mm::vmm::PTE_NO_EXEC)
        };
        if mapped.is_err() {
            for j in 0..=i {
                // SAFETY: Unmapping and freeing frames after partial map failure for reserved `slot`.
                unsafe {
                    if j < i { vmm::unmap_page(kstack_hh + 4096 + (j as u64) * 4096); }
                    dealloc_frame(kstack_pages[j]);
                }
            }
            let removed = SCHED_STATE.lock().take_slot(slot);
            drop(removed);
            let _ = crate::mm::aspace::release_thread_ref(tg_idx);
            return u64::MAX;
        }
    }
    set_kstack_phys(slot, &kstack_pages);
    // SAFETY: Flush shared kernel window TLB mappings across CPUs.
    unsafe { crate::platform::broadcast_tlb_flush(); }

    let kstack_top = kstack_hh + 4096 + KERNEL_STACK_SIZE as u64;
    let pid = NEXT_PID.fetch_add(1, Ordering::Relaxed);
    let tgid = if existing_tgid == 0 {
        crate::mm::aspace::set_group_tgid_if_unset(tg_idx, pid)
    } else {
        existing_tgid
    };

    {
        let mut st = SCHED_STATE.lock();
        if let Some(t) = st.task_mut(slot) {
            t.pid = pid;
            t.tgid = tgid;
            t.tg_idx = tg_idx;
            t.tls_base = 0;
            t.state = TaskState::Blocked;
            t.aspace_root = aspace_cr3;
            t.kernel_stack_top = kstack_top;
            t.parent_pid = caller_pid;
        }
        set_slot_meta(slot, pid, aspace_cr3);
        set_slot_tg(slot, tg_idx);
    }

    serial_log!("[embryo] slot={} pid={} tgid={} aspace=0x{:x} prio={}\n",
        slot, pid, tgid, aspace_cr3, priority);
    pid
}

/// ⑪ ضبط أولوية العملية — 0=أعلى, 15=أدنى
/// لا يسمح بضبط priority=0 (محجوزة للنواة)
pub fn set_task_priority(slot: usize, priority: u8) -> bool {
    if slot >= MAX_TASKS { return false; }
    let mut st = SCHED_STATE.lock(); // P143-fix: منع سباق البيانات في SMP عند تعديل priority
    let p = priority.min(14);
    if p == 0 { return false; } // 0 = idle/kernel محجوز
    // 15 = idle slot محجوز — المستخدم يختار 1..=14
    let SchedState { occupied, tasks, rq } = &mut *st;
    if occupied[slot] {
        if let Some(t) = tasks[slot].as_deref_mut() {
            // [NQ2] إذا كانت مدرجة في RunQueue، أعد إدراجها بالأولوية الجديدة
            if t.state == TaskState::Ready && rq.in_queue[slot] {
                rq.remove(slot);
                t.priority = p;
                rq.enqueue(slot, p);
            } else {
                t.priority = p;
            }
            return true;
        }
    }
    false
}

/// ⑪ قراءة أولوية العملية
pub fn get_task_priority(slot: usize) -> u8 {
    SCHED_STATE.lock().task(slot).map_or(15, |t| t.priority)
}

/// ⑩ منح صلاحية لعملية من النواة — يُستدعى من services.rs فقط
///
/// مثال: منح init صلاحية Spawn بعد إطلاقها
pub fn kernel_grant_cap(slot: usize, cap: crate::cap::Capability) -> bool {
    let mut st = SCHED_STATE.lock();
    if let Some(t) = st.task_mut(slot) {
        crate::cap::grant_cap(&mut t.caps, cap)
    } else {
        false
    }
}

/// ⑩ التحقق من صلاحية عملية — يُستدعى من syscall handlers
pub fn check_cap(
    slot: usize,
    cap_type: crate::cap::CapType,
    required_rights: u8,
) -> bool {
    if slot >= MAX_TASKS { return false; }
    // [NQ5] حيازة SCHED_STATE لمنع سباق القراءة/الكتابة على CSpace في بيئات SMP
    let st = SCHED_STATE.lock();
    st.check_cap(slot, cap_type, required_rights)
}

/// التحقق من صلاحية مقيدة بهدف محدد (Target-bound Capability) تحت SCHED_STATE
pub fn check_cap_target(
    slot: usize,
    cap_type: crate::cap::CapType,
    target: u64,
    required_rights: u8,
) -> bool {
    if slot >= MAX_TASKS { return false; }
    let st = SCHED_STATE.lock();
    st.check_cap_target(slot, cap_type, target, required_rights)
}

/// 🔴 CVE-N5: منح صلاحية IPC — فقط النواة تستطيع ذلك
///
/// `granter_slot`: slot العملية التي تُمنح الصلاحية
/// `port_index`: رقم المنفذ (0..MAX_PORTS)
/// `target_slot`: slot العملية المستهدفة
pub fn grant_port(granter_slot: usize, port_index: usize, target_slot: usize) -> bool {
    if granter_slot >= MAX_TASKS || target_slot >= MAX_TASKS || port_index >= task::MAX_PORTS {
        return false;
    }
    let mut st = SCHED_STATE.lock();
    if let Some(t) = st.task_mut(granter_slot) {
        t.ports[port_index] = task::IpcPort { target_slot, active: true };
        true
    } else {
        false
    }
}

/// 🔴 CVE-N5: تحليل منفذ IPC → slot فعلي
///
/// يُستدعى من SYS_SEND بدل raw PID
pub fn resolve_port(sender_slot: usize, port_index: usize) -> Option<usize> {
    if sender_slot >= MAX_TASKS || port_index >= task::MAX_PORTS { return None; }
    let st = SCHED_STATE.lock();
    st.resolve_port(sender_slot, port_index)
}

/// حفظ PID آخر مرسل في بنية العملية — يُستدعى من SYS_RECV بعد pop
pub fn set_last_sender(slot: usize, sender_pid: u64) {
    if let Some(task) = SCHED_STATE.lock().task_mut(slot) {
        task.last_sender_pid = sender_pid;
    }
}

/// [NQ4] حفظ badge آخر رسالة IPC مستقبَلة — يُستدعى من SYS_RECV بعد pop
pub fn set_last_badge(slot: usize, badge: u64) {
    if let Some(task) = SCHED_STATE.lock().task_mut(slot) {
        task.last_badge = badge;
    }
}

/// [NQ4] إعادة last_badge — يُستدعى من SYS_GET_BADGE
pub fn get_last_badge(slot: usize) -> u64 {
    SCHED_STATE.lock().task(slot).map_or(0, |t| t.last_badge)
}

/// P183-fix: Cursor دائري لضمان عدالة FIFO في `wake_sender_for`.
/// يمنع انحياز Slot-0: كل استيقاظ يبدأ البحث بعد آخر slot أُيقظ.
static SENDER_WAKE_CURSOR: AtomicUsize = AtomicUsize::new(0);

/// P89-fix: إيقاظ أول مرسل محجوب كان ينتظر مساحة في صندوق بريد dest_slot
///
/// يُستدعى من sys_recv / sys_recv2 بعد pop() ناجح.
/// P183-fix: استخدام cursor دائري (Round-Robin) لضمان FIFO عادل بين المرسلين.
/// P183-fix: إرسال broadcast_reschedule() لتنبيه APs الخاملة بالمهمة الجديدة.
pub fn wake_sender_for(dest_slot: usize) {
    let start = SENDER_WAKE_CURSOR.load(Ordering::Relaxed);
    let count = task::MAX_TASKS;
    let mut woke = false;
    {
        let mut st = SCHED_STATE.lock();
        let SchedState { occupied, tasks, rq } = &mut *st;
        for i in 0..count {
            let s = (start + 1 + i) % count;
            if occupied[s] {
                if let Some(t) = tasks[s].as_deref_mut() {
                    if t.state == task::TaskState::Blocked && t.ipc_blocked_dest == dest_slot {
                        t.state = task::TaskState::Ready;
                        if ON_CPU[s].load(Ordering::Acquire) == 0xFF && !rq.in_queue[s] {
                            rq.enqueue(s, t.priority);
                        }
                        SENDER_WAKE_CURSOR.store(s, Ordering::Relaxed);
                        woke = true;
                        break;
                    }
                }
            }
        }
    }
    if woke {
        // SAFETY: Called after releasing SCHED_STATE to wake idle CPUs via IPI.
        unsafe { crate::platform::broadcast_reschedule(); }
    }
}

/// جلب PID آخر مرسل لعملية في slot معين — يُقرأ عبر SYS_GET_SENDER
pub fn get_last_sender(slot: usize) -> u64 {
    SCHED_STATE.lock().task(slot).map_or(0, |task| task.last_sender_pid)
}

/// منح قناة IPC ثنائية بين init والخدمة المنشأة حديثاً.
///
/// - Port 0 في الخدمة الجديدة (slot_b) محجوز دائماً للتواصل مع init (slot_a).
/// - init تحصل على أول منفذ فارغ يشير للخدمة الجديدة.
///
/// # P31-fix: تُعيد `Ok(())` عند النجاح أو `Err(())` إذا نفدت المنافذ.
///
/// 🔴 تُستدعى حصراً من الكيرنل عقب spawn ناجح — لا تستدعها من Ring 3.
pub fn kernel_grant_port_pair(slot_a: usize, slot_b: usize) -> Result<(), ()> {
    if slot_a >= MAX_TASKS || slot_b >= MAX_TASKS || slot_a == slot_b {
        return Err(());
    }
    let mut st = SCHED_STATE.lock();
    // slot_a (init) ← أول منفذ فارغ يشير لـ slot_b
    let mut granted = false;
    if let Some(task_a) = st.task_mut(slot_a) {
        for port in task_a.ports.iter_mut() {
            if !port.active {
                *port = task::IpcPort { target_slot: slot_b, active: true };
                granted = true;
                break;
            }
        }
        if !granted {
            // P31-fix: منافذ slot_a ممتلئة — أبلغ المستدعي بالفشل
            crate::serial_log!(
                "[sched] kernel_grant_port_pair: slot_a={} has no free ports (MAX_PORTS={})",
                slot_a, task::MAX_PORTS
            );
            return Err(());
        }
    } else {
        return Err(()); // slot_a غير موجود
    }
    // Port 0 في slot_b محجوز دائماً لـ init (slot_a)
    if let Some(task_b) = st.task_mut(slot_b) {
        task_b.ports[0] = task::IpcPort { target_slot: slot_a, active: true };
    } else {
        // تراجع عن منح المنفذ في slot_a لأن slot_b لا يوجد
        if let Some(task_a) = st.task_mut(slot_a) {
            for port in task_a.ports.iter_mut() {
                if port.active && port.target_slot == slot_b {
                    port.active = false;
                    break;
                }
            }
        }
        return Err(());
    }
    Ok(())
}

/// يُعيد رقم المنفذ الذي مُنح لـ slot_a باتجاه slot_b.
/// يُستدعى مباشرة بعد `kernel_grant_port_pair`.
pub fn get_granted_port_index(slot_a: usize, slot_b: usize) -> Option<usize> {
    SCHED_STATE.lock().task(slot_a).and_then(|task| {
        task.ports.iter().position(|p| p.active && p.target_slot == slot_b)
    })
}

/// البحث عن منفذ رد: أي منفذ في receiver_slot يشير لـ sender_slot
///
/// يُستخدم من SYS_RECV2 لإرجاع reply_port مباشرة.
/// يرجع None لو:
///   - المرسل ميت (Exited/Dead) — يمنع إرسال ردود لعمليات ميتة
///   - لا يوجد منفذ مُفعّل في المستقبل يشير للمرسل
///   - المستقبل أو المرسل غير موجود
pub fn find_reply_port(receiver_slot: usize, sender_slot: usize) -> Option<usize> {
    if receiver_slot >= MAX_TASKS || sender_slot >= MAX_TASKS { return None; }
    let st = SCHED_STATE.lock();
    // تحقق أن المرسل لا يزال حياً
    if !st.is_alive(sender_slot) {
        return None;
    }
    st.task(receiver_slot).and_then(|task| {
        task.ports.iter().position(|p| p.active && p.target_slot == sender_slot)
    })
}

// enter_usermode نُقلت → arch::user_trampoline (arch/x86_64/cpu.rs)

/// قراءة عداد context switches الناتجة عن yield (للاختبار فقط)
#[cfg(feature = "abi-test-input")]
pub fn get_switch_count() -> u64 {
    SWITCH_COUNT.load(Ordering::Relaxed)
}

#[inline(always)]
fn record_yield_switch(from_yield: bool) {
    #[cfg(feature = "abi-test-input")]
    if from_yield {
        SWITCH_COUNT.fetch_add(1, Ordering::Relaxed);
    }
    #[cfg(not(feature = "abi-test-input"))]
    let _ = from_yield;
}

/// مقاطعة التايمر — يستدعيها IRQ handler (الاسم ثابت)
pub unsafe fn tick() {
    tick_inner(false);
}

static NEXT_SLEEP_WAKEUP_NS: AtomicU64 = AtomicU64::new(u64::MAX);

fn wake_expired_sleepers() {
    let min_deadline = NEXT_SLEEP_WAKEUP_NS.load(Ordering::Acquire);
    if min_deadline == u64::MAX {
        return;
    }
    let now_ns = crate::platform::monotonic_ns();
    if now_ns < min_deadline {
        return;
    }

    const WAKE_BATCH: usize = 32;
    let mut woke_any = false;
    loop {
        let mut expired_futex: [(u16, u64); WAKE_BATCH] = [(u16::MAX, 0); WAKE_BATCH];
        let mut n_futex = 0usize;
        let mut hit_batch_cap = false;
        {
            let mut st = SCHED_STATE.lock();
            let mut next_earliest = u64::MAX;
            let SchedState { occupied, tasks, rq } = &mut *st;
            for slot in 1..MAX_TASKS {
                if occupied[slot] {
                    let Some(t) = tasks[slot].as_deref_mut() else { continue; };
                    let dl = t.sleep_deadline_ns;
                    if dl == 0 {
                        continue;
                    }
                    let is_sleep_wait = t.state == TaskState::Blocked || matches!(t.state, TaskState::BlockedFutex(_));
                    if !is_sleep_wait {
                        t.sleep_deadline_ns = 0;
                        continue;
                    }
                    if now_ns >= dl {
                        if let TaskState::BlockedFutex(uaddr) = t.state {
                            if n_futex < WAKE_BATCH {
                                expired_futex[n_futex] = (slot as u16, uaddr);
                                n_futex += 1;
                            } else {
                                hit_batch_cap = true;
                                if dl < next_earliest {
                                    next_earliest = dl;
                                }
                                break;
                            }
                        }
                        t.sleep_deadline_ns = 0;
                        t.sleep_timed_out = true;
                        t.state = TaskState::Ready;
                        let prio = t.priority;
                        if ON_CPU[slot].load(Ordering::Acquire) == 0xFF && !rq.in_queue[slot] {
                            rq.enqueue(slot, prio);
                        }
                        woke_any = true;
                    } else if dl < next_earliest {
                        next_earliest = dl;
                    }
                }
            }
            NEXT_SLEEP_WAKEUP_NS.store(next_earliest, Ordering::Release);
        }

        for &(slot, uaddr) in &expired_futex[..n_futex] {
            crate::syscall::futex::remove_expired_waiter(slot as usize, uaddr);
        }
        if !hit_batch_cap {
            break;
        }
    }
    if woke_any {
        // SAFETY: Called after releasing SCHED_STATE to wake idle cores.
        unsafe { crate::platform::broadcast_reschedule(); }
    }
}

/// منطق الجدولة — Priority (16 مستوى) + Round-Robin داخل نفس المستوى
/// from_yield=true ← استدعاء من yield_now()
/// from_yield=false ← استدعاء من Timer IRQ
fn tick_inner(from_yield: bool) {
    // SAFETY: Balanced with `irq_restore` on every return path; protects lock from same-CPU timer re-entry.
    let saved_irq = unsafe { crate::arch::irq_save() };
    TICK_COUNT.fetch_add(1, Ordering::Relaxed);

    if !INITIALIZED.load(Ordering::Relaxed) {
        // SAFETY: Matches `irq_save` above.
        unsafe { crate::arch::irq_restore(saved_irq); }
        return;
    }

    let cur = CURRENT.load(Ordering::Relaxed);

    // ── reap: تنظيف العمليات الميتة التي لا يشغلها أي معالج ──────────────
    reap_pending_dead();
    wake_expired_sleepers();

    let mut sched_guard = SCHED_STATE.lock();

    // مزامنة: أضف فقط المهام Ready وغير المشغولة على أي نواة (ON_CPU == 0xFF)
    {
        let SchedState { occupied, tasks, rq } = &mut *sched_guard;
        for slot in 0..MAX_TASKS {
            if occupied[slot] {
                if let Some(t) = tasks[slot].as_deref() {
                    let dispatchable = t.state == TaskState::Ready
                        && ON_CPU[slot].load(Ordering::Acquire) == 0xFF
                        && (slot == 0 || (t.pid != 0 && t.aspace_root != 0 && t.context.rsp != 0));
                    if dispatchable && !rq.in_queue[slot] {
                        rq.enqueue(slot, t.priority);
                    }
                    if !dispatchable && rq.in_queue[slot] {
                        rq.remove(slot);
                    }
                }
            } else if rq.in_queue[slot] {
                rq.remove(slot);
            }
        }
    }

    let bitmap64 = sched_guard.rq.bitmap;
    let bitmap16 = (bitmap64 & 0xFFFF) as u16;
    PRIORITY_BITMAP.store(bitmap16, Ordering::Relaxed);

    if bitmap64 == 0 {
        if let Some(cur_task) = sched_guard.task_mut(cur) {
            if cur_task.state == TaskState::Ready {
                cur_task.state = TaskState::Running;
            }
        }
        drop(sched_guard);
        // SAFETY: Matches `irq_save` at entry.
        unsafe { crate::arch::irq_restore(saved_irq); }
        return;
    }

    // [NQ3] فحص الحصة الزمنية + حماية أولويات المهام العاملة:
    // - لا نقاطع مهمة Running لصالح أولوية أدنى (مثل idle عند time_slice == 0)
    // - عند yield_now() نسمح بتشغيل أي مهمة مستخدم أخرى، لكن لا نُبدّل Running → idle
    let cur_is_running = sched_guard.task(cur).map_or(false, |t| t.state == TaskState::Running);
    if let Some(cur_task) = sched_guard.task_mut(cur) {
        let cur_prio  = cur_task.priority as u64;
        let best_prio = bitmap64.trailing_zeros() as u64;
        if !from_yield && cur_task.state == TaskState::Running {
            if best_prio > cur_prio {
                cur_task.time_slice = task::DEFAULT_TIME_SLICE;
                drop(sched_guard);
                // SAFETY: Matches `irq_save` at entry.
                unsafe { crate::arch::irq_restore(saved_irq); }
                return;
            }
            if best_prio == cur_prio && cur_task.time_slice > 0 {
                cur_task.time_slice -= 1;
                drop(sched_guard);
                // SAFETY: Matches `irq_save` at entry.
                unsafe { crate::arch::irq_restore(saved_irq); }
                return;
            }
        }
        cur_task.time_slice = task::DEFAULT_TIME_SLICE;
    }

    let next_opt = sched_guard.rq.pick_next(cur);
    let next = match next_opt {
        Some(n) if n != cur && !(n == 0 && cur != 0 && cur_is_running) => n,
        _ => {
            let SchedState { occupied, tasks, rq } = &mut *sched_guard;
            if cur < MAX_TASKS && occupied[cur] {
                if let Some(cur_task) = tasks[cur].as_deref_mut() {
                    if cur_task.state == TaskState::Ready {
                        cur_task.state = TaskState::Running;
                        if rq.in_queue[cur] { rq.remove(cur); }
                    }
                }
            }
            drop(sched_guard);
            // SAFETY: Matches `irq_save` at entry.
            unsafe { crate::arch::irq_restore(saved_irq); }
            return;
        }
    };

    if sched_guard.rq.in_queue[next] {
        sched_guard.rq.remove(next);
    }

    // Priority Decay
    if let Some(t) = sched_guard.task_mut(cur) {
        if t.boost_saved_priority != 0 {
            t.priority = t.boost_saved_priority;
            t.boost_saved_priority = 0;
        }
    }

    record_yield_switch(from_yield);

    let old = cur;
    let old_was_running = sched_guard.task(old).map_or(false, |t| t.state == TaskState::Running);

    let (new_rsp, new_cr3, new_kstack, new_fxsave, new_tls) = match sched_guard.task_mut(next) {
        Some(t) => {
            t.state = TaskState::Running;
            t.time_slice = task::DEFAULT_TIME_SLICE;
            (t.context.rsp, t.aspace_root, t.kernel_stack_top, t.arch_ctx.restore_ptr(), t.tls_base)
        }
        None => {
            drop(sched_guard);
            // SAFETY: Matches `irq_save` at entry.
            unsafe { crate::arch::irq_restore(saved_irq); }
            return;
        }
    };
    let (old_rsp_ptr, old_fxsave, old_tls) = match sched_guard.task_mut(old) {
        Some(t) => (&mut t.context.rsp as *mut u64, t.arch_ctx.save_ptr(), t.tls_base),
        None => {
            let SchedState { occupied, tasks, rq } = &mut *sched_guard;
            if next < MAX_TASKS && occupied[next] {
                if let Some(t) = tasks[next].as_deref_mut() {
                    t.state = TaskState::Ready;
                    rq.enqueue(next, t.priority);
                }
            }
            drop(sched_guard);
            // SAFETY: Matches `irq_save` at entry.
            unsafe { crate::arch::irq_restore(saved_irq); }
            return;
        }
    };

    ON_CPU[next].store(0, Ordering::Release);
    PENDING_PREV[0].store(old, Ordering::Release);
    PENDING_REQUEUE[0].store(old_was_running, Ordering::Release);
    CURRENT.store(next, Ordering::Relaxed);
    crate::arch::set_ap_current_slot(0, next);
    drop(sched_guard); // IF stays 0 via irq_save()

    // SAFETY: IF=0 via irq_save; destination task `next` is exclusively owned on CPU 0.
    unsafe {
        if new_tls != old_tls {
            crate::arch::write_tls_base(new_tls);
        }
        crate::arch::set_kernel_stack(new_kstack);
        crate::arch::context_switch(old_rsp_ptr, new_rsp, new_cr3, new_kstack, old_fxsave, new_fxsave);
        finish_task_switch();
        crate::arch::irq_restore(saved_irq);
    }
}

/// تنظيف جميع المهام الميتة غير المشغولة على أي نواة (محمي بـ REAP_LOCK)
pub fn reap_pending_dead() {
    const REAP_BATCH: usize = 32;
    let _reap_guard = REAP_LOCK.lock();
    let cur = current_slot();
    let mut next_start = 1usize;
    loop {
        let mut to_reap: [u16; REAP_BATCH] = [u16::MAX; REAP_BATCH];
        let mut reap_count = 0usize;
        let mut more_after: Option<usize> = None;
        {
            let mut st = SCHED_STATE.lock();
            for s in next_start..MAX_TASKS {
                if s == cur || is_slot_in_use_on_any_cpu(s) { continue; }
                if let Some(t) = st.task_mut(s) {
                    if t.state == TaskState::Exited && t.parent_pid == 0 {
                        t.state = TaskState::Dead;
                    }
                    if t.state == TaskState::Dead && t.pid != 0 {
                        if reap_count < REAP_BATCH {
                            to_reap[reap_count] = s as u16;
                            reap_count += 1;
                        } else {
                            more_after = Some(s);
                            break;
                        }
                    }
                }
            }
        }
        for &slot_u16 in &to_reap[..reap_count] {
            let s = slot_u16 as usize;
            if !is_slot_in_use_on_any_cpu(s) {
                reap_dead_task(s);
            }
        }
        match more_after {
            Some(s) => next_start = s,
            None => break,
        }
    }
}

/// 🆕 4.2: تنظيف كامل لعملية ميتة
///
/// يُستدعى من reap_pending_dead تحت REAP_LOCK — المقاطعات معطّلة
/// ⚠️ لا يُستدعى على slot 0 (idle) أو slot == CURRENT
fn reap_dead_task(slot: usize) {
    use crate::mm::{vmm, layout::{KERNEL_STACK_PAGES, KERNEL_STACK_SIZE}};

    // ── 0. تحقق ذري تحت SCHED_STATE قبل أي تفكيك (يمنع سباق مع spawn/ap_schedule) ──
    {
        let verify = SCHED_STATE.lock();
        if is_slot_in_use_on_any_cpu(slot) {
            return;
        }
        match verify.task(slot) {
            Some(t) if t.state == TaskState::Dead && t.pid != 0 => {}
            _ => return,
        }
    }

    // ── 0b. P45-fix: إلغاء تسجيل مقاطعات العملية الميتة وحجبها عتادياً ──
    crate::irq::unregister_slot(slot);

    // ── 1+2. P177-fix: إلغاء المنافذ وتفريغ الصندوق تحت SCHED_STATE الموحد ──
    let aspace;
    let tg_idx;
    let dead_pid;
    let mut sibling_handoff: Option<(usize, u64)> = None;
    {
        let mut pg = SCHED_STATE.lock();

        dead_pid = pg.task(slot).map_or(0, |t| t.pid);
        tg_idx = pg.task(slot).map_or(crate::mm::aspace::INVALID_TG_IDX, |t| t.tg_idx);
        // إلغاء جميع المنافذ والقدرات المرتبطة بهذه العملية الميتة أولاً
        for s in 0..MAX_TASKS {
            if s == slot { continue; }
            if let Some(t) = pg.task_mut(s) {
                if sibling_handoff.is_none()
                    && tg_idx != crate::mm::aspace::INVALID_TG_IDX
                    && t.tg_idx == tg_idx
                    && t.state != TaskState::Exited
                    && t.state != TaskState::Dead
                {
                    sibling_handoff = Some((s, t.pid));
                }
                for port in t.ports.iter_mut() {
                    if port.active && port.target_slot == slot {
                        port.active = false;
                    }
                }
                if dead_pid != 0 {
                    let _ = t.caps.revoke(crate::cap::CapType::Endpoint, dead_pid);
                }
            }
        }

        // تفريغ صندوق البريد بعد ضمان إيقاف جميع المرسلين الجدد عبر المنافذ
        crate::ipc::clear_mailbox(slot);

        aspace = pg.task(slot).map_or(0, |t| t.aspace_root);
    } // SCHED_STATE يُحرَّر هنا

    // ── 3. فك تثبيت DMA ومسح معطيات الإطلاق وتنظيف فضاءات الأيتام قبل التحرير ─────────
    crate::mm::dma::unpin_task_pages(slot);
    spawn::clear_task_args(slot);
    crate::mm::aspace::reap_orphan_created_aspaces(dead_pid);

    // ── 3a+3b. تحرير VMAs وSHM وفضاء العنونة فقط عند موت آخر خيط في المجموعة ──
    let released_group = crate::mm::aspace::release_thread_ref(tg_idx);
    let (group_cr3, group_dead) = match released_group {
        Some((cr3, mut vma_copy)) => {
            if cr3 != 0 {
                // SAFETY: Last thread in group exited; unreachable from any CPU or IPC, and VMAs were swapped out exclusively.
                unsafe {
                    crate::syscall::mmap::free_all_vmas(&mut vma_copy, cr3);
                }
            }
            crate::mm::shm::reap_aspace_shm(slot, cr3, true, None);
            (cr3, true)
        }
        None => {
            crate::mm::shm::reap_aspace_shm(slot, aspace, false, sibling_handoff);
            (0, false)
        }
    };

    // [3] تنظيف رموز الرد المحجوزة لهذه العملية — منع تسريب REPLY_POOL
    crate::ipc::reply::reap_task_reply_tokens(slot);
    crate::ipc::endpoint::reap_task_endpoints(slot);

    // [4] تنظيف Waitsets المملوكة لهذه العملية
    crate::ipc::waitset::reap_task_waitsets(slot);

    // [NQ1] مسح خانات Futex للعملية الميتة — منع Slot-Reuse Aliasing
    crate::syscall::futex::reap_task_futex(slot);

    // [NQ2] تنظيف عقد CDT للعملية الميتة — منع Slot-Reuse Aliasing في شجرة الاشتقاق
    qet4_cap::cdt::cdt_cleanup_task(slot);

    if group_dead && group_cr3 != 0 {
        // SAFETY: All group threads dead, VMAs and SHM torn down across all CPUs.
        unsafe { vmm::free_user_address_space(group_cr3); }
    }

    // ── 4. تحرير مكدسات النواة (HHDM Shared Window PML4[511]) ──
    let kstack_hh = crate::mm::layout::KERNEL_KSTACK_BASE + (slot as u64) * (KERNEL_STACK_SIZE as u64 + 4096);
    for i in 0..KERNEL_STACK_PAGES {
        // SAFETY: Kernel stack virtual range for `slot` is exclusively owned while reaping.
        unsafe { vmm::unmap_page(kstack_hh + 4096 + (i as u64 * 4096)); }
    }
    // SAFETY: Broadcast TLB flush after unmapping kernel stack pages before freeing physical frames.
    unsafe { crate::platform::broadcast_tlb_flush(); }
    let kpages = take_kstack_phys(slot);
    for phys in kpages {
        if phys != 0 {
            // SAFETY: Stack unmapped and TLB flushed on all CPUs; physical frame has no aliases.
            unsafe { crate::mm::dealloc_frame(phys); }
        }
    }

    // ── 5. تحرير slot تحت SCHED_STATE ──
    {
        let dead_task = {
            let mut clear = SCHED_STATE.lock();
            let d = clear.take_slot(slot);
            clear.rq.remove(slot);
            d
        };
        drop(dead_task);
        SLOT_PIDS[slot].store(0, Ordering::Release);
        SLOT_ASPACE[slot].store(0, Ordering::Release);
        SLOT_TG_IDX[slot].store(crate::mm::aspace::INVALID_TG_IDX, Ordering::Release);
        TASK_NOTIFICATIONS[slot].store(0, Ordering::Release);
    }

    serial_log!("[sched] reap: slot={} freed\n", slot);
}

// ── Phase 38-B: AP Scheduler Entry ────────────────────────────────────

/// نقطة دخول المجدول لكل AP — تُستدعى في حلقة بعد halt() (إصلاح P11)
///
/// تبحث عن أول مهمة Ready لا يشغّلها BSP (slot 0 محجوز للـ BSP idle).
/// تستخدم per-CPU current_slot في PerCpu بدلاً من CURRENT العالمي
/// لتجنب تعارض البيانات مع BSP.
///
/// # Safety
/// يجب أن تكون المقاطعات مفعّلة قبل الاستدعاء (sti).
/// لا يُستدعى من BSP — فقط من APs.
pub unsafe fn ap_schedule() {
    ap_schedule_inner(false);
}

fn ap_schedule_inner(from_yield: bool) {
    // SAFETY: Balanced with `irq_restore` on every exit path; saves IF before acquiring scheduler lock.
    let saved_irq = unsafe { crate::arch::irq_save() };
    if !INITIALIZED.load(Ordering::Relaxed) {
        // SAFETY: Matches `irq_save` above.
        unsafe { crate::arch::irq_restore(saved_irq); }
        return;
    }

    let cpu_id = crate::arch::current_logical_cpu_id();
    let cpu_idx = cpu_id.min(7);
    let my_current = crate::arch::get_ap_current_slot(cpu_id);

    let mut sched_guard = SCHED_STATE.lock();

    // مزامنة المهام القابلة للجدولة (ON_CPU == 0xFF فقط)
    let mut candidate = usize::MAX;
    {
        let SchedState { occupied, tasks, rq } = &mut *sched_guard;
        for slot in 1..MAX_TASKS {
            if occupied[slot] {
                if let Some(t) = tasks[slot].as_deref() {
                    let dispatchable = t.state == TaskState::Ready
                        && ON_CPU[slot].load(Ordering::Acquire) == 0xFF
                        && (slot == 0 || (t.pid != 0 && t.aspace_root != 0 && t.context.rsp != 0));
                    if dispatchable && !rq.in_queue[slot] {
                        rq.enqueue(slot, t.priority);
                    }
                    if !dispatchable && rq.in_queue[slot] {
                        rq.remove(slot);
                    }
                }
            } else if rq.in_queue[slot] {
                rq.remove(slot);
            }
        }
        if let Some(next) = rq.pick_next(my_current) {
            if next != 0 && next != my_current {
                candidate = next;
            }
        }
    }

    let cur_state = if my_current != 0 {
        sched_guard.task(my_current).map(|t| t.state).unwrap_or(TaskState::Dead)
    } else {
        TaskState::Running
    };

    if candidate == usize::MAX {
        // إذا حُجبت العملية أو ماتت (أو كنا عائدين من block وخرجت) وليس لدينا بديل جاهز:
        // ارجع إلى مكدس الخمول لهذا AP بدلاً من الدوران على مكدس العملية المعلقة.
        if my_current != 0 && cur_state == TaskState::Ready {
            let SchedState { occupied, tasks, rq } = &mut *sched_guard;
            if occupied[my_current] {
                if let Some(t) = tasks[my_current].as_deref_mut() {
                    t.state = TaskState::Running;
                    if rq.in_queue[my_current] {
                        rq.remove(my_current);
                    }
                }
            }
            drop(sched_guard);
            // SAFETY: Matches `irq_save` at entry.
            unsafe { crate::arch::irq_restore(saved_irq); }
            return;
        }

        let idle_rsp = AP_DUMMY_RSP[cpu_idx].load(Ordering::Relaxed);
        if my_current != 0 && cur_state != TaskState::Running && idle_rsp != 0 {
            let safe_root = sched_guard.task(0).map(|t| t.aspace_root).unwrap_or(0);
            if safe_root != 0 {
                let old_tls = sched_guard.task(my_current).map_or(0, |t| t.tls_base);
                let (old_rsp_ptr, old_fxsave) = match sched_guard.task_mut(my_current) {
                    Some(t) => (&mut t.context.rsp as *mut u64, t.arch_ctx.save_ptr()),
                    None => (
                        AP_DUMMY_RSP[cpu_idx].as_ptr(),
                        // SAFETY: cpu_idx < 8 is exclusive to this AP with IF=0.
                        unsafe { crate::arch::dummy_arch_ctx_save_ptr(cpu_idx) },
                    ),
                };
                // SAFETY: cpu_idx < 8 is exclusive to this AP with IF=0.
                let dummy_fx = unsafe { crate::arch::dummy_arch_ctx_save_ptr(cpu_idx) };
                PENDING_PREV[cpu_idx].store(my_current, Ordering::Release);
                PENDING_REQUEUE[cpu_idx].store(false, Ordering::Release);
                crate::arch::set_ap_current_slot(cpu_id, 0);
                drop(sched_guard);

                // SAFETY: IF=0 via irq_save; returning from blocked/exited AP task onto AP idle RSP.
                unsafe {
                    if old_tls != 0 {
                        crate::arch::write_tls_base(0);
                    }
                    crate::arch::context_switch(old_rsp_ptr, idle_rsp, safe_root, 0, old_fxsave, dummy_fx);
                    finish_task_switch();
                    crate::arch::irq_restore(saved_irq);
                }
                return;
            }
        }

        if my_current == 0 || cur_state == TaskState::Exited || cur_state == TaskState::Dead {
            // SAFETY: Reading/restoring idle root CR3/TTBR0 on AP with no runnable task.
            unsafe {
                let hw_root = crate::arch::user_root();
                let safe_root = sched_guard.task(0).map(|t| t.aspace_root).unwrap_or(hw_root);
                if hw_root != safe_root && safe_root != 0 {
                    crate::arch::set_user_root(safe_root);
                }
            }
        }
        drop(sched_guard);
        // SAFETY: Matches `irq_save` at entry.
        unsafe { crate::arch::irq_restore(saved_irq); }
        return;
    }

    if sched_guard.rq.in_queue[candidate] {
        sched_guard.rq.remove(candidate);
    }

    let (new_rsp, new_cr3, new_kstack, new_fxsave, new_tls) = match sched_guard.task_mut(candidate) {
        Some(t) => {
            t.state = TaskState::Running;
            t.time_slice = task::DEFAULT_TIME_SLICE;
            (t.context.rsp, t.aspace_root, t.kernel_stack_top, t.arch_ctx.restore_ptr(), t.tls_base)
        }
        None => {
            drop(sched_guard);
            // SAFETY: Matches `irq_save` at entry.
            unsafe { crate::arch::irq_restore(saved_irq); }
            return;
        }
    };

    let (old_rsp_ptr, old_fxsave, old_tls) = if my_current == 0 {
        (
            AP_DUMMY_RSP[cpu_idx].as_ptr(),
            // SAFETY: cpu_idx < 8 is exclusive to this AP with IF=0.
            unsafe { crate::arch::dummy_arch_ctx_save_ptr(cpu_idx) },
            0u64,
        )
    } else {
        match sched_guard.task_mut(my_current) {
            Some(t) => (&mut t.context.rsp as *mut u64, t.arch_ctx.save_ptr(), t.tls_base),
            None => (
                AP_DUMMY_RSP[cpu_idx].as_ptr(),
                // SAFETY: cpu_idx < 8 is exclusive to this AP with IF=0.
                unsafe { crate::arch::dummy_arch_ctx_save_ptr(cpu_idx) },
                0u64,
            ),
        }
    };

    record_yield_switch(from_yield);

    ON_CPU[candidate].store(cpu_idx as u8, Ordering::Release);
    if my_current != 0 {
        PENDING_PREV[cpu_idx].store(my_current, Ordering::Release);
        PENDING_REQUEUE[cpu_idx].store(cur_state == TaskState::Running, Ordering::Release);
    } else {
        PENDING_PREV[cpu_idx].store(usize::MAX, Ordering::Release);
        PENDING_REQUEUE[cpu_idx].store(false, Ordering::Release);
    }
    crate::arch::set_ap_current_slot(cpu_id, candidate);
    drop(sched_guard); // IF stays 0 via irq_save()

    // SAFETY: IF=0 guaranteed; `new_rsp`, `new_cr3`, `new_kstack` belong exclusively to `candidate` with ON_CPU=cpu_idx.
    unsafe {
        if new_tls != old_tls {
            crate::arch::write_tls_base(new_tls);
        }
        crate::arch::set_kernel_stack(new_kstack);
        crate::arch::context_switch(old_rsp_ptr, new_rsp, new_cr3, new_kstack, old_fxsave, new_fxsave);
        finish_task_switch();
        crate::arch::irq_restore(saved_irq);
    }
}
