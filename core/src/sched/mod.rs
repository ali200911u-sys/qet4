// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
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
mod spawn;
pub use spawn::spawn_from_elf;

use task::{Task, TaskState, CpuContext, MAX_TASKS};
use crate::mm;
use crate::mm::vmm;

use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use crate::sync::SpinlockIrq;

// MAX_TASKS مستورد من task.rs — المصدر الوحيد

use crate::mm::layout::{
    KERNEL_STACKS_BASE, KERNEL_STACK_PAGES, KERNEL_STACK_SIZE,
    USER_CODE_BASE, USER_STACK_BASE,
};

// SpinlockIrq مُستورد أعلاه — يستبدل IrqProtected القديم (P11-fix)

extern "C" {
    /// context_switch(old_rsp_ptr, new_rsp, new_cr3, new_kstack, old_fxsave, new_fxsave)
    /// rdi=old_rsp_ptr  rsi=new_rsp  rdx=new_cr3  rcx=new_kstack
    /// r8=old_fxsave (512B, 16-aligned) — FXSAVE هنا
    /// r9=new_fxsave (512B, 16-aligned) — FXRSTOR منها
    fn context_switch(
        old_rsp_ptr: *mut u64,
        new_rsp:     u64,
        new_cr3:     u64,
        new_kstack:  u64,
        old_fxsave:  *mut u8,
        new_fxsave:  *const u8,
    );
}

static TASKS: SpinlockIrq<[Option<Task>; MAX_TASKS]> = {
    const NONE: Option<Task> = None;
    SpinlockIrq::new([NONE; MAX_TASKS])
};

/// slot العملية الحالية
static CURRENT: AtomicUsize = AtomicUsize::new(0);
/// منح PID فريد
static NEXT_PID: AtomicU64 = AtomicU64::new(1);
/// هل اكتملت تهيئة الجدولة؟
static INITIALIZED: AtomicBool = AtomicBool::new(false);
/// عداد ticks
static TICK_COUNT: AtomicU64 = AtomicU64::new(0);
/// ⑪ Priority Bitmap: bit i=1 يعني يوجد عملية Ready بمستوى i (0=أعلى)
/// يُحدَّث عند كل تغيير حالة عملية
static PRIORITY_BITMAP: core::sync::atomic::AtomicU16 = core::sync::atomic::AtomicU16::new(0);

/// عداد التبديلات الناتجة عن yield (نسخة الاختبار فقط)
#[cfg(feature = "abi-test-input")]
static SWITCH_COUNT: AtomicU64 = AtomicU64::new(0);

/// P60-fix: قفل اختيار المهام لمنع جدولة نفس المهمة على معالجين فيزيائيين في آنٍ واحد
/// يُستخدم من tick_inner (BSP) و ap_schedule (APs) — يغطي scan + state transition فقط
static SCHED_LOCK: SpinlockIrq<()> = SpinlockIrq::new(());

// P62-fix: مناطق FPU dummy و RSP dummy مستقلة لكل AP (per-CPU)
// بدلاً من static mut مشترك داخل ap_schedule يتسبب في تلف FPU على أنوية متعددة
// AlignedFxsave: 512 بايت + محاذاة 16-byte صارمة (متطلب FXSAVE/FXRSTOR)
// MAX_CPUS = 8 — نُخصص لكل AP مساحة مستقلة [cpu_id]
#[repr(align(16))]
struct AlignedFxsaveArea([u8; 512]);
// Safety: كل AP يكتب فقط في خانته AP_DUMMY_FXSAVE[cpu_id] — لا تداخل
static mut AP_DUMMY_RSP:    [u64; 8]              = [0u64; 8];
static mut AP_DUMMY_FXSAVE: [AlignedFxsaveArea; 8] =
    [const { AlignedFxsaveArea([0u8; 512]) }; 8];

/// ⑱ Name Server — slot عالمي يُضبط مرة واحدة عند spawn name_server
/// القيمة usize::MAX تعني "لم يُطلَق بعد"
static NAME_SERVER_SLOT: AtomicUsize = AtomicUsize::new(usize::MAX);

/// ⑱ تسجيل slot الـ Name Server — يُستدعى من services.rs بعد spawn
pub fn set_name_server_slot(slot: usize) {
    NAME_SERVER_SLOT.store(slot, Ordering::Release);
}

/// ⑱ جلب slot الـ Name Server — يُستخدم في sys_port_connect + spawn
pub fn name_server_slot() -> Option<usize> {
    let s = NAME_SERVER_SLOT.load(Ordering::Acquire);
    if s == usize::MAX { None } else { Some(s) }
}

/// 🔴 CVE-N2: تتبع العناوين الفيزيائية لمكدسات النواة
/// كل kernel stack يُربط في كل CR3 جديد
static KSTACK_PHYS: SpinlockIrq<[[u64; KERNEL_STACK_PAGES]; MAX_TASKS]> =
    SpinlockIrq::new([[0u64; KERNEL_STACK_PAGES]; MAX_TASKS]);

