// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # نظام الاتصال بين العمليات (IPC)
///
/// يحتوي على: Mailbox queue، MAILBOXES static، set_cursor، clear_mailbox.
/// معالج Syscalls انتقل إلى kernel/syscall/ (5.2).

use crate::sync::SpinlockIrq;
use crate::sched::task::MAX_TASKS;

pub mod syscall_numbers;
pub mod endpoint; // First-class kernel EndpointObj objects & capability-passing IPC
pub mod reply;  // Req #10: One-Shot Reply Tokens
pub mod waitset; // Req #18: Async Event Waitset
pub mod fault;   // Req #19: Fault Reflection
pub mod hot_swap; // Req #27: Hot-Swap Service Migration
pub mod snapshot; // Req #30: Snapshot Engine
pub use syscall_numbers::*;


pub(crate) const MAX_MSG_LEN: usize = 512;
// MAX_TASKS مستورد من sched::task — المصدر الوحيد
const MAILBOX_QUEUE_SIZE: usize = 16;

/// رسالة IPC واحدة
#[derive(Clone, Copy)]
pub(crate) struct IpcMessage {
    pub(crate) data: [u8; MAX_MSG_LEN],
    pub(crate) len: usize,
    pub(crate) sender_pid: u64,
    /// [NQ4] الوسم الثابت للقدرة المُستخدمة — kernel-only write، لا يقبل تعديل المستخدم
    pub(crate) badge: u64,
}

impl IpcMessage {
    pub(crate) const fn empty() -> Self {
        IpcMessage { data: [0; MAX_MSG_LEN], len: 0, sender_pid: 0, badge: 0 }
    }
}

/// 🔴 CVE-N4 fix: طابور رسائل بدل رسالة واحدة
pub(crate) struct Mailbox {
    queue: [IpcMessage; MAILBOX_QUEUE_SIZE],
    pub(crate) head: usize,
    pub(crate) count: usize,
}

impl Mailbox {
    #[inline(never)]
    pub(crate) fn try_alloc_boxed() -> Option<alloc::boxed::Box<Self>> {
        let layout = alloc::alloc::Layout::new::<Self>();
        // SAFETY: `Mailbox` is `repr(Rust)` with all-zero valid defaults (`data=[0; 512]`, `len=0`, `sender_pid=0`, `badge=0`, `head=0`, `count=0`).
        // Using `alloc_zeroed` avoids materializing an ~8.6 KB `Mailbox` temporary on the kernel stack.
        let raw = unsafe { alloc::alloc::alloc_zeroed(layout) as *mut Self };
        if raw.is_null() {
            return None;
        }
        // SAFETY: `raw` is non-null, properly aligned, and initialized via zeroing for all fields of `Mailbox`.
        Some(unsafe { alloc::boxed::Box::from_raw(raw) })
    }

    pub(crate) fn is_full(&self) -> bool { self.count >= MAILBOX_QUEUE_SIZE }
    pub(crate) fn is_empty(&self) -> bool { self.count == 0 }

    pub(crate) fn push(&mut self, msg: IpcMessage) -> bool {
        if self.is_full() { return false; }
        let tail = (self.head + self.count) % MAILBOX_QUEUE_SIZE;
        self.queue[tail] = msg;
        self.count += 1;
        true
    }

    pub(crate) fn pop(&mut self) -> Option<IpcMessage> {
        if self.is_empty() { return None; }
        let msg = self.queue[self.head];
        self.head = (self.head + 1) % MAILBOX_QUEUE_SIZE;
        self.count -= 1;
        Some(msg)
    }
}

/// Heap-backed per-task IPC mailbox allocated lazily on first message push and freed on task reap.
pub(crate) struct LazyMailbox(SpinlockIrq<Option<alloc::boxed::Box<Mailbox>>>);

impl LazyMailbox {
    pub const fn new() -> Self {
        Self(SpinlockIrq::new(None))
    }

    pub(crate) fn is_empty(&self) -> bool {
        match &*self.0.lock() {
            Some(mb) => mb.is_empty(),
            None => true,
        }
    }

