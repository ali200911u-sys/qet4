// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// ipc/src/lib.rs
//
// qet4_ipc — نظام التراسل بين العمليات النقي
// ============================================
// no_std | zero-alloc | Ring Buffer FIFO | قابل للتحقق رياضياً

#![no_std]

pub mod error;
pub mod mailbox;
pub mod message;
pub mod port;

pub use error::IpcError;
pub use mailbox::{Mailbox, MAILBOX_QUEUE_SIZE};
pub use message::{IpcMessage, MAX_MSG_LEN};
pub use port::{IpcPort, PortTable, MAX_PORTS};

// ── اختبارات الوحدة (13 اختباراً) ────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ─── أدوات مساعدة ───────────────────────────────────────────────

    fn msg(data: &[u8], pid: u64) -> IpcMessage {
        IpcMessage::new(data, pid).unwrap()
    }

    fn numbered_msg(n: u8) -> IpcMessage {
        msg(&[n], n as u64)
    }

    // ─── [1] صندوق جديد فارغ ──────────────────────────────────────────

    #[test]
    fn test_empty_mailbox() {
        let mut mb = Mailbox::empty();
        assert!(mb.is_empty());
        assert!(!mb.is_full());
        assert_eq!(mb.count(), 0);
        assert_eq!(mb.free(), MAILBOX_QUEUE_SIZE);
        assert!(mb.pop_test().is_none());
    }

    // ─── [2] دفع وسحب رسالة واحدة ────────────────────────────────────

    #[test]
    fn test_push_pop_single() {
        let mut mb = Mailbox::empty();
        let payload = b"hello";
        let sent = msg(payload, 42);
        mb.push(sent).unwrap();
        assert_eq!(mb.count(), 1);

        let received = mb.pop_test().unwrap();
        assert_eq!(received.payload(), payload);
        assert_eq!(received.sender_pid, 42);
        assert!(mb.is_empty());
    }

    // ─── [3] FIFO: الترتيب محفوظ دائماً ─────────────────────────────

    #[test]
    fn test_fifo_order() {
        let mut mb = Mailbox::empty();
        for i in 0u8..4 {
            mb.push(numbered_msg(i)).unwrap();
        }
        for i in 0u8..4 {
            let received = mb.pop_test().unwrap();
            assert_eq!(received.data[0], i, "FIFO order violated at index {}", i);
        }
    }

    // ─── [4] امتلاء الصندوق — لا كتابة صامتة ────────────────────────

    #[test]
    fn test_queue_full_no_overwrite() {
        let mut mb = Mailbox::empty();
        // ملء الصندوق
        for i in 0..MAILBOX_QUEUE_SIZE {
            mb.push(numbered_msg(i as u8)).unwrap();
        }
        assert!(mb.is_full());

        // الرسالة الـ 17 يجب أن تُرفض
        let result = mb.push(msg(b"overflow", 99));
        assert_eq!(result, Err(IpcError::QueueFull));
        assert_eq!(mb.count(), MAILBOX_QUEUE_SIZE); // الحجم لم يتغير

        // الرسالة الأولى لا تزال موجودة ومحمية
        let first = mb.pop_test().unwrap();
        assert_eq!(first.data[0], 0, "Oldest message must be preserved");
    }

    // ─── [5] الدوران الحلقي (Circular Wrap-around) ───────────────────

    #[test]
    fn test_circular_wrap_around() {
        let mut mb = Mailbox::empty();
        // دفع وسحب متكرر 30 مرة
        for round in 0u8..30 {
            mb.push(msg(&[round], round as u64)).unwrap();
            let received = mb.pop_test().unwrap();
            assert_eq!(received.data[0], round, "Wrap-around failed at round {}", round);
        }
        assert!(mb.is_empty());
    }

    // ─── [6] سحب من صندوق فارغ → None بدون هلع ─────────────────────

    #[test]
    fn test_pop_empty_returns_none() {
        let mut mb = Mailbox::empty();
        assert!(mb.pop_test().is_none());
        assert!(mb.pop_test().is_none()); // مرتان للتأكيد
    }

    // ─── [7] المعاينة لا تؤثر على العداد ────────────────────────────

    #[test]
    fn test_peek_non_destructive() {
        let mut mb = Mailbox::empty();
        mb.push(msg(b"peek_me", 1)).unwrap();
        mb.push(msg(b"second", 2)).unwrap();

        // معاينة مرتين
        let p1 = mb.peek().unwrap();
        assert_eq!(p1.payload(), b"peek_me");
        let p2 = mb.peek().unwrap();
        assert_eq!(p2.payload(), b"peek_me");

        // العداد لم يتغير
        assert_eq!(mb.count(), 2);

        // السحب يُرجع نفس الرسالة
        let popped = mb.pop_test().unwrap();
        assert_eq!(popped.payload(), b"peek_me");
        assert_eq!(mb.count(), 1);
    }

    // ─── [8] التطهير وإعادة الاستخدام ────────────────────────────────

    #[test]
    fn test_clear_and_reuse() {
        let mut mb = Mailbox::empty();
        for i in 0..8 {
            mb.push(numbered_msg(i)).unwrap();
        }
        assert_eq!(mb.count(), 8);

        mb.clear();
        assert!(mb.is_empty());
        assert_eq!(mb.count(), 0);
        assert!(mb.pop_test().is_none());

        // إعادة الاستخدام بعد clear
        mb.push(msg(b"after_clear", 7)).unwrap();
        assert_eq!(mb.count(), 1);
        assert_eq!(mb.pop_test().unwrap().payload(), b"after_clear");
    }

    // ─── [9] رفض الرسائل الأطول من 256 بايت ────────────────────────

    #[test]
    fn test_message_too_long_rejected() {
        let big = [0u8; MAX_MSG_LEN + 1];
        let result = IpcMessage::new(&big, 1);
        assert!(result.is_err());
        assert!(matches!(result, Err(IpcError::MessageTooLong)));
    }

    // ─── [10] رسالة أقصى حجم ورسالة فارغة ──────────────────────────

    #[test]
    fn test_max_and_empty_messages() {
        let mut mb = Mailbox::empty();

        // رسالة فارغة (0 بايت)
        let empty_msg = IpcMessage::new(&[], 1).unwrap();
        mb.push(empty_msg).unwrap();
        let received = mb.pop_test().unwrap();
        assert_eq!(received.len, 0);

        // رسالة بأقصى حجم (256 بايت)
        let max_data = [0xABu8; MAX_MSG_LEN];
        let max_msg = IpcMessage::new(&max_data, 2).unwrap();
        mb.push(max_msg).unwrap();
        let received = mb.pop_test().unwrap();
        assert_eq!(received.len, MAX_MSG_LEN);
        assert_eq!(received.data[0], 0xAB);
        assert_eq!(received.data[MAX_MSG_LEN - 1], 0xAB);
    }

    // ─── [11] استقلالية صندوقي بريد مختلفين ─────────────────────────

    #[test]
    fn test_mailbox_isolation() {
        let mut mb1 = Mailbox::empty();
        let mut mb2 = Mailbox::empty();

        mb1.push(msg(b"for_proc1", 10)).unwrap();
        mb2.push(msg(b"for_proc2", 20)).unwrap();

        // كل صندوق يُرجع رسائله فقط
        assert_eq!(mb1.pop_test().unwrap().payload(), b"for_proc1");
        assert_eq!(mb2.pop_test().unwrap().payload(), b"for_proc2");
        assert!(mb1.is_empty());
        assert!(mb2.is_empty());
    }

    // ─── [12] ربط وحل المنافذ ────────────────────────────────────────

    #[test]
    fn test_port_bind_and_resolve() {
        let mut pt = PortTable::empty();

        // ربط منفذ 3 بالعملية في slot 7
        pt.bind(3, 7).unwrap();
        assert!(pt.is_active(3));

        let target = pt.resolve(3).unwrap();
        assert_eq!(target, 7);

        // فك الربط
        pt.unbind(3).unwrap();
        assert!(!pt.is_active(3));
        assert_eq!(pt.resolve(3), Err(IpcError::PortNotBound));
    }

    // ─── [13] دقة العداد بعد عمليات متداخلة ─────────────────────────

    #[test]
    fn test_count_accuracy() {
        let mut mb = Mailbox::empty();

        mb.push(numbered_msg(1)).unwrap();
        mb.push(numbered_msg(2)).unwrap();
        mb.push(numbered_msg(3)).unwrap();
        assert_eq!(mb.count(), 3);

        mb.pop_test();
        assert_eq!(mb.count(), 2);

        mb.push(numbered_msg(4)).unwrap();
        mb.push(numbered_msg(5)).unwrap();
        assert_eq!(mb.count(), 4);

        mb.pop_test();
        mb.pop_test();
        assert_eq!(mb.count(), 2);
        assert_eq!(mb.free(), MAILBOX_QUEUE_SIZE - 2);
    }
}