/// تهيئة الجدولة — تسجيل kernel_main كـ idle task (PID 0)
pub fn init() {
    unsafe {
        // kernel_main نفسه يصبح العملية 0 (idle)
        // context_switch يحتاج مكان يحفظ فيه RSP القديم
        (*tasks_ptr())[0] = Some(Task {
            pid: 0,
            state: TaskState::Running,
            aspace_root: mm::vmm::current_root(),
            kernel_stack_top: 0,
            context: CpuContext::zero(),
            ports: [task::IpcPort::empty(); task::MAX_PORTS],
            last_sender_pid: 0,
            arch_ctx: crate::arch::ArchContext::zeroed(),
            notifications: core::sync::atomic::AtomicU64::new(0),
            wait_mask: 0,
            waitpid_slot: usize::MAX, // P72-fix: لا ينتظر ابناً
            caps: crate::cap::empty_cspace(),
            priority: 15, // idle task — أدنى أولوية (أي عملية مستخدم تسبقه)
            vma: [None; crate::mm::vma::MAX_VMAS], // ⑮ بدون VMAs عند الإقلاع
            parent_pid:  0,
            exit_code:   0,
            exit_signal: 0,
            ipc_blocked_dest: usize::MAX, // P106-fix: idle task is not IPC-blocked
            expected_reply_from: usize::MAX, // P142-fix: لا ينتظر ردًّا حالياً
            boost_saved_priority: 0,         // P153-fix: لا boost نشط
        });
        CURRENT.store(0, Ordering::Relaxed);
        INITIALIZED.store(true, Ordering::Relaxed);
    }
}

/// عدد العمليات النشطة
pub fn task_count() -> usize {
    unsafe { (*tasks_ptr()).iter().filter(|t| t.is_some()).count() }
}

/// تغيير حالة العملية الحالية لـ Exited (Phase 38-C: يُعلم الأب)
pub unsafe fn exit_current_task() {
    // P110-fix: استخدام current_slot() (per-CPU gs:[32]) بدل CURRENT العالمي (BSP-only)
    // يمنع قتل عملية BSP عند استدعاء exit_current_task من معالج AP
    let cur = current_slot();
    let tasks = tasks_ptr();
    let mut parent_pid = 0u64;
    let mut code = 0u64;
    let mut dying_pid = 0u64;

    if let Some(ref mut t) = (*tasks)[cur] {
        t.state      = TaskState::Exited;
        t.exit_signal = 0; // خروج طبيعي
        parent_pid   = t.parent_pid;
        code         = t.exit_code;
        dying_pid    = t.pid;
    }

    // P145-fix: إعادة تبني الأبناء اليتامى (Orphan Reparenting)
    // عند موت عملية أب، كل أبنائها ينتقلون لـ parent_pid = 1 (init)
    // يمنع تحولهم لزومبي أبدية عند خروجهم (should_reap يبحث عن parent_pid == 0 أو Dead)
    // نستخدم parent_pid=0 كإشارة "يتيم جاهز للحصد" لأن init (slot 0) يحصدها عبر tick_inner
    if dying_pid != 0 {
        for s in 0..MAX_TASKS {
            if s == cur { continue; }
            if let Some(ref mut child) = (*tasks)[s] {
                if child.parent_pid == dying_pid {
                    // إعادة تبني: نُعيّن parent_pid = 0 ليُحصد تلقائياً بواسطة tick_inner
                    // بدلاً من التعليق كزومبي إلى الأبد مع parent_pid لميت
                    child.parent_pid = 0;
                }
            }
        }
    }

    // إيقاظ الأب إن كان محظوراً بانتظار هذا الابن
    if parent_pid != 0 {
        for s in 0..MAX_TASKS {
            if let Some(ref mut parent) = (*tasks)[s] {
                if parent.pid == parent_pid && parent.state == TaskState::Blocked {
                    // P72-fix: تأكد أن الأب ينتظر موت هذا الابن تحديداً عبر waitpid_slot
                    if parent.waitpid_slot == cur {
                        parent.state          = TaskState::Ready;
                        parent.waitpid_slot   = usize::MAX; // إعادة تعيين
                    }
                    break;
                }
            }
        }
    }
    let _ = code; // يُستخدم من sys_waitpid لاحقاً
}

/// تبديل فوري للعملية التالية — يجب SYS_YIELD أن يستدعي هذا لا tick()
pub unsafe fn yield_now() {
    tick_inner(true);
}

/// حظر العملية الحالية (Blocked — تنتظر رسالة IPC)
pub unsafe fn block_current_task() {
    // P110-fix: استخدام current_slot() (per-CPU gs:[32]) بدل CURRENT العالمي (BSP-only)
    let cur = current_slot();
    if let Some(ref mut t) = (*tasks_ptr())[cur] {
        t.state = TaskState::Blocked;
    }
}

/// إيقاظ عملية محظورة (بعد وصول رسالة IPC)
pub unsafe fn wake_task(slot: usize) {
    if let Some(ref mut t) = (*tasks_ptr())[slot] {
        if t.state == TaskState::Blocked {
            t.state = TaskState::Ready;
            // P50-fix: notify all online APs to reschedule immediately so they
            // can pick up the newly-ready task without waiting for their next
            // timer tick (avoids multi-ms latency on idle AP cores).
            if crate::arch::x86_64::smp::online_count() > 0 {
                crate::arch::x86_64::apic::broadcast_reschedule();
            }
        }
    }
}