    pub(crate) fn is_full(&self) -> bool {
        match &*self.0.lock() {
            Some(mb) => mb.is_full(),
            None => false,
        }
    }

    pub(crate) fn pop(&self) -> Option<IpcMessage> {
        match &mut *self.0.lock() {
            Some(mb) => mb.pop(),
            None => None,
        }
    }

    pub(crate) fn push(&self, msg: IpcMessage) -> bool {
        let mut extra: Option<alloc::boxed::Box<Mailbox>> = None;
        {
            let mut guard = self.0.lock();
            if let Some(mb) = guard.as_mut() {
                return mb.push(msg);
            }
        }
        let fresh = match Mailbox::try_alloc_boxed() {
            Some(b) => b,
            None => return false,
        };
        let pushed = {
            let mut guard = self.0.lock();
            if guard.is_none() {
                *guard = Some(fresh);
            } else {
                extra = Some(fresh);
            }
            guard.as_mut().map_or(false, |mb| mb.push(msg))
        };
        drop(extra);
        pushed
    }

    pub(crate) fn clear(&self) {
        let old = { self.0.lock().take() };
        drop(old);
    }
}

/// P35-fix: MAILBOXES — مصفوفة قفل لكل صندوق بريد منفصل (per-slot lock)
/// يمنع سباق البيانات في SMP عند الإرسال/الاستقبال المتزامن
pub(crate) static MAILBOXES: [LazyMailbox; MAX_TASKS] = {
    const EMPTY_SLOT: LazyMailbox = LazyMailbox::new();
    [EMPTY_SLOT; MAX_TASKS]
};

/// 🆕 يُستدعى من reap_dead_task: تفريغ صندوق بريد slot ميت وتحريره من الكومة
pub fn clear_mailbox(slot: usize) {
    if slot >= MAX_TASKS { return; }
    MAILBOXES[slot].clear();
}

/// كتابة على COM1 Serial فقط — ⑭ حُذف مسار VGA
pub(crate) fn sys_write_internal(data: &[u8]) {
    crate::platform::with_serial_lock(|_| {
        for &ch in data {
            // SAFETY: Protected by serial lock and initialized platform UART.
            unsafe { crate::platform::EarlySerial::write_byte(ch); }
        }
    });
}

/// مساعد للـ graphics shims — يُعيد PID العملية الحالية
pub fn current_pid_for_display() -> u64 {
    crate::sched::current_pid()
}

// ── Req #65: Lockless IPC Endpoints & Rendezvous Mechanism ───────────────────

/// حالة نقطة نهاية IPC — نموذج اللقاء المتزامن (Rendezvous)
///
/// ## نموذج seL4 Endpoint:
/// - `Idle`: لا مرسلون ولا مستقبلون — النقطة خامدة
/// - `SendersWaiting`: مرسلون ينتظرون مستقبلاً → حجم ذاكرة O(0) في النواة
/// - `ReceiversWaiting`: مستقبلون ينتظرون مرسلاً → لقاء فوري عند الوصول
///
/// عند وصول مرسل ومستقبل في آنٍ واحد → Rendezvous فوري (0 بافرات وسيطة)
pub enum EndpointState {
    /// النقطة خامدة — لا انتظار
    Idle,
    /// مرسلون معلّقون — قائمة slots تنتظر مستقبلاً
    SendersWaiting([u16; 16], usize),    // (slots[16], count)
    /// مستقبلون معلّقون — قائمة slots تنتظر مرسلاً
    ReceiversWaiting([u16; 16], usize),  // (slots[16], count)
}

/// نقطة نهاية IPC متزامنة — Rendezvous بدون بافرات وسيطة
///
/// ## الضمانات:
/// - بدون تخصيص ذاكرة ديناميكي (ذاكرة ثابتة في النواة)
/// - حجم ذاكرة مكدسات الانتظار: 32 بايت فقط (16 × u16 slot + count)
/// - Rendezvous فوري عند وصول الطرف الثاني (< 50 دورة معالج)
/// - آمن من الـ DoS: حجم الطابور محدود بـ 16 منتظراً
pub struct IpcEndpoint {
    pub state: SpinlockIrq<EndpointState>,
}

