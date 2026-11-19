// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// irq/src/lib.rs
//
// qet4_irq — جدول المقاطعات النقي
// ==================================
// no_std | zero-alloc | بلا static mut | قابل للتحقق رياضياً

#![no_std]

pub mod entry;
pub mod error;
pub mod table;

pub use entry::IrqEntry;
pub use error::IrqError;
pub use table::{IrqFired, IrqTable, UnregisterResult, MAX_IRQS, TIMER_IRQ};

// ── اختبارات الوحدة (13 اختباراً) ────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ─── [1] رفض تسجيل IRQ 0 (المؤقت) ──────────────────────────────

    #[test]
    fn test_timer_irq_strictly_rejected() {
        let mut t = IrqTable::empty();
        let r = t.register(0, 1, 0b0001);
        assert_eq!(r, Err(IrqError::TimerProtected));
        // يجب ألا يُسجَّل
        assert!(!t.is_registered(0));
    }

    // ─── [2] رفض IRQ خارج النطاق ─────────────────────────────────────

    #[test]
    fn test_out_of_bounds_irq_rejected() {
        let mut t = IrqTable::empty();
        assert_eq!(t.register(16, 1, 0b1), Err(IrqError::OutOfBounds));
        assert_eq!(t.register(255, 1, 0b1), Err(IrqError::OutOfBounds));
    }

    // ─── [3] رفض قناع إشارة صفري ─────────────────────────────────────

    #[test]
    fn test_zero_signal_bit_rejected() {
        let mut t = IrqTable::empty();
        assert_eq!(t.register(1, 2, 0), Err(IrqError::SignalBitZero));
        assert!(!t.is_registered(1));
    }

    // ─── [4] دورة حياة كاملة للمقاطعة ───────────────────────────────

    #[test]
    fn test_full_irq_lifecycle() {
        let mut t = IrqTable::empty();

        // تسجيل
        t.register(1, 3, 0b0010).unwrap();
        assert!(t.is_registered(1));
        assert!(!t.is_masked(1)); // unmask بعد التسجيل

        // إطلاق → mask تلقائي
        let fired = t.on_interrupt(1).unwrap();
        assert_eq!(fired.slot, 3);
        assert_eq!(fired.signal_bit, 0b0010);
        assert!(t.is_masked(1)); // محجوب حتى ACK

        // تأكيد → unmask
        t.ack(1).unwrap();
        assert!(!t.is_masked(1));
    }

    // ─── [5] تنظيف شامل عند موت العملية ─────────────────────────────

    #[test]
    fn test_unregister_slot_clears_all() {
        let mut t = IrqTable::empty();
        // العملية slot=5 تستمع لـ IRQ 1 و 3 و 7
        t.register(1, 5, 0b001).unwrap();
        t.register(3, 5, 0b010).unwrap();
        t.register(7, 5, 0b100).unwrap();
        // عملية أخرى slot=9 تستمع لـ IRQ 12
        t.register(12, 9, 0b001).unwrap();

        let result = t.unregister_slot(5);

        // كل مقاطعات slot=5 محذوفة
        assert!(!t.is_registered(1));
        assert!(!t.is_registered(3));
        assert!(!t.is_registered(7));
        // قائمة الحجب
        let affected = result.affected();
        assert_eq!(affected.len(), 3);
        assert!(affected.contains(&1));
        assert!(affected.contains(&3));
        assert!(affected.contains(&7));

        // مقاطعة slot=9 سليمة
        assert!(t.is_registered(12));
    }

    // ─── [6] استقلالية قنوات المقاطعات ──────────────────────────────

    #[test]
    fn test_irq_channel_isolation() {
        let mut t = IrqTable::empty();
        t.register(1,  10, 0b0001).unwrap();
        t.register(12, 11, 0b0010).unwrap();

        // إطلاق IRQ 1 فقط
        let fired = t.on_interrupt(1).unwrap();
        assert_eq!(fired.slot, 10);

        // IRQ 12 يجب أن يبقى غير متأثر
        assert!(t.is_registered(12));
        assert!(!t.is_masked(12));
        let e12 = t.entry(12).unwrap();
        assert_eq!(e12.slot, 11);
        assert_eq!(e12.signal_bit, 0b0010);
    }

    // ─── [7] ACK على مقاطعة غير مسجلة يُرفض ─────────────────────────

    #[test]
    fn test_ack_unregistered_rejected() {
        let mut t = IrqTable::empty();
        assert_eq!(t.ack(5), Err(IrqError::NotRegistered));
    }

    // ─── [8] on_interrupt على مقاطعة غير مسجلة يُرفض ────────────────

    #[test]
    fn test_on_interrupt_unregistered_rejected() {
        let mut t = IrqTable::empty();
        assert_eq!(t.on_interrupt(8), Err(IrqError::NotRegistered));
    }

    // ─── [9] on_interrupt خارج النطاق يُرفض ──────────────────────────

    #[test]
    fn test_on_interrupt_out_of_bounds() {
        let mut t = IrqTable::empty();
        assert_eq!(t.on_interrupt(16), Err(IrqError::OutOfBounds));
        assert_eq!(t.on_interrupt(255), Err(IrqError::OutOfBounds));
    }

    // ─── [10] إعادة تسجيل نفس IRQ (P64: منع الاختطاف والسماح بالتحديث للخانة نفسها) ──

    #[test]
    fn test_reregister_irq_updates_entry() {
        let mut t = IrqTable::empty();
        t.register(4, 1, 0b0001).unwrap();
        // محاولة تسجيل IRQ 4 لعملية مختلفة تُرفض صراحة لمنع الاختطاف (P64)
        assert_eq!(t.register(4, 7, 0b1000), Err(IrqError::AlreadyRegistered));

        // العملية ذاتها (slot 1) يمكنها إعادة التسجيل وتحديث قناع الإشارة
        t.register(4, 1, 0b1000).unwrap();

        let e = t.entry(4).unwrap();
        assert_eq!(e.slot, 1);
        assert_eq!(e.signal_bit, 0b1000);
    }

    // ─── [11] جدول فارغ — كل المقاطعات غير مسجلة ────────────────────

    #[test]
    fn test_empty_table_all_unregistered() {
        let t = IrqTable::empty();
        for irq in 0..MAX_IRQS {
            assert!(!t.is_registered(irq));
            assert!(t.is_masked(irq)); // محجوبة بالافتراضي
        }
    }

    // ─── [12] unregister_slot لا يؤثر على الآخرين ────────────────────

    #[test]
    fn test_unregister_only_affects_target_slot() {
        let mut t = IrqTable::empty();
        t.register(2, 3, 0b001).unwrap(); // slot 3
        t.register(5, 4, 0b010).unwrap(); // slot 4
        t.register(9, 3, 0b100).unwrap(); // slot 3 مرة أخرى

        t.unregister_slot(3); // نحذف slot 3 فقط

        // slot 4 يبقى سليماً
        assert!(t.is_registered(5));
        assert_eq!(t.entry(5).unwrap().slot, 4);
        // slot 3 محذوف
        assert!(!t.is_registered(2));
        assert!(!t.is_registered(9));
    }

    // ─── [13] دورة mask/unmask متكررة (ACK متعدد) ────────────────────

    #[test]
    fn test_repeated_interrupt_ack_cycle() {
        let mut t = IrqTable::empty();
        t.register(6, 2, 0b1).unwrap();

        for _ in 0..5 {
            let fired = t.on_interrupt(6).unwrap();
            assert_eq!(fired.slot, 2);
            assert!(t.is_masked(6));
            t.ack(6).unwrap();
            assert!(!t.is_masked(6));
        }
    }
}