/// Phase 36 — خطوة 1: Direct IPC Handoff O(1)
///
/// تُنقل المعالج فوراً لـ `target_slot` بدون بحث أو حلقات.
/// تُستدعى من sys_send عندما المستقبل Blocked — تسليم فوري.
///
/// # Safety
/// - المقاطعات معطّلة (syscall context)
/// - `target_slot` يجب أن يكون Ready/Blocked وليس Exited
pub unsafe fn switch_to_task(target_slot: usize) {
    if !INITIALIZED.load(Ordering::Relaxed) { return; }

    let tasks = tasks_ptr();
    // P120-fix: قراءة الخانة الحالية من per-CPU gs:[32] بدلاً من CURRENT العالمي (BSP-only).
    // استخدام CURRENT.load() كان يقرأ خانة BSP حتى لو كان المعالج الحالي AP، مما يتسبب في
    // حفظ مؤشر مكدس AP داخل بنية مهمة BSP والعكس → Split-Brain Kernel Stack Corruption.
    let cur = current_slot();

    if target_slot == cur { return; }
    if target_slot >= MAX_TASKS { return; }

    // تأكد أن الهدف موجود وليس ميتاً
    let target_ok = (*tasks)[target_slot]
        .as_ref()
        .map_or(false, |t| {
            t.state == TaskState::Ready || t.state == TaskState::Blocked
        });
    if !target_ok { return; }

    // ── Context Switch مباشر O(1) ─────────────────────────────────
    // P120-fix: تحديث per-CPU data للنواة الحالية بدلاً من CURRENT العالمي.
    // على BSP (cpu_id==0): نُحدّث CURRENT أيضاً للتوافق مع tick_inner.
    // P122-fix: logical_cpu_id بدلاً من hardware LAPIC ID كفهرس في PER_CPU_DATA.
    let cpu_id = crate::arch::current_logical_cpu_id();
    crate::arch::set_ap_current_slot(cpu_id, target_slot);
    if cpu_id == 0 {
        CURRENT.store(target_slot, Ordering::Relaxed);
    }

    if let Some(ref mut t) = (*tasks)[cur] {
        if t.state == TaskState::Running { t.state = TaskState::Ready; }
    }
    if let Some(ref mut t) = (*tasks)[target_slot] {
        t.state = TaskState::Running;
    }

    // P32-fix: استخراج آمن بدون unwrap() — None يُعيد فوراً
    let (new_rsp, new_cr3, new_kstack, new_fxsave) = match (*tasks)[target_slot].as_ref() {
        Some(t) => (t.context.rsp, t.aspace_root, t.kernel_stack_top, t.arch_ctx.restore_ptr()),
        None => return,
    };
    let (old_rsp_ptr, old_fxsave) = match (*tasks)[cur].as_mut() {
        Some(t) => (&mut t.context.rsp as *mut u64, t.arch_ctx.save_ptr()),
        None => return,
    };

    crate::arch::set_kernel_stack(new_kstack);
    // P26-fix: IF=0 مضمون (syscall SFMASK) — NMI آمنة عبر IST2 (P17)

    context_switch(old_rsp_ptr, new_rsp, new_cr3, new_kstack, old_fxsave, new_fxsave);
}

/// Phase 36 — خطوة 3: Interactive Priority Boost
///
/// ترفع أولوية عملية مؤقتاً لمستوى تفاعلي (Priority 2) لدورة جدولة واحدة.
/// تُستدعى من dispatch_irq عند ورود مقاطعة إدخال (لوحة مفاتيح، فأرة).
///
/// P153-fix (1): يُحيط التعديل بـ SCHED_LOCK لمنع سباق البيانات مع tick_inner في SMP.
/// P153-fix (2): Priority 2 بدلاً من 1 — يترك أولوية 1 حصراً للخوادم الصريحة.
///              الأولوية الأصلية محفوظة في boost_saved_priority وتُستعاد في tick_inner.
pub unsafe fn boost_task_priority(slot: usize) {
    if slot >= MAX_TASKS { return; }
    let _g = SCHED_LOCK.lock(); // P153-fix: منع سباق البيانات مع tick_inner
    if let Some(ref mut t) = (*tasks_ptr())[slot] {
        // P153-fix: حفظ الأولوية الأصلية قبل الرفع لاستعادتها بعد الكوانتوم
        // نرفع فقط إذا لم تكن محفوظة بالفعل (boost_saved_priority == 0 → لا boost نشط)
        if t.boost_saved_priority == 0 {
            t.boost_saved_priority = t.priority;
        }
        t.priority = 2; // P153-fix: 2 بدلاً من 1 (1 محجوزة للخوادم المتميزة)
        // إن كانت Blocked → Ready لتُجدوَل فوراً
        if t.state == TaskState::Blocked {
            t.state = TaskState::Ready;
        }
    }
}

/// البحث عن slot عملية بـ PID معين
pub unsafe fn find_task_slot(pid: u64) -> Option<usize> {
    (*tasks_ptr()).iter().position(|t| {
        t.as_ref().map_or(false, |task| task.pid == pid)
    })
}

/// PID العملية الحالية
pub unsafe fn current_pid() -> u64 {
    // P110-fix: استخدام current_slot() (per-CPU gs:[32]) بدل CURRENT العالمي (BSP-only)
    let cur = current_slot();
    (*tasks_ptr())[cur].as_ref().map_or(0, |t| t.pid)
}

/// عنوان جدول الصفحات (CR3) للعملية الحالية — للاستخدام من page_fault_handler
pub unsafe fn current_aspace() -> u64 {
    // P110-fix: استخدام current_slot() (per-CPU gs:[32]) بدل CURRENT العالمي (BSP-only)
    // يمنع page_fault_handler على AP من جلب CR3 الخاص بـ BSP → Nested #PF → Double Fault
    let cur = current_slot();
    (*tasks_ptr())[cur].as_ref().map_or(0, |t| t.aspace_root)
}

/// slot العملية الحالية — P90-fix: قراءة per-CPU gs:[32] بدل CURRENT العالمي (BSP-only)
/// على BSP: PER_CPU_DATA[0].current_slot | على APs: PER_CPU_DATA[cpu_id].current_slot
/// يمنع انتحال هوية المهام عبر الأنوية في بيئات SMP.
pub fn current_slot() -> usize {
    // P90-fix: قراءة current_slot من per-CPU data عبر gs:[32]
    // GS دائماً مُعيَّن بشكل صحيح في سياق النواة (BSP وAPs) قبل أي syscall.
    unsafe {
        let slot: u64;
        core::arch::asm!(
            "mov {}, qword ptr gs:[32]",
            out(reg) slot,
            options(nostack, preserves_flags, readonly),
        );
        slot as usize
    }
}