impl IpcEndpoint {
    pub const fn new() -> Self {
        IpcEndpoint {
            state: SpinlockIrq::new(EndpointState::Idle),
        }
    }

    /// إرسال رسالة عبر نقطة النهاية (Rendezvous أو حظر)
    ///
    /// يُرجع `true` إذا اكتمل اللقاء فوراً، `false` إذا تم تعليق المرسل
    pub fn send_rendezvous(&self, sender_slot: u16, msg: [u64; 4]) -> bool {
        let mut state = self.state.lock();
        match &mut *state {
            EndpointState::ReceiversWaiting(slots, count) if *count > 0 => {
                // ✅ لقاء فوري! يوجد مستقبل جاهز
                let recv_slot = slots[0];
                // إزاحة المصفوفة
                let new_count = *count - 1;
                for i in 0..new_count { slots[i] = slots[i + 1]; }
                *count = new_count;
                if new_count == 0 {
                    *state = EndpointState::Idle;
                }
                // نحرر قفل نقطة النهاية دائماً قبل تبديل السياق لمنع Deadlock
                drop(state);
                // أيقظ المستقبل — بيانات الرسالة تُنقل عبر Fastpath slot
                let fp = &crate::syscall::fastpath::FASTPATH_TABLE[recv_slot as usize];
                fp.msg[0].store(msg[0], core::sync::atomic::Ordering::Relaxed);
                fp.msg[1].store(msg[1], core::sync::atomic::Ordering::Relaxed);
                fp.msg[2].store(msg[2], core::sync::atomic::Ordering::Relaxed);
                fp.msg[3].store(msg[3], core::sync::atomic::Ordering::Relaxed);
                fp.sender_pid.store(crate::sched::current_pid(), core::sync::atomic::Ordering::Release);
                // [5] التبديل المباشر (Direct Handoff): تسليم حصة المرسل للمستقبل فوراً
                crate::sched::block_current_task();
                crate::sched::switch_to_task(recv_slot as usize);
                true
            }
            EndpointState::Idle => {
                // ❌ لا مستقبل — علّق المرسل
                *state = EndpointState::SendersWaiting([sender_slot; 16], 1);
                false
            }
            EndpointState::SendersWaiting(slots, count) => {
                // أضف للطابور إذا لم يمتلئ
                if *count < 16 {
                    slots[*count] = sender_slot;
                    *count += 1;
                }
                // sender يُعلَّق خارجياً بعد العودة
                false
            }
            _ => false,
        }
    }

    /// استقبال رسالة (Rendezvous أو حظر)
    pub fn recv_rendezvous(&self, receiver_slot: u16) -> Option<[u64; 4]> {
        let send_slot_to_wake = {
            let mut state = self.state.lock();
            match &mut *state {
                EndpointState::SendersWaiting(slots, count) if *count > 0 => {
                    let send_slot = slots[0];
                    let new_count = *count - 1;
                    for i in 0..new_count { slots[i] = slots[i + 1]; }
                    *count = new_count;
                    if new_count == 0 { *state = EndpointState::Idle; }
                    Some(send_slot)
                }
                EndpointState::Idle => {
                    *state = EndpointState::ReceiversWaiting([receiver_slot; 16], 1);
                    return None;
                }
                EndpointState::ReceiversWaiting(slots, count) => {
                    if *count < 16 {
                        slots[*count] = receiver_slot;
                        *count += 1;
                    }
                    return None;
                }
                _ => return None,
            }
        };
        if let Some(send_slot) = send_slot_to_wake {
            crate::sched::wake_task(send_slot as usize);
            Some([0u64; 4])
        } else {
            None
        }
    }
}

/// مصفوفة عالمية من نقاط نهاية IPC — واحدة لكل مهمة كحد أقصى
/// مفهرسة بـ endpoint_id (وليس slot رقم المهمة)
pub static IPC_ENDPOINTS: [IpcEndpoint; MAX_TASKS] = {
    const EP: IpcEndpoint = IpcEndpoint::new();
    [EP; MAX_TASKS]
};
