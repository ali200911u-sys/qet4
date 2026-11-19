// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// sync/src/spinlock.rs
//
// SpinlockIrq<T> — قفل دوّار مع حفظ حالة المقاطعات
// ====================================================
// يحفظ IrqFlags قبل الدخول ويُعيدها حتماً عند Drop

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};
use crate::cpu::{irq_save, irq_restore, IrqFlags};
use crate::guard::SpinlockIrqGuard;

/// قفل دوّار يحفظ حالة المقاطعات قبل القفل ويُعيدها عند الإفراج
///
/// - `lock()` → يحفظ IF ثم يدور حتى يأخذ القفل
/// - `try_lock()` → محاولة واحدة فقط — بلا دوران
/// - `Drop` حارس القفل → يُحرر ويُعيد IF
pub struct SpinlockIrq<T> {
    pub(crate) locked: AtomicBool,
    pub(crate) data:   UnsafeCell<T>,
}

// Safety: SpinlockIrq يحمي T من التزامن عبر compare_exchange ذري
unsafe impl<T: Send> Send for SpinlockIrq<T> {}
unsafe impl<T: Send> Sync for SpinlockIrq<T> {}

impl<T> SpinlockIrq<T> {
    // ── البناء ────────────────────────────────────────────────────────

    /// إنشاء قفل جديد — const fn للاستخدام في static
    pub const fn new(val: T) -> Self {
        Self {
            locked: AtomicBool::new(false),
            data:   UnsafeCell::new(val),
        }
    }

    // ── القفل الحاجز ──────────────────────────────────────────────────

    /// يحفظ IF + cli ثم يدور حتى يأخذ القفل
    ///
    /// لا يُعيد حتى يتحقق من الحيازة الذرية
    pub fn lock(&self) -> SpinlockIrqGuard<'_, T> {
        // [1] حفظ حالة المقاطعات وتعطيلها
        let flags: IrqFlags = unsafe { irq_save() };
        // [2] دوران ذري حتى الحيازة
        while self.locked
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
        SpinlockIrqGuard::new(self, flags)
    }

    // ── القفل غير الحاجز ─────────────────────────────────────────────

    /// محاولة واحدة — يُعيد `Some(Guard)` إذا نجح، `None` إذا كان محجوزاً
    ///
    /// لا يدور — آمن للاستخدام من داخل IRQ handler
    pub fn try_lock(&self) -> Option<SpinlockIrqGuard<'_, T>> {
        // [1] حفظ حالة المقاطعات وتعطيلها
        let flags: IrqFlags = unsafe { irq_save() };
        // [2] محاولة واحدة فقط
        if self.locked
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            Some(SpinlockIrqGuard::new(self, flags))
        } else {
            // استعادة حالة المقاطعات فوراً عند الفشل
            unsafe { irq_restore(flags) };
            None
        }
    }

    // ── الاستعلام ─────────────────────────────────────────────────────

    /// هل القفل محجوز حالياً؟ (للتشخيص فقط — لا للتوقف عليها)
    pub fn is_locked(&self) -> bool {
        self.locked.load(Ordering::Relaxed)
    }

    /// وصول مباشر غير آمن — للاستخدام في single-core context فقط
    ///
    /// # Safety
    /// المستدعي مسؤول عن ضمان عدم التزامن
    pub unsafe fn get_unchecked(&self) -> &mut T {
        &mut *self.data.get()
    }

    // as_ptr() حُذفت (P25-fix): كانت تُسرِّب مؤشراً خاماً متجاوِزاً القفل.
    // استخدم get_unchecked() مع توثيق صريح لضمان عدم التزامن.
}