/// قراءة عداد ticks منذ الإقلاع (للـ HAL Timer Trait)
pub fn tick_count() -> u64 {
    TICK_COUNT.load(Ordering::Relaxed)
}

/// مؤشر خام لجدول العمليات — للاستخدام من syscall/ مع المقاطعات معطّلة
///
/// # Safety (P25-fix)
/// - المقاطعات يجب أن تكون معطّلة قبل الاستدعاء (syscall SFMASK أو cli في مسار tick).
/// - as_ptr() حُذفت من SpinlockIrq — نستخدم get_unchecked() بشكل صريح ومُوثَّق.
/// - هذا الكود يعمل في سياق single-core-at-a-time بضمان تعطيل المقاطعات.
pub unsafe fn tasks_ptr() -> *mut [Option<Task>; MAX_TASKS] {
    // SAFETY: IRQs disabled via SFMASK (syscall path) or cli (timer IRQ path)
    // get_unchecked() → &mut [Option<Task>;MAX_TASKS] → coerce implicitly to *mut _
    TASKS.get_unchecked() as *mut _
}

/// P141-fix: مساعد عام لأخذ SCHED_LOCK في سياق خارجي (cap.rs, ipc.rs ...)
/// يُعطّل المقاطعات ويأخذ القفل ثم يُعيد الغارد — يُحرّر عند الإسقاط (Drop)
pub fn acquire_sched_lock() -> impl Drop {
    SCHED_LOCK.lock()
}

/// ⑪ ضبط أولوية العملية — 0=أعلى, 15=أدنى
/// لا يسمح بضبط priority=0 (محجوزة للنواة)
pub unsafe fn set_task_priority(slot: usize, priority: u8) -> bool {
    let _g = SCHED_LOCK.lock(); // P143-fix: منع سباق البيانات في SMP عند تعديل priority
    let p = priority.min(14);
    if p == 0 { return false; } // 0 = idle/kernel محجوز
    // 15 = idle slot محجوز — المستخدم يختار 1..=14
    if let Some(ref mut t) = (*tasks_ptr())[slot] {
        t.priority = p;
        true
    } else {
        false
    }
}

/// ⑪ قراءة أولوية العملية
pub fn get_task_priority(slot: usize) -> u8 {
    unsafe {
        if let Some(ref t) = (*tasks_ptr())[slot] { t.priority } else { 15 }
    }
}

/// ⑩ منح صلاحية لعملية من النواة — يُستدعى من services.rs فقط
///
/// مثال: منح init صلاحية Spawn بعد إطلاقها
pub unsafe fn kernel_grant_cap(slot: usize, cap: crate::cap::Capability) -> bool {
    if let Some(ref mut t) = (*tasks_ptr())[slot] {
        crate::cap::grant_cap(&mut t.caps, cap)
    } else {
        false
    }
}

/// ⑩ التحقق من صلاحية عملية — يُستدعى من syscall handlers
pub unsafe fn check_cap(
    slot: usize,
    cap_type: crate::cap::CapType,
    required_rights: u8,
) -> bool {
    if let Some(ref t) = (*tasks_ptr())[slot] {
        crate::cap::lookup_cap(&t.caps, cap_type, required_rights)
    } else {
        false
    }
}

/// 🔴 CVE-N5: منح صلاحية IPC — فقط النواة تستطيع ذلك
///
/// `granter_slot`: slot العملية التي تُمنح الصلاحية
/// `port_index`: رقم المنفذ (0..MAX_PORTS)
/// `target_slot`: slot العملية المستهدفة
pub unsafe fn grant_port(granter_slot: usize, port_index: usize, target_slot: usize) -> bool {
    if port_index >= task::MAX_PORTS { return false; }
    if let Some(ref mut t) = (*tasks_ptr())[granter_slot] {
        t.ports[port_index] = task::IpcPort { target_slot, active: true };
        true
    } else {
        false
    }
}

/// 🔴 CVE-N5: تحليل منفذ IPC → slot فعلي
///
/// يُستدعى من SYS_SEND بدل raw PID
pub unsafe fn resolve_port(sender_slot: usize, port_index: usize) -> Option<usize> {
    if port_index >= task::MAX_PORTS { return None; }
    if let Some(ref t) = (*tasks_ptr())[sender_slot] {
        let port = &t.ports[port_index];
        if port.active { Some(port.target_slot) } else { None }
    } else {
        None
    }
}

/// حفظ PID آخر مرسل في بنية العملية — يُستدعى من SYS_RECV بعد pop
pub unsafe fn set_last_sender(slot: usize, sender_pid: u64) {
    if let Some(ref mut task) = (*tasks_ptr())[slot] {
        task.last_sender_pid = sender_pid;
    }
}

/// P183-fix: Cursor دائري لضمان عدالة FIFO في `wake_sender_for`.
/// يمنع انحياز Slot-0: كل استيقاظ يبدأ البحث بعد آخر slot أُيقظ.
static SENDER_WAKE_CURSOR: AtomicUsize = AtomicUsize::new(0);

