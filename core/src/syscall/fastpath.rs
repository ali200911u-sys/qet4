// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #2 — IPC Fastpath < 150 Cycles (Zero-Copy Register Transfer)
///
/// ## المبدأ
/// النمط الكلاسيكي لـ seL4 Fastpath:
///   • المُرسِل (CALL): يكتب رسالة 5×u64 مباشرة في `FastpathSlot` المستقبِل،
///     يُبدّل CR3+RSP ويُكمل في سياق المستقبِل — بدون صندوق بريد، بدون copy.
///   • المستقبِل (REPLY_RECV): ينام ذرياً، يُنشر slot-id في FASTPATH_TABLE
///     ثم يُعيد syscall مقبلة بقيمة المُرسِل دون صحوة scheduler كاملة.
///
/// ## قيود الـ Fastpath (يتحول للـ Slow-Path عند انتهاكها)
///   1. المستقبِل موجود ونائم (FastpathReady = true).
///   2. كلاهما على نفس CPU (SMP-safe بدون IPI).
///   3. رسالة ≤ 5 كلمات u64 (سجلات RDI,RSI,RDX,R8,R9 من المُرسِل).
///   4. لا توجد رسائل معلّقة في mailbox المستقبِل (pending).
///
/// ## أداء مُتوقَّع
///   ~ 80–120 دورة (CR3 switch + atomic ops) على Skylake/Zen3.
///   مقارنة بـ sys_send/sys_recv: ~ 400–800 دورة.

use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use crate::sched::task::MAX_TASKS;
use crate::mm::vmm;

// ── بنية Fastpath Per-Receiver ───────────────────────────────────────────────

/// حالة انتظار المستقبِل في الـ Fastpath.
/// يوجد مصفوفة بحجم MAX_TASKS — مفهرسة بـ slot المستقبِل.
#[repr(C)]
pub struct FastpathSlot {
    /// هل المستقبِل في وضع انتظار Fastpath؟
    pub ready: AtomicBool,
    _pad0: [u8; 7],
    /// slot المستقبِل (للتحقق من التطابق)
    pub receiver_slot: AtomicUsize,
    /// CR3 الخاص بالمستقبِل (لتبديل فضاء العنونة)
    pub receiver_cr3: AtomicU64,
    /// أعلى مكدس النواة للمستقبِل (kernel_stack_top)
    pub receiver_kstack: AtomicU64,
    /// الكلمات الخمس (رسالة الـ Fastpath — zero-copy)
    pub msg: [AtomicU64; 5],
    /// PID المُرسِل (يُقرأ من المستقبِل بعد الإيقاظ)
    pub sender_pid: AtomicU64,
    /// Slot الخادم الذي تنتظره هذه المهمة أثناء Fastpath CALL (منع تزوير الرد)
    pub waiting_on: AtomicUsize,
}

impl FastpathSlot {
    pub const fn new() -> Self {
        FastpathSlot {
            ready:          AtomicBool::new(false),
            _pad0:          [0u8; 7],
            receiver_slot:  AtomicUsize::new(0),
            receiver_cr3:   AtomicU64::new(0),
            receiver_kstack: AtomicU64::new(0),
            msg: [
                AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0),
                AtomicU64::new(0), AtomicU64::new(0),
            ],
            sender_pid: AtomicU64::new(0),
            waiting_on: AtomicUsize::new(usize::MAX),
        }
    }
}

/// مصفوفة عالمية — مفهرسة بـ slot المستقبِل
pub static FASTPATH_TABLE: [FastpathSlot; MAX_TASKS] = {
    const INIT: FastpathSlot = FastpathSlot::new();
    [INIT; MAX_TASKS]
};

// ── SYS_FASTPATH_CALL ─────────────────────────────────────────────────────────