// ── إثباتات Kani ──────────────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;

    /// [1] حماية صارمة لـ IRQ 0 — مستحيل تسجيله
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_timer_irq_strictly_protected() {
        let mut t = IrqTable::empty();
        let slot:       usize = kani::any();
        let signal_bit: u64   = kani::any();
        kani::assume(signal_bit > 0);

        let r = t.register(TIMER_IRQ, slot, signal_bit);
        assert_eq!(r, Err(IrqError::TimerProtected),
            "IRQ 0 must always be rejected with TimerProtected");
        assert!(!t.is_registered(TIMER_IRQ),
            "IRQ 0 must never appear registered after failed register");
    }

    /// [2] مؤشرات الجدول لا تخرج عن [0, 15]
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_irq_index_bounds() {
        let irq: usize = kani::any();
        kani::assume(irq >= MAX_IRQS);

        let mut t = IrqTable::empty();
        // كل العمليات يجب أن ترفض بـ OutOfBounds
        let r1 = t.register(irq, 0, 1);
        let r2 = t.on_interrupt(irq);
        let r3 = t.ack(irq);

        assert_eq!(r1, Err(IrqError::OutOfBounds));
        assert_eq!(r2, Err(IrqError::OutOfBounds));
        assert_eq!(r3, Err(IrqError::OutOfBounds));
    }

    /// [3] unregister_slot يُزيل كل مداخل العملية المحددة
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_unregister_cleanup() {
        let mut t = IrqTable::empty();
        let target_slot: usize = kani::any();
        kani::assume(target_slot < 32);

        // تسجيل عدد من المقاطعات للعملية الهدف
        let n: usize = kani::any();
        kani::assume(n <= 3);
        for i in 1..=n {
            let irq = i; // IRQ 1, 2, 3 (يتجنب TIMER=0)
            if irq < MAX_IRQS {
                let _ = t.register(irq, target_slot, 1u64 << i);
            }
        }

        t.unregister_slot(target_slot);

        // بعد unregister — لا يجوز بقاء أي مدخل للعملية الهدف
        for irq in 0..MAX_IRQS {
            if let Some(e) = t.entry(irq) {
                if e.is_registered {
                    assert_ne!(e.slot, target_slot,
                        "No entry for target_slot must remain after unregister");
                }
            }
        }
    }

    /// [4] دورة mask/unmask حتمية
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_mask_unmask_cycle() {
        let mut t = IrqTable::empty();
        let irq: usize = kani::any();
        kani::assume(irq >= 1 && irq < MAX_IRQS);

        t.register(irq, 1, 0b1).unwrap();
        assert!(!t.is_masked(irq), "After register: must be unmasked");

        t.on_interrupt(irq).unwrap();
        assert!(t.is_masked(irq), "After on_interrupt: must be masked");

        t.ack(irq).unwrap();
        assert!(!t.is_masked(irq), "After ack: must be unmasked again");
    }

    /// [5] عزل القنوات — تعديل IRQ A لا يغير IRQ B
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_irq_channel_isolation() {
        let mut t = IrqTable::empty();
        let irq_a: usize = kani::any();
        let irq_b: usize = kani::any();
        kani::assume(irq_a >= 1 && irq_a < MAX_IRQS);
        kani::assume(irq_b >= 1 && irq_b < MAX_IRQS);
        kani::assume(irq_a != irq_b);

        let slot_b:   usize = 7;
        let sig_b:    u64   = 0b1010;

        // تسجيل B
        t.register(irq_b, slot_b, sig_b).unwrap();
        // تسجيل وإطلاق A
        t.register(irq_a, 3, 0b0001).unwrap();
        let _ = t.on_interrupt(irq_a);

        // B يجب أن يبقى كما هو
        let eb = t.entry(irq_b).unwrap();
        assert!(eb.is_registered, "IRQ B must remain registered after IRQ A fires");
        assert_eq!(eb.slot, slot_b, "IRQ B slot must not change");
        assert_eq!(eb.signal_bit, sig_b, "IRQ B signal_bit must not change");
    }
}
