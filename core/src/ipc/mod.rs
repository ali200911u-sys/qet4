// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
/// # نظام الاتصال بين العمليات (IPC)
///
/// يحتوي على: Mailbox queue، MAILBOXES static، set_cursor، clear_mailbox.
/// معالج Syscalls انتقل إلى kernel/syscall/ (5.2).

use core::sync::atomic::{AtomicUsize, AtomicU64, Ordering};
use crate::sync::SpinlockIrq;
use crate::mm::vmm;
use crate::serial_log;
use crate::sched::task::MAX_TASKS;

/// PID الخادم المصرّح له بقراءة لوحة المفاتيح
/// MAX = غير مُعيَّن ← لا يطابق أي PID حقيقي (PIDs تبدأ من 1)
pub static INPUT_SERVER_PID: AtomicU64 = AtomicU64::new(u64::MAX);

/// 🔴 أمان: PID الخادم المصرّح له بالرسم على الـ Framebuffer
/// يُسجَّل في kernel_main بعد spawn display_server
pub static DISPLAY_SERVER_PID: AtomicU64 = AtomicU64::new(u64::MAX);

pub mod syscall_numbers;
pub use syscall_numbers::*;


pub(crate) const MAX_MSG_LEN: usize = 256;
// MAX_TASKS مستورد من sched::task — المصدر الوحيد
const MAILBOX_QUEUE_SIZE: usize = 16;

/// رسالة IPC واحدة
#[derive(Clone, Copy)]
pub(crate) struct IpcMessage {
    pub(crate) data: [u8; MAX_MSG_LEN],
    pub(crate) len: usize,
    pub(crate) sender_pid: u64,
}

impl IpcMessage {
    pub(crate) const fn empty() -> Self {
        IpcMessage { data: [0; MAX_MSG_LEN], len: 0, sender_pid: 0 }
    }
}

/// 🔴 CVE-N4 fix: طابور رسائل بدل رسالة واحدة
pub(crate) struct Mailbox {
    queue: [IpcMessage; MAILBOX_QUEUE_SIZE],
    pub(crate) head: usize,
    pub(crate) count: usize,
}

impl Mailbox {
    const fn empty() -> Self {
        Mailbox {
            queue: [IpcMessage::empty(); MAILBOX_QUEUE_SIZE],
            head: 0,
            count: 0,
        }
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

/// P35-fix: MAILBOXES — مصفوفة قفل لكل صندوق بريد منفصل (per-slot lock)
/// يمنع سباق البيانات في SMP عند الإرسال/الاستقبال المتزامن
pub(crate) static MAILBOXES: [SpinlockIrq<Mailbox>; MAX_TASKS] = {
    // SAFETY: const evaluation — SpinlockIrq::new و Mailbox::empty كلاهما const fn
    const EMPTY_SLOT: SpinlockIrq<Mailbox> = SpinlockIrq::new(Mailbox::empty());
    [EMPTY_SLOT; MAX_TASKS]
};


/// 🆕 يُستدعى من reap_dead_task: تفريغ صندوق بريد slot ميت
/// P35-fix: يستخدم القفل الصحيح بدلاً من bypass
pub fn clear_mailbox(slot: usize) {
    if slot >= MAX_TASKS { return; }
    let mut mb = MAILBOXES[slot].lock();
    mb.head = 0;
    mb.count = 0;
}

/// كتابة على COM1 Serial فقط — ⑭ حُذف مسار VGA
pub(crate) unsafe fn sys_write_internal(data: &[u8]) {
    for &ch in data {
        crate::arch::current::serial::Serial::write_byte(ch);
    }
}

/// مساعد للـ graphics shims — يُعيد PID العملية الحالية
pub unsafe fn current_pid_for_display() -> u64 {
    crate::sched::current_pid()
}
