// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # kernel/sync/mod.rs — Phase 35-A: دمج قفل qet4_sync الحقيقي
///
/// يُعيد-تصدير `SpinlockIrq` من حزمة `qet4_sync` المثبتة رياضياً
/// بدلاً من التنفيذ المحلي في spinlock_irq.rs
///
/// ## الضمانات المثبتة رياضياً (5/5 Kani proofs):
/// - الاستبعاد المتبادل الحتمي
/// - استعادة حالة المقاطعات بعد Drop تطابق ما قبل lock
/// - حتمية try_lock
/// - ثبات الراية الذرية
/// - حتمية Drop

// إعادة-تصدير من qet4_sync مباشرة — المصدر الوحيد للحقيقة
pub use qet4_sync::SpinlockIrq;
pub use qet4_sync::SpinlockIrqGuard;
pub use qet4_sync::{IrqFlags, irq_save, irq_restore};

/// خلية متزامنة للبيانات منخفضة المستوى (تُلغي الحاجة إلى `static mut`)
#[repr(transparent)]
pub struct SyncCell<T>(core::cell::UnsafeCell<T>);

unsafe impl<T> Sync for SyncCell<T> {}

impl<T> SyncCell<T> {
    pub const fn new(val: T) -> Self {
        Self(core::cell::UnsafeCell::new(val))
    }

    #[inline(always)]
    pub const fn get(&self) -> *mut T {
        self.0.get()
    }

    /// # Safety
    /// يجب أن يضمن المستدعي عدم وجود مراجع متعارضة متزامنة
    #[inline(always)]
    pub unsafe fn get_mut(&self) -> &mut T {
        &mut *self.0.get()
    }

    /// # Safety
    /// يجب أن يضمن المستدعي عدم التعديل المتزامن أثناء القراءة
    #[inline(always)]
    pub unsafe fn as_ref(&self) -> &T {
        &*self.0.get()
    }
}

