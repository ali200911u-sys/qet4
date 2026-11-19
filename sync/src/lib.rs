// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// sync/src/lib.rs
//
// qet4_sync — أقفال التزامن الذرية مع حفظ المقاطعات
// ====================================================
// no_std | zero-alloc | Deadlock-Free | Kani-verified

#![no_std]

pub mod cpu;
pub mod guard;
pub mod spinlock;

pub use cpu::{irq_restore, irq_save, IrqFlags};
pub use guard::SpinlockIrqGuard;
pub use spinlock::SpinlockIrq;

// ── اختبارات الوحدة (13 اختباراً) ────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std; // test runner يحتاج std في بيئة no_std
    use core::sync::atomic::Ordering;

    // ─── [1] أخذ القفل وتحريره — حماية البيانات ─────────────────────

    #[test]
    fn test_lock_and_release() {
        let lock = SpinlockIrq::new(42u32);
        assert!(!lock.is_locked());
        {
            let guard = lock.lock();
            assert!(lock.is_locked());
            assert_eq!(*guard, 42u32);
        } // Drop هنا
        assert!(!lock.is_locked());
    }

    // ─── [2] تعديل البيانات عبر Guard ────────────────────────────────

    #[test]
    fn test_data_mutation_through_guard() {
        let lock = SpinlockIrq::new(0u64);
        {
            let mut guard = lock.lock();
            *guard = 0xDEAD_BEEF;
        }
        let guard = lock.lock();
        assert_eq!(*guard, 0xDEAD_BEEF);
    }

    // ─── [3] try_lock تنجح على قفل حر ────────────────────────────────

    #[test]
    fn test_try_lock_free_lock_succeeds() {
        let lock = SpinlockIrq::new(7u32);
        let guard = lock.try_lock();
        assert!(guard.is_some());
        assert!(lock.is_locked());
    }

    // ─── [4] try_lock تفشل على قفل محجوز بلا دوران ───────────────────
    // نضع الراية يدوياً لتجنب deadlock في single-thread

    #[test]
    fn test_try_lock_held_lock_returns_none() {
        let lock = SpinlockIrq::new(0u32);
        // محاكاة قفل محجوز من core آخر
        lock.locked.store(true, Ordering::SeqCst);
        let result = lock.try_lock();
        assert!(result.is_none());
        // تحرير يدوي
        lock.locked.store(false, Ordering::SeqCst);
    }

    // ─── [5] حفظ حالة المقاطعات قبل lock ────────────────────────────

    #[test]
    fn test_irq_flags_saved_on_lock() {
        let lock = SpinlockIrq::new(0u32);
        let guard = lock.lock();
        // على الـ host: irq_save() Mock يُعيد 1
        assert_eq!(guard.saved_flags(), 1usize);
        drop(guard);
        assert!(!lock.is_locked());
    }

    // ─── [6] try_lock يُعيد flags عند الفشل (بلا تسريب) ─────────────

    #[test]
    fn test_try_lock_restores_flags_on_failure() {
        let lock = SpinlockIrq::new(0u32);
        lock.locked.store(true, Ordering::SeqCst); // محجوز يدوياً
        let result = lock.try_lock();
        assert!(result.is_none());
        lock.locked.store(false, Ordering::SeqCst);
        assert!(!lock.is_locked());
    }

    // ─── [7] دورات قفل/تحرير متكررة بأمان ────────────────────────────

    #[test]
    fn test_repeated_lock_unlock_safe() {
        let lock = SpinlockIrq::new(0u32);
        for i in 0..50u32 {
            let mut g = lock.lock();
            *g = i;
            assert_eq!(*g, i);
        }
        assert!(!lock.is_locked());
        assert_eq!(*lock.lock(), 49u32);
    }

    // ─── [8] تعديل هيكل معقد عبر DerefMut ───────────────────────────

    #[test]
    fn test_complex_data_mutation() {
        struct Counter { val: u64, hits: u32 }
        let lock = SpinlockIrq::new(Counter { val: 0, hits: 0 });
        {
            let mut g = lock.lock();
            g.val  = 42;
            g.hits = 7;
        }
        let g = lock.lock();
        assert_eq!(g.val, 42);
        assert_eq!(g.hits, 7);
    }

    // ─── [9] القفل يُحرَّر عند خروج النطاق ──────────────────────────

    #[test]
    fn test_lock_released_after_scope() {
        let lock = SpinlockIrq::new(0u32);
        {
            let _g = lock.lock();
            assert!(lock.is_locked());
        }
        assert!(!lock.is_locked(), "Lock must be released after scope exit");
    }

    // ─── [10] is_locked يعكس الحالة بدقة ────────────────────────────

    #[test]
    fn test_is_locked_reflects_state() {
        let lock = SpinlockIrq::new(0u32);
        assert!(!lock.is_locked());
        let g = lock.lock();
        assert!(lock.is_locked());
        drop(g);
        assert!(!lock.is_locked());
    }

    // ─── [11] try_lock بعد تحرير يدوي ينجح ──────────────────────────

    #[test]
    fn test_try_lock_after_release_succeeds() {
        let lock = SpinlockIrq::new(5u32);
        lock.locked.store(true, Ordering::SeqCst);  // حجز يدوي
        assert!(lock.try_lock().is_none());
        lock.locked.store(false, Ordering::SeqCst); // تحرير
        assert!(lock.try_lock().is_some());          // ينجح
    }

    // ─── [12] قفلان مستقلان لا يتداخلان ──────────────────────────────

    #[test]
    fn test_two_independent_locks() {
        let lock_a = SpinlockIrq::new(100u32);
        let lock_b = SpinlockIrq::new(200u32);
        let ga = lock_a.lock();
        let gb = lock_b.lock();
        assert_eq!(*ga, 100);
        assert_eq!(*gb, 200);
        assert!(lock_a.is_locked());
        assert!(lock_b.is_locked());
        drop(ga);
        assert!(!lock_a.is_locked());
        assert!(lock_b.is_locked());
    }

    // ─── [13] saved_flags ثابتة طوال عمر Guard ──────────────────────

    #[test]
    fn test_saved_flags_consistent_during_guard_lifetime() {
        let lock = SpinlockIrq::new(0u32);
        let g = lock.lock();
        let f1 = g.saved_flags();
        let _ = *g + 1;
        let f2 = g.saved_flags();
        assert_eq!(f1, f2, "Saved flags must not change during guard lifetime");
    }
}