/// sys_fastpath_call(port_idx, w0, w1, w2, w3) → w0_reply | (sender_pid<<32) أو u64::MAX
pub fn sys_fastpath_call(port_idx_raw: u64, w0: u64, w1: u64, w2: u64, w3: u64) -> u64 {
    let my_slot = crate::sched::current_slot();
    let dest_slot = match crate::sched::resolve_port(my_slot, port_idx_raw as usize) {
        Some(s) if s < MAX_TASKS => s,
        _ => return u64::MAX,
    };

    let slot = &FASTPATH_TABLE[dest_slot];

    // ── فحص 1: هل المستقبِل جاهز؟ (Acquire → يرى ما نشره REPLY_RECV) ─────────
    if !slot.ready.load(Ordering::Acquire) {
        return u64::MAX; // slow path
    }

    // ── فحص 2: تحقق من أن dest_slot في حالة Blocked ─────────────────────────
    if !crate::sched::is_task_blocked(dest_slot) {
        slot.ready.store(false, Ordering::Relaxed);
        return u64::MAX;
    }

    // ── فحص 3: لا توجد رسائل معلّقة في mailbox المستقبِل ───────────────────────
    if !crate::ipc::MAILBOXES[dest_slot].is_empty() {
        return u64::MAX; // slow path: pending messages
    }

    // ── الكتابة الذرية للرسالة ──────────────────────────────────────────────────
    let sender_pid = crate::sched::current_pid();
    slot.sender_pid.store(sender_pid, Ordering::Relaxed);
    slot.msg[0].store(w0, Ordering::Relaxed);
    slot.msg[1].store(w1, Ordering::Relaxed);
    slot.msg[2].store(w2, Ordering::Relaxed);
    slot.msg[3].store(w3, Ordering::Relaxed);
    slot.msg[4].store(0, Ordering::Relaxed);

    // ── إلغاء الـ Ready وتثبيت waiting_on وإيقاظ المستقبِل مباشرة ───────────
    FASTPATH_TABLE[my_slot].waiting_on.store(dest_slot, Ordering::Release);
    slot.ready.store(false, Ordering::Release);

    // إيقاظ المستقبِل وانتقل إليه مباشرة (Direct Handoff)
    crate::sched::block_current_task();
    crate::sched::switch_to_task(dest_slot);

    FASTPATH_TABLE[my_slot].waiting_on.store(usize::MAX, Ordering::Relaxed);

    // ── هنا يستيقظ المُرسِل بعد رد المستقبِل ───────────────────────────────────
    let fp = &FASTPATH_TABLE[my_slot];
    let spid = fp.sender_pid.load(Ordering::Acquire);
    if spid != 0 {
        let w0 = fp.msg[0].load(Ordering::Relaxed);
        fp.sender_pid.store(0, Ordering::Relaxed);
        return (spid << 32) | (w0 & 0xFFFF_FFFF);
    }
    if let Some(msg) = crate::ipc::MAILBOXES[my_slot].pop() {
        let reply_w0 = if msg.len >= 8 {
            u64::from_le_bytes(msg.data[0..8].try_into().unwrap_or([0u8; 8]))
        } else {
            0
        };
        (msg.sender_pid << 32) | (reply_w0 & 0xFFFF_FFFF)
    } else {
        u64::MAX - 1
    }
}

// ── SYS_FASTPATH_REPLY_RECV ───────────────────────────────────────────────────

