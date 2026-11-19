// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// sync/src/guard.rs
//
// SpinlockIrqGuard<'a, T> — حارس القفل التلقائي
// ================================================
// يُحرر القفل ويُعيد IrqFlags حتماً عند خروجه من النطاق

use core::ops::{Deref, DerefMut};
use core::sync::atomic::Ordering;
use crate::cpu::{irq_restore, IrqFlags};
use crate::spinlock::SpinlockIrq;

/// حارس القفل — يمتلك مرجعاً للقفل وحالة المقاطعات المحفوظة
///
/// - `Deref` / `DerefMut` → وصول شفاف للبيانات المحمية
/// - `Drop` → يُحرر القفل + يُعيد IrqFlags حتماً (RAII)
pub struct SpinlockIrqGuard<'a, T> {
    pub(crate) lock:   &'a SpinlockIrq<T>,
    pub(crate) flags:  IrqFlags,
}

impl<'a, T> SpinlockIrqGuard<'a, T> {
    /// إنشاء حارس — يُستدعى فقط من SpinlockIrq بعد نجاح القفل
    #[inline]
    pub(crate) fn new(lock: &'a SpinlockIrq<T>, flags: IrqFlags) -> Self {
        SpinlockIrqGuard { lock, flags }
    }

    /// قراءة حالة المقاطعات المحفوظة (للاختبار والتحقق)
    pub fn saved_flags(&self) -> IrqFlags {
        self.flags
    }
}

// ── وصول شفاف للبيانات ───────────────────────────────────────────────

impl<T> Deref for SpinlockIrqGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        // Safety: القفل محجوز — لا تزامن ممكن
        unsafe { &*self.lock.data.get() }
    }
}

impl<T> DerefMut for SpinlockIrqGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // Safety: القفل محجوز — وصول حصري
        unsafe { &mut *self.lock.data.get() }
    }
}

// ── التحرير التلقائي ─────────────────────────────────────────────────

impl<T> Drop for SpinlockIrqGuard<'_, T> {
    fn drop(&mut self) {
        // [1] تحرير القفل — يجب أن يكون قبل استعادة المقاطعات
        self.lock.locked.store(false, Ordering::Release);
        // [2] استعادة حالة المقاطعات المحفوظة (تعيد IF إذا كان مفعلاً)
        unsafe { irq_restore(self.flags) };
    }
}