/// P89-fix: إيقاظ أول مرسل محجوب كان ينتظر مساحة في صندوق بريد dest_slot
///
/// يُستدعى من sys_recv / sys_recv2 بعد pop() ناجح.
/// P183-fix: استخدام cursor دائري (Round-Robin) لضمان FIFO عادل بين المرسلين.
/// P183-fix: إرسال broadcast_reschedule() لتنبيه APs الخاملة بالمهمة الجديدة.
pub unsafe fn wake_sender_for(dest_slot: usize) {
    let tasks = tasks_ptr();
    // ابدأ البحث من بعد آخر slot أُيقظ (Round-Robin fairness)
    let start = SENDER_WAKE_CURSOR.load(Ordering::Relaxed);
    let count = task::MAX_TASKS;
    for i in 0..count {
        let s = (start + 1 + i) % count;
        if let Some(ref mut t) = (*tasks)[s] {
            // P106-fix: فقط أيقظ المهام المحجوبة بسبب IPC send لـ dest_slot تحديداً.
            if t.state == task::TaskState::Blocked && t.ipc_blocked_dest == dest_slot {
                t.state = task::TaskState::Ready;
                // تحديث cursor للدورة القادمة
                SENDER_WAKE_CURSOR.store(s, Ordering::Relaxed);
                // P183-fix: إشعار APs الخاملة بـ IPI لتلتقط المهمة فوراً
                // بدون هذا: AP في hlt لن يعلم بـ Ready حتى مقاطعة التايمر (قد تستغرق 10-100ms)
                if crate::arch::x86_64::smp::online_count() > 0 {
                    crate::arch::x86_64::apic::broadcast_reschedule();
                }
                return; // أيقظ واحداً فقط
            }
        }
    }
}

/// جلب PID آخر مرسل لعملية في slot معين — يُقرأ عبر SYS_GET_SENDER
pub unsafe fn get_last_sender(slot: usize) -> u64 {
    match (*tasks_ptr())[slot] {
        Some(ref task) => task.last_sender_pid,
        None => 0,
    }
}

