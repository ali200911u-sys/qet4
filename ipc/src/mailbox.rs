// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// ipc/src/mailbox.rs
//
// Mailbox — طابور صندوق البريد الحلقي
// =====================================
// Circular Ring Buffer — FIFO — zero-alloc — 16 رسالة
//
// الخوارزمية:
//   tail = (head + count) % MAILBOX_QUEUE_SIZE
//   push → يضع في tail, count++
//   pop  → يقرأ من head, head = (head+1)%N, count--

use crate::error::IpcError;
use crate::message::IpcMessage;

/// سعة الصندوق الثابتة لكل عملية
pub const MAILBOX_QUEUE_SIZE: usize = 16;

/// صندوق بريد حلقي — FIFO صارم، بدون كتابة صامتة
pub struct Mailbox {
    queue: [IpcMessage; MAILBOX_QUEUE_SIZE],
    head:  usize,   // أقدم رسالة (التالية للسحب)
    count: usize,   // عدد الرسائل الحالية [0..16]
}

impl Mailbox {
    // ── البناء ────────────────────────────────────────────────────────

    /// صندوق فارغ — جاهز للاستخدام
    pub const fn empty() -> Self {
        Mailbox {
            queue: [IpcMessage::empty(); MAILBOX_QUEUE_SIZE],
            head:  0,
            count: 0,
        }
    }

    // ── الفحص ─────────────────────────────────────────────────────────

    pub fn is_empty(&self) -> bool { self.count == 0 }
    pub fn is_full(&self)  -> bool { self.count >= MAILBOX_QUEUE_SIZE }
    pub fn count(&self)    -> usize { self.count }
    pub fn free(&self)     -> usize { MAILBOX_QUEUE_SIZE - self.count }

    /// الذيل — موقع الرسالة الجديدة
    fn tail(&self) -> usize {
        (self.head + self.count) % MAILBOX_QUEUE_SIZE
    }

    // ── الدفع ─────────────────────────────────────────────────────────

    /// دفع رسالة إلى الطابور
    ///
    /// # الأخطاء
    /// - `QueueFull` إذا كان الصندوق ممتلئاً — **لا كتابة صامتة**
    pub fn push(&mut self, msg: IpcMessage) -> Result<(), IpcError> {
        if self.is_full() {
            return Err(IpcError::QueueFull);
        }
        let t = self.tail();
        self.queue[t] = msg;
        self.count += 1;
        Ok(())
    }

    // ── السحب ─────────────────────────────────────────────────────────

    /// سحب الرسالة الأقدم (FIFO)
    ///
    /// يُرجع `None` إذا كان الصندوق فارغاً
    pub fn pop(&mut self) -> Option<IpcMessage> {
        if self.is_empty() { return None; }
        let msg = self.queue[self.head];
        self.head = (self.head + 1) % MAILBOX_QUEUE_SIZE;
        self.count -= 1;
        Some(msg)
    }

    // ── المعاينة ──────────────────────────────────────────────────────

    /// معاينة الرسالة الأقدم دون إزالتها أو تغيير المؤشرات
    pub fn peek(&self) -> Option<&IpcMessage> {
        if self.is_empty() { return None; }
        Some(&self.queue[self.head])
    }

    // ── التطهير ───────────────────────────────────────────────────────

    /// تصفير الصندوق كاملاً — يُستدعى عند موت العملية
    ///
    /// بعد `clear()`: الاستدعاء التالي لـ `pop()` يُرجع `None` مضموناً
    pub fn clear(&mut self) {
        self.head  = 0;
        self.count = 0;
        // إعادة تهيئة الرسائل لمنع تسريب البيانات
        for slot in self.queue.iter_mut() {
            *slot = IpcMessage::empty();
        }
    }

    // ── الوصول للبيانات الداخلية (للإثباتات) ────────────────────────

    pub fn head(&self) -> usize { self.head }
}