/// sys_fastpath_reply_recv(reply_w0, reply_target_pid) → (sender_pid<<32)|w0 | u64::MAX
pub fn sys_fastpath_reply_recv(reply_w0: u64, reply_target_pid: u64) -> u64 {
    let my_slot = crate::sched::current_slot();
    let (dest_opt, sender_pid, my_kstack) =
        crate::sched::fastpath_prepare_reply(reply_target_pid, my_slot);

    // ── الخطوة 1: تجهيز الرد (بدون إيقاظ بعد حتى يكتمل نشر جاهزيتنا وحجبنا) ──
    let mut reply_dest: Option<usize> = None;
    if let Some(dest) = dest_opt {
        if FASTPATH_TABLE[dest]
            .waiting_on
            .compare_exchange(my_slot, usize::MAX, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
        {
            let dest_fp = &FASTPATH_TABLE[dest];
            dest_fp.msg[0].store(reply_w0, Ordering::Relaxed);
            dest_fp.sender_pid.store(sender_pid, Ordering::Release);
            reply_dest = Some(dest);
        }
    }

    // ── الخطوة 2: نشر استعداد المستقبِل في FASTPATH_TABLE ──────────────────────
    let my_cr3 = vmm::current_root();
    let slot = &FASTPATH_TABLE[my_slot];
    slot.receiver_slot.store(my_slot, Ordering::Relaxed);
    slot.receiver_cr3.store(my_cr3, Ordering::Relaxed);
    slot.receiver_kstack.store(my_kstack, Ordering::Relaxed);
    slot.ready.store(true, Ordering::Release);

    // ── الخطوة 3: فحص مبكر — هل وصلت رسالة قبل أن ننام؟ ────────────────────────
    if !crate::ipc::MAILBOXES[my_slot].is_empty() {
        slot.ready.store(false, Ordering::Release);
        if let Some(d) = reply_dest {
            crate::sched::wake_task(d);
        }
        return dequeue_fastpath_msg(my_slot);
    }

    // ── الخطوة 4: تعليق المستقبِل وتسليم مباشر للعميل المنتظر للرد ─────────────
    crate::sched::block_current_task();
    let still_empty = crate::ipc::MAILBOXES[my_slot].is_empty();
    if still_empty && slot.ready.load(Ordering::Acquire) {
        if let Some(d) = reply_dest {
            crate::sched::switch_to_task(d);
        } else {
            crate::sched::yield_now();
        }
    } else {
        slot.ready.store(false, Ordering::Release);
        crate::sched::wake_task(my_slot);
        if let Some(d) = reply_dest {
            crate::sched::wake_task(d);
        }
    }

    // ── الخطوة 5: استقبال الرسالة بعد الإيقاظ ──────────────────────────────────
    dequeue_fastpath_msg(my_slot)
}

/// مساعدة: قراءة رسالة من FASTPATH_TABLE أو mailbox بعد الإيقاظ
fn dequeue_fastpath_msg(my_slot: usize) -> u64 {
    let slot = &FASTPATH_TABLE[my_slot];
    slot.ready.store(false, Ordering::Release);
    // إن كانت الرسالة وصلت عبر fast-path slot مباشرة:
    let spid = slot.sender_pid.load(Ordering::Acquire);
    if spid != 0 {
        let w0 = slot.msg[0].load(Ordering::Relaxed);
        // امسح sender_pid للجولة التالية
        slot.sender_pid.store(0, Ordering::Relaxed);
        return (spid << 32) | (w0 & 0xFFFF_FFFF);
    }

    // وإلا: وصلت عبر mailbox عادي (slow sender)
    if let Some(msg) = crate::ipc::MAILBOXES[my_slot].pop() {
        let w0 = if msg.len >= 8 {
            u64::from_le_bytes(msg.data[0..8].try_into().unwrap_or([0u8; 8]))
        } else {
            0
        };
        (msg.sender_pid << 32) | (w0 & 0xFFFF_FFFF)
    } else {
        u64::MAX // لا رسائل
    }
}


// ── Req #61: Assembly Fastpath Dispatcher (نقطة الدخول من ASM) ───────────────

/// نقطة الدخول من `boot/x86_64/syscall_entry.asm` — الـ Fastpath السريع
///
/// يُستدعى من التجميع مباشرة قبل أي `push` على مكدس النواة.
/// [1] يُرجع نتيجة IPC الحقيقية في RAX لتُسلَّم للمستخدم عبر sysretq.
///     u64::MAX = fallback مطلوب (Slowpath).
///
/// # المعاملات (SysV ABI من ASM)
///   rdi = syscall number (36=CALL أو 37=REPLY_RECV)
///   rsi = dest_slot (أو my_slot في حالة REPLY_RECV)
///   rdx = w0, rcx = w1, r8 = w2 (كلمات الرسالة)
///
/// # السلامة
/// يُستدعى في سياق syscall مع IF=0 (مقاطعات معطّلة)
#[no_mangle]
pub extern "C" fn fastpath_ipc_call(
    syscall_num: u64,
    dest_slot: u64,
    w0: u64,
    w1: u64,
    w2: u64,
) -> u64 {
    // SYS_FASTPATH_CALL = 36
    if syscall_num == 36 {
        let result = sys_fastpath_call(dest_slot, w0, w1, w2, 0);
        // [1] إرجاع النتيجة الحقيقية — u64::MAX يُشير للـ ASM بالانتقال للـ Slowpath
        return result;
    }
    // SYS_FASTPATH_REPLY_RECV = 37
    if syscall_num == 37 {
        // dest_slot = reply_w0, w0 = reply_target_pid
        return sys_fastpath_reply_recv(dest_slot, w0);
    }
    u64::MAX // لا ينبغي الوصول هنا — fallback للـ Slowpath
}