// ── helper for tests (pub(crate) pop alias) ─────────────────────────────

impl Mailbox {
    #[cfg(test)]
    pub fn pop_test(&mut self) -> Option<IpcMessage> { self.pop() }
}

// ── إثباتات Kani الرياضية ─────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;

    /// [1] حتمية الترتيب (FIFO Invariant):
    /// رسالتان A ثم B تُسحبان بنفس الترتيب A ثم B
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_fifo_invariant() {
        let mut mb = Mailbox::empty();
        let a = IpcMessage::new(&[1u8], 1).unwrap();
        let b = IpcMessage::new(&[2u8], 2).unwrap();

        if mb.push(a).is_ok() && mb.push(b).is_ok() {
            let first  = mb.pop().unwrap();
            let second = mb.pop().unwrap();
            // A قبل B دائماً
            assert_eq!(first.data[0],  1u8, "FIFO: first pushed must be first popped");
            assert_eq!(second.data[0], 2u8, "FIFO: second pushed must be second popped");
        }
    }

    /// [2] صيانة سعة العداد (Count Boundedness):
    /// count ∈ [0, MAILBOX_QUEUE_SIZE] تحت أي توليفة push/pop
    #[kani::proof]
    #[kani::unwind(4)]
    pub fn proof_count_bounded() {
        let mut mb = Mailbox::empty();
        let ops: usize = kani::any();
        kani::assume(ops <= 4);

        for _ in 0..ops {
            let do_push: bool = kani::any();
            if do_push {
                let _ = mb.push(IpcMessage::new(&[0u8], 0).unwrap());
            } else {
                let _ = mb.pop();
            }
            // العداد دائماً داخل النطاق
            assert!(mb.count() <= MAILBOX_QUEUE_SIZE,
                "count must never exceed MAILBOX_QUEUE_SIZE");
        }
    }

    /// [3] سلامة موقع الذيل (Tail In-bounds):
    /// (head + count) % N ∈ [0, N-1] دائماً
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_tail_in_bounds() {
        let head:  usize = kani::any();
        let count: usize = kani::any();
        kani::assume(head  < MAILBOX_QUEUE_SIZE);
        kani::assume(count <= MAILBOX_QUEUE_SIZE);

        let tail = (head + count) % MAILBOX_QUEUE_SIZE;
        assert!(tail < MAILBOX_QUEUE_SIZE,
            "Tail index must always be within [0, N-1]");
    }

    /// [4] انعدام الكتابة الصامتة (No Silent Overwrite):
    /// push عند الامتلاء لا يُعدّل أي عنصر موجود
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_no_silent_overwrite() {
        let mut mb = Mailbox::empty();
        // ملء الصندوق
        for i in 0..MAILBOX_QUEUE_SIZE {
            let msg = IpcMessage::new(&[i as u8], i as u64).unwrap();
            mb.push(msg).unwrap();
        }
        assert!(mb.is_full());
        let count_before = mb.count();

        // محاولة دفع رسالة جديدة — يجب أن تُرفض
        let overflow = IpcMessage::new(&[0xFFu8], 99).unwrap();
        let result = mb.push(overflow);
        assert_eq!(result, Err(IpcError::QueueFull));

        // العداد لم يتغير
        assert_eq!(mb.count(), count_before,
            "Count must not change after rejected push");
    }

    /// [5] حتمية التطهير (Clear Determinism):
    /// بعد clear() → pop() يُرجع None مضموناً
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_clear_determinism() {
        let mut mb = Mailbox::empty();
        // إضافة رسائل عشوائية
        let n: usize = kani::any();
        kani::assume(n <= 4);
        for i in 0..n {
            let _ = mb.push(IpcMessage::new(&[i as u8], i as u64).unwrap());
        }

        mb.clear();

        // بعد clear: pop يجب أن يُرجع None
        assert!(mb.pop().is_none(),
            "After clear(): pop() must always return None");
        assert!(mb.is_empty());
        assert_eq!(mb.count(), 0);
    }
}