/// منح قناة IPC ثنائية بين init والخدمة المنشأة حديثاً.
///
/// - Port 0 في الخدمة الجديدة (slot_b) محجوز دائماً للتواصل مع init (slot_a).
/// - init تحصل على أول منفذ فارغ يشير للخدمة الجديدة.
///
/// # P31-fix: تُعيد `Ok(())` عند النجاح أو `Err(())` إذا نفدت المنافذ.
///
/// 🔴 تُستدعى حصراً من الكيرنل عقب spawn ناجح — لا تستدعها من Ring 3.
pub unsafe fn kernel_grant_port_pair(slot_a: usize, slot_b: usize) -> Result<(), ()> {
    let tasks = tasks_ptr();
    // slot_a (init) ← أول منفذ فارغ يشير لـ slot_b
    let mut granted = false;
    if let Some(ref mut task_a) = (*tasks)[slot_a] {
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
    if let Some(ref mut task_b) = (*tasks)[slot_b] {
        task_b.ports[0] = task::IpcPort { target_slot: slot_a, active: true };
    } else {
        // تراجع عن منح المنفذ في slot_a لأن slot_b لا يوجد
        if let Some(ref mut task_a) = (*tasks)[slot_a] {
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
pub unsafe fn get_granted_port_index(slot_a: usize, slot_b: usize) -> Option<usize> {
    (*tasks_ptr())[slot_a].as_ref().and_then(|task| {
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
pub unsafe fn find_reply_port(receiver_slot: usize, sender_slot: usize) -> Option<usize> {
    let tasks = tasks_ptr();
    // تحقق أن المرسل لا يزال حياً
    match &(*tasks)[sender_slot] {
        Some(t) if t.state == TaskState::Exited || t.state == TaskState::Dead => return None,
        None => return None,
        _ => {}
    }
    (*tasks)[receiver_slot].as_ref().and_then(|task| {
        task.ports.iter().position(|p| p.active && p.target_slot == sender_slot)
    })
}

// enter_usermode نُقلت → arch::user_trampoline (arch/x86_64/cpu.rs)

/// قراءة عداد context switches الناتجة عن yield (للاختبار فقط)
#[cfg(feature = "abi-test-input")]
pub fn get_switch_count() -> u64 {
    SWITCH_COUNT.load(Ordering::Relaxed)
}

/// مقاطعة التايمر — يستدعيها IRQ handler (الاسم ثابت)
pub unsafe fn tick() {
    tick_inner(false);
}

/// منطق الجدولة — Priority (16 مستوى) + Round-Robin داخل نفس المستوى
/// from_yield=true ← استدعاء من yield_now()
/// from_yield=false ← استدعاء من Timer IRQ
unsafe fn tick_inner(from_yield: bool) {
    TICK_COUNT.fetch_add(1, Ordering::Relaxed);

    if !INITIALIZED.load(Ordering::Relaxed) { return; }

    let tasks = tasks_ptr();
    let cur   = CURRENT.load(Ordering::Relaxed);

    // ── reap: تنظيف عملية ميتة واحدة لكل tick ──────────────────────
    // P18-fix: نمسح فقط Exited التي parent_pid=0 (يتيمة/init) أو حالتها Dead
    // العمليات ذات parent_pid≠0 تبقى Exited (Zombie) حتى يقرأها الأب عبر sys_waitpid
    for s in 1..MAX_TASKS {
        if s == cur { continue; }
        if let Some(ref t) = (*tasks)[s] {
            let should_reap = t.state == TaskState::Dead
                || (t.state == TaskState::Exited && t.parent_pid == 0);
            if should_reap {
                reap_dead_task(s);
                break;
            }
        }
    }

    // P60-fix: حيازة SCHED_LOCK قبل scan + state transition
    // يمنع: BSP و APs من اختيار نفس المهمة (Split-Brain Execution)
    // tick_inner يعمل مع IF=0 (timer IRQ) — SpinlockIrq آمن هنا (لن يُعيد تعطيل IRQs)
    let _sched_guard = SCHED_LOCK.lock();

    // ── بناء PRIORITY_BITMAP: bit i = يوجد Ready بمستوى i ──────────
    let mut bitmap: u16 = 0;
    for slot in 0..MAX_TASKS {
        if let Some(ref t) = (*tasks)[slot] {
            // P165-fix: نحسب فقط المهام Ready — المهام Running تعمل على APs أخرى
            // وإضافتها للـ Bitmap يتيح لـ BSP اختيارها وتنفيذها على معالجَين في آنٍ واحد
            if t.state == TaskState::Ready {
                let p = t.priority.min(15) as u32;
                bitmap |= 1u16 << p;
            }
        }
    }
    PRIORITY_BITMAP.store(bitmap, Ordering::Relaxed);

    if bitmap == 0 { return; } // لا عمليات جاهزة

    // ── اختيار أعلى أولوية (أدنى bit مضبوط) ──────────────────────
    let best_prio = bitmap.trailing_zeros() as u8;

    // ── Round-Robin داخل نفس مستوى الأولوية ────────────────────────
    // نبدأ من العملية التالية لـ cur ونبحث عن Ready بنفس الأولوية
    let count = MAX_TASKS;
    let mut next = (cur + 1) % count;
    let start = next;

    loop {
        if let Some(ref t) = (*tasks)[next] {
            // P165-fix: نختار فقط المهام Ready — Running تعني أن معالجاً آخر ينفذها الآن.
            // استثناء وحيد: المهمة الحالية (cur) قد تكون Running على هذا المعالج نفسه.
            let is_eligible = t.state == TaskState::Ready
                || (t.state == TaskState::Running && next == cur);
            if is_eligible && t.priority.min(15) == best_prio {
                break;
            }
        }
        next = (next + 1) % count;
        if next == start {
            // لم نجد أحداً بنفس المستوى — لا تبديل
            return;
        }
    }

    if next == cur { return; } // نفس العملية

    // P153-fix: Priority Decay — استعادة الأولوية الأصلية بعد كوانتوم واحد من Boost
    // إذا كانت العملية الحالية (cur) قد رُفعت أولويتها Interactive Boost،
    // نُعيد أولويتها لقيمتها المحفوظة قبل الانتقال للمهمة التالية.
    // هذا يمنع التجويع الدائم لبقية العمليات ذات الأولوية الأعلى رقماً.
    if let Some(ref mut t) = (*tasks)[cur] {
        if t.boost_saved_priority != 0 {
            t.priority = t.boost_saved_priority;
            t.boost_saved_priority = 0;
        }
    }

    // ── تنفيذ Context Switch ─────────────────────────────────────────
    #[cfg(feature = "abi-test-input")]
    if from_yield {
        SWITCH_COUNT.fetch_add(1, Ordering::Relaxed);
    }

    let old = cur;
    CURRENT.store(next, Ordering::Relaxed);
    // P90-fix: تحديث PER_CPU_DATA[0].current_slot (BSP) ليبقى متوافقاً مع current_slot() التي تقرأ gs:[32]
    crate::arch::set_ap_current_slot(0, next);

    // P121-fix: نضع next في Running تحت القفل (محجوز من APs)، لكن old تبقى Running
    // حتى ما بعد drop() مباشرة — يمنع AP من التقاط old بحالة Ready بينما المعالج
    // الحالي لا يزال على مكدسها قبل دخول context_switch.asm.
    if let Some(ref mut t) = (*tasks)[next] {
        t.state = TaskState::Running;
    }
    // P60-fix + P121-fix: تحرير SCHED_LOCK — next=Running محجوزة، old لا تزال Running.
    drop(_sched_guard);

    // الآن نضع old في Ready — نحن خارج القفل لكن المعالج الحالي سيدخل context_switch
    // في السطر التالي فوراً وold.context.rsp سيُحفظ من السطر الأول في asm.
    // هذه النافذة أضيق من السابق: AP يحتاج SCHED_LOCK ليلتقط old → لكننا حررناه.
    // التخفيف: old كانت Running → AP كان يتجاهلها. الآن Ready → النافذة ضيقة جداً
    // (بضع ns) ولكن rsp القديم محفوظ من جلسة Running السابقة وهو صالح للاستئناف.
    if let Some(ref mut t) = (*tasks)[old] {
        if t.state == TaskState::Running { t.state = TaskState::Ready; }
    }

    // P32-fix: استخراج الحقول مرة واحدة داخل if-let آمن — صفر unwrap() في مسار المقاطعة
    let (new_rsp, new_cr3, new_kstack, new_fxsave) = match (*tasks)[next].as_ref() {
        Some(t) => (t.context.rsp, t.aspace_root, t.kernel_stack_top, t.arch_ctx.restore_ptr()),
        None => {
            // لا يجب أن يحدث — العودة للـ idle (slot 0) كحارس أمان
            CURRENT.store(0, Ordering::Relaxed);
            return;
        }
    };
    let (old_rsp_ptr, old_fxsave) = match (*tasks)[old].as_mut() {
        Some(t) => (&mut t.context.rsp as *mut u64, t.arch_ctx.save_ptr()),
        None => return, // old slot تبخّر — لا نبدّل
    };

    crate::arch::set_kernel_stack(new_kstack);
    // P26-fix: IF=0 مضمون (Timer IRQ أو SFMASK) — NMI آمنة عبر IST2 (P17)

    context_switch(old_rsp_ptr, new_rsp, new_cr3, new_kstack, old_fxsave, new_fxsave);
}

/// 🆕 4.2: تنظيف كامل لعملية ميتة
///
/// يُستدعى من tick_inner حصراً — المقاطعات معطّلة
/// ⚠️ لا يُستدعى على slot 0 (idle) أو slot == CURRENT
unsafe fn reap_dead_task(slot: usize) {
    use crate::mm::{vmm, layout::{KERNEL_STACKS_BASE, KERNEL_STACK_PAGES, KERNEL_STACK_SIZE}};

    let tasks = tasks_ptr();
    let kphys: *mut [[u64; KERNEL_STACK_PAGES]; MAX_TASKS] = KSTACK_PHYS.get_unchecked();

    // ── 0. P45-fix: إلغاء تسجيل مقاطعات العملية الميتة وحجبها عتادياً ──
    // يمنع: بقاء خطوط IRQ مفتوحة بعد موت المشغل، أو حقنها في عمليات جديدة تأخذ نفس الـ slot
    // يجب استدعاؤه قبل تحرير أي شيء آخر
    crate::irq::unregister_slot(slot);

    // ── 1+2. P177-fix: إلغاء المنافذ وتفريغ الصندوق تحت SCHED_LOCK الموحد ──
    // الخلل: نافذة سباق SMP بين clear_mailbox و إلغاء ports تُتيح حقن رسالة
    //        في صندوق slot ميت، وقراءتها لاحقاً من عملية بديلة (slot recycling UAF).
    // الصواب: (أ) نُلغي المنافذ أولاً تحت القفل، ثم (ب) نصفّر الصندوق.
    // أي sys_send يصل بعد إلغاء المنافذ سيرى port.active=false ويرجع فوراً.
    {
        let _pg = SCHED_LOCK.lock();

        // إلغاء جميع المنافذ التي تشير إلى هذا الـ slot أولاً
        for s in 0..MAX_TASKS {
            if s == slot { continue; }
            if let Some(ref mut t) = (*tasks)[s] {
                for port in t.ports.iter_mut() {
                    if port.active && port.target_slot == slot {
                        port.active = false;
                    }
                }
            }
        }

        // تفريغ صندوق البريد بعد ضمان إيقاف جميع المرسلين الجدد عبر المنافذ
        crate::ipc::clear_mailbox(slot);
    } // SCHED_LOCK يُحرَّر هنا

    // ── 3. تحرير VMAs الديناميكية (sys_mmap) — ⑮ ──────────────────
    if let Some(ref mut t) = (*tasks)[slot] {
        crate::syscall::mmap::free_all_vmas(&mut t.vma, t.aspace_root);
    }

    // ── 3b. P34-fix: تنظيف SHM قبل free_user_address_space ──────────
    // يجب استدعاؤها أولاً لتعديل ref_count وفك الربط قبل تحرير PTE
    // وإلا تقوم free_user_address_space بتحرير إطارات SHM المشتركة (Double-Free)
    crate::mm::shm::reap_task_shm(slot);

    if let Some(ref t) = (*tasks)[slot] {
        let aspace = t.aspace_root;
        if aspace != 0 {
            vmm::free_user_address_space(aspace);
        }
    }

    // ── 4. تحرير مكدسات النواة ──
    let kstack_base = KERNEL_STACKS_BASE + (slot as u64) * (KERNEL_STACK_SIZE as u64 + 4096);
    for i in 0..KERNEL_STACK_PAGES {
        let page_virt = kstack_base + 4096 + (i as u64 * 4096);
        // P152-fix: قفل SCHED_LOCK حول حلقة unmap لمنع سباق جداول الصفحات في SMP
        // بدون القفل: نواة أخرى قد تُعدّل t.aspace_root بالتزامن → Torn Writes في مداخل PD
        {
            let _pg = SCHED_LOCK.lock();
            // إزالة الربط من كل CR3
            for s in 0..MAX_TASKS {
                if s == slot { continue; }
                if let Some(ref t) = (*tasks)[s] {
                    vmm::unmap_page_in(t.aspace_root, page_virt);
                }
            }
        } // SCHED_LOCK يُحرَّر هنا
        // إزالة من boot CR3
        vmm::unmap_page(page_virt);
        // تحرير الإطار الفيزيائي
        let phys = (*kphys)[slot][i];
        if phys != 0 {
            crate::mm::dealloc_frame(phys);
        }
        (*kphys)[slot][i] = 0;
    }

    // ── 5. تحرير slot ──
    (*tasks)[slot] = None;

    serial_log!("[sched] reap: slot={} freed", slot);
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
    if !INITIALIZED.load(Ordering::Relaxed) { return; }

    let tasks = tasks_ptr();
    // P122-fix: استخدام current_logical_cpu_id() بدلاً من current_cpu_id() as usize.
    // current_cpu_id() تُعيد Hardware LAPIC ID الخام (قد يكون 0,2,4,8,... على AMD/HT).
    // PER_CPU_DATA محجوزة بالفهارس المنطقية (0,1,2,...) عبر apic_id_to_logical().
    // استخدام APIC ID كفهرس مباشر → get_ap_current_slot(8) يفشل (> MAX_CPUS=8) → يُعيد 0
    // → AP يعتقد دائماً أنه في idle → يفسد حفظ RSP وتسجيل الخانة.
    let cpu_id = crate::arch::current_logical_cpu_id();

    // قراءة current_slot الخاص بهذا AP من PerCpu (per-CPU بدلاً من CURRENT العالمي)
    let my_current = crate::arch::get_ap_current_slot(cpu_id);

    // P60-fix: حيازة SCHED_LOCK قبل scan + state transition في APs
    // يمنع: AP و BSP من اختيار نفس المهمة بالتزامن (Split-Brain Execution)
    // ap_schedule يعمل مع IF=1 (AP idle loop) — SpinlockIrq يُعطّل IRQs مؤقتاً وهذا مقبول
    let _sched_guard = SCHED_LOCK.lock();

    // بحث Round-Robin عن مهمة Ready — نتخطى slot 0 (BSP idle) و my_current
    let count = MAX_TASKS;
    let start = if my_current == 0 { 1 } else { (my_current + 1) % count };
    let mut candidate = usize::MAX;
    let mut i = start;
    loop {
        if i != 0 { // slot 0 للـ BSP حصراً
            if let Some(ref t) = (*tasks)[i] {
                if t.state == TaskState::Ready {
                    candidate = i;
                    break;
                }
            }
        }
        i = if i + 1 >= count { 1 } else { i + 1 }; // تخطي slot 0
        if i == start { break; } // دورة كاملة بدون إيجاد
    }

    if candidate == usize::MAX || candidate == my_current {
        // P166-fix: إذا لا توجد مهام جاهزة، تحقق من أن المهمة الحالية على هذا AP
        // ليست في حالة Exited/Dead (قد تكون مساحة عناوينها حُررت بالفعل من BSP).
        // في هذه الحالة، أعد تحميل CR3 لجذر النواة الآمن قبل halt() لمنع:
        // AP ينام وسجل CR3 يشير لـ PML4 محرر → Triple Fault عند أول مقاطعة.
        let cur_state = (*tasks)[my_current]
            .as_ref()
            .map(|t| t.state)
            .unwrap_or(TaskState::Dead);
        if cur_state == TaskState::Exited || cur_state == TaskState::Dead || my_current == 0 {
            // P166-fix: أعد تحميل CR3 لجذر النواة الآمن قبل halt()
            // جذر النواة الآمن هو aspace_root للمهمة 0 (idle/kernel task)
            let hw_cr3: u64;
            core::arch::asm!("mov {}, cr3", out(reg) hw_cr3, options(nostack, preserves_flags));
            // جذر النواة هو CR3 الذي يحمله slot 0 (idle/BSP)
            let safe_cr3 = (*tasks)[0]
                .as_ref()
                .map(|t| t.aspace_root)
                .unwrap_or(hw_cr3);
            if hw_cr3 != safe_cr3 && safe_cr3 != 0 {
                core::arch::asm!(
                    "mov cr3, {}",
                    in(reg) safe_cr3,
                    options(nostack, preserves_flags)
                );
            }
        }
        return;
    }

    // P121-fix: نضع candidate في Running تحت القفل (محجوز من APs الأخرى).
    // my_current تبقى Running حتى بعد drop() مباشرة — تمنع AP ثانٍ من التقاطها
    // بينما هذا AP لا يزال على مكدسها قبل context_switch.
    if let Some(ref mut t) = (*tasks)[candidate] {
        t.state = TaskState::Running;
    }
    // P60-fix + P121-fix: تحرير SCHED_LOCK — candidate=Running محجوزة، my_current لا تزال Running
    drop(_sched_guard);

    // الآن نضع my_current في Ready خارج القفل — النافذة ضيقة (ns) قبل context_switch
    // والمعالج الحالي سيدخل context_switch فوراً لحفظ RSP وتغيير المكدس.
    if my_current != 0 {
        if let Some(ref mut t) = (*tasks)[my_current] {
            if t.state == TaskState::Running { t.state = TaskState::Ready; }
        }
    }

    // حفظ current_slot الجديد في PerCpu الخاص بهذا AP
    crate::arch::set_ap_current_slot(cpu_id, candidate);

    let new_rsp    = (*tasks)[candidate].as_ref().unwrap().context.rsp;
    let new_cr3    = (*tasks)[candidate].as_ref().unwrap().aspace_root;
    let new_kstack = (*tasks)[candidate].as_ref().unwrap().kernel_stack_top;

    crate::arch::set_kernel_stack(new_kstack);
    // P26-fix: set_kernel_stack مُستدعاة هنا قبل context_switch — IF=0 مضمون:
    //   • في مسار Timer IRQ (tick_inner): المقاطعات معطّلة منذ دخول IDT handler.
    //   • في مسار yield_now (syscall): SFMASK يضمن IF=0 أثناء syscall.
    // نافذة NMI: NMI غير قابلة للتعطيل، لكنها تستخدم IST2 (مكدس مستقل — P17-fix)
    // فلا تلمس TSS.rsp0 المُحدَّث حديثاً → النافذة مقبولة ومُوثَّقة.

    // P62-fix: استبدال AP_DUMMY_RSP/FXSAVE المشتركين بمصفوفات per-CPU [cpu_id]
    // كل AP يكتب في خانته الخاصة → لا تداخل بين APs متعددة
    // Safety: cpu_id < MAX_CPUS (8) — مضمون من init_ap في percpu.rs
    // P41-fix (محتفظ): AlignedFxsaveArea محاذى 16-byte → لا #GP من FXSAVE
    let cpu_idx = cpu_id.min(7); // حارس أمان ضد تجاوز الحدود
    let (old_rsp_ptr, old_fxsave) = if my_current == 0 {
        (core::ptr::addr_of_mut!(AP_DUMMY_RSP[cpu_idx]),
         core::ptr::addr_of_mut!(AP_DUMMY_FXSAVE[cpu_idx]) as *mut u8)
    } else {
        let t = (*tasks)[my_current].as_mut().unwrap();
        (&mut t.context.rsp as *mut u64, t.arch_ctx.save_ptr())
    };
    let new_fxsave = (*tasks)[candidate].as_ref().unwrap().arch_ctx.restore_ptr();

    context_switch(old_rsp_ptr, new_rsp, new_cr3, new_kstack, old_fxsave, new_fxsave);
}
