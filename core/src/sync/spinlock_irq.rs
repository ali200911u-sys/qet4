// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! SpinlockIrq — قفل دوّار مع حفظ حالة المقاطعات (⑯ SMP)
//!
//! يحفظ `rflags` ويُنفّذ `cli` قبل أخذ القفل.
//! يُعيد `rflags` (أي IF) عند الإفراج — يمنع Deadlock من IRQ handler.

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};
use core::ops::{Deref, DerefMut};

pub struct SpinlockIrq<T> {
    locked: AtomicBool,
    data:   UnsafeCell<T>,
}

unsafe impl<T: Send> Send for SpinlockIrq<T> {}
unsafe impl<T: Send> Sync for SpinlockIrq<T> {}

impl<T> SpinlockIrq<T> {
    pub const fn new(val: T) -> Self {
        Self { locked: AtomicBool::new(false), data: UnsafeCell::new(val) }
    }

    /// يحفظ IF ويُنفّذ cli ثم يدور حتى يأخذ القفل.
    pub fn lock(&self) -> SpinlockIrqGuard<T> {
        let rflags = unsafe { crate::arch::irq_save() };
        while self.locked.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            core::hint::spin_loop();
        }
        SpinlockIrqGuard { lock: self, rflags }
    }

    /// يحاول أخذ القفل — يُعيد None إذا كان مأخوذاً.
    pub fn try_lock(&self) -> Option<SpinlockIrqGuard<T>> {
        let rflags = unsafe { crate::arch::irq_save() };
        if self.locked.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_ok() {
            Some(SpinlockIrqGuard { lock: self, rflags })
        } else {
            unsafe { crate::arch::irq_restore(rflags); }
            None
        }
    }

    /// وصول غير آمن مباشر — للاستخدام في single-core فقط
    pub unsafe fn get_mut(&self) -> &mut T {
        &mut *self.data.get()
    }

    /// وصول مباشر بمؤشر خام — للتوافق مع كود IrqProtected القديم
    /// # Safety: المتصل مسؤول عن التزامن — استخدم lock() للكود الجديد
    pub unsafe fn as_ptr(&self) -> *mut T { self.data.get() }
}

pub struct SpinlockIrqGuard<'a, T> {
    lock:   &'a SpinlockIrq<T>,
    rflags: usize,
}

impl<T> Deref for SpinlockIrqGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T { unsafe { &*self.lock.data.get() } }
}

impl<T> DerefMut for SpinlockIrqGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T { unsafe { &mut *self.lock.data.get() } }
}

impl<T> Drop for SpinlockIrqGuard<'_, T> {
    fn drop(&mut self) {
        self.lock.locked.store(false, Ordering::Release);
        unsafe { crate::arch::irq_restore(self.rflags); }
    }
}