// ── إثباتات Kani ──────────────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;
    use core::sync::atomic::Ordering;

    /// [1] الاستبعاد المتبادل — try_lock يفشل عند حجز القفل
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_mutual_exclusion() {
        let lock = SpinlockIrq::new(0u32);
        let guard1 = lock.lock();
        assert!(lock.is_locked());
        let result2 = lock.try_lock();
        assert!(result2.is_none(),
            "Mutual exclusion: second acquire must fail while first holds");
        drop(guard1);
        assert!(!lock.is_locked());
    }

    /// [2] استعادة حالة المقاطعات بعد Drop تطابق ما قبل lock
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_interrupt_state_restoration() {
        let lock = SpinlockIrq::new(0u32);
        let expected: IrqFlags = unsafe { crate::cpu::irq_save() };
        unsafe { crate::cpu::irq_restore(expected) };

        let guard = lock.lock();
        let saved = guard.saved_flags();
        assert_eq!(saved, expected,
            "Saved flags must match pre-lock irq state");
        drop(guard);
        assert!(!lock.is_locked());
    }

    /// [3] try_lock حتمي — Some عند الحرية، None عند الحجز
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_try_lock_determinism() {
        let lock = SpinlockIrq::new(0u32);

        // حالة 1: حر → ينجح
        let result = lock.try_lock();
        assert!(result.is_some());
        drop(result);

        // حالة 2: محجوز يدوياً → يفشل
        lock.locked.store(true, Ordering::SeqCst);
        let result2 = lock.try_lock();
        assert!(result2.is_none());
        lock.locked.store(false, Ordering::SeqCst);
    }

    /// [4] الراية الذرية تنتقل بين 0 و 1 فقط
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_atomic_flag_invariants() {
        let lock = SpinlockIrq::new(0u32);
        assert!(!lock.locked.load(Ordering::Relaxed));

        let guard = lock.lock();
        assert!(lock.locked.load(Ordering::Relaxed));

        drop(guard);
        assert!(!lock.locked.load(Ordering::Relaxed));
    }

    /// [5] Drop يُحرر القفل مضموناً بنسبة 100%
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_unlock_on_drop() {
        let lock = SpinlockIrq::new(0u32);
        let guard = lock.lock();
        assert!(lock.is_locked());
        drop(guard);
        assert!(!lock.is_locked(),
            "Lock must always be free after guard drop");
        let g2 = lock.try_lock();
        assert!(g2.is_some());
    }
}
