// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #14 — Safe User-Space Pointer Abstraction (UserPtr<T>)
///
/// ## المبدأ
/// يمنع استخدام المؤشرات الخام لمساحة المستخدم مباشرة في Ring 0.
/// كل وصول لبيانات المستخدم يمر عبر:
///   1. فحص الكانونية (canonical) وعدم التداخل مع النصف العلوي
///   2. نافذة SMAP: `stac` → نسخ → `clac` (حين يكون SMAP مفعلاً)
///   3. حاجز lfence لمنع التخمين الطيفي (Spectre v1 mitigation)
///
/// ## الاستخدام
/// ```rust
/// let uptr = UserPtr::<u64>::new(raw_addr)?;
/// let val = uptr.copy_to_kernel();
/// ```

use crate::mm::layout::USER_SPACE_END;

/// حد فضاء المستخدم — أي عنوان ≥ USER_SPACE_END ينتمي للنواة
/// نستخدم USER_SPACE_END من layout.rs (= 0xA000_0000 حالياً، يتوسع مع Req #1)
const USER_SPACE_MAX: u64 = USER_SPACE_END as u64;

/// غلاف مؤشر مستخدم آمن — يفرض الكانونية وHTLB-safe copy
#[repr(transparent)]
pub struct UserPtr<T> {
    ptr: *const T,
    _marker: core::marker::PhantomData<T>,
}

impl<T: Copy> UserPtr<T> {
    /// بناء `UserPtr` مع فحص الكانونية والمحاذاة.
    ///
    /// # الأخطاء
    /// - `Err("EFAULT")` إذا كان العنوان خارج فضاء المستخدم أو null
    /// - `Err("EINVAL")` إذا كان غير محاذٍ لنوع T
    pub fn new(raw: u64) -> Result<Self, &'static str> {
        if raw == 0 {
            return Err("EFAULT: null user pointer");
        }
        let size = core::mem::size_of::<T>() as u64;
        // فحص canonical: بداية + نهاية يجب أن تكونا داخل فضاء المستخدم
        if raw >= USER_SPACE_MAX {
            return Err("EFAULT: user pointer in kernel space");
        }
        if size > 0 && raw.saturating_add(size) > USER_SPACE_MAX {
            return Err("EFAULT: user pointer overflows user space");
        }
        // فحص المحاذاة
        let align = core::mem::align_of::<T>() as u64;
        if align > 1 && raw % align != 0 {
            return Err("EINVAL: unaligned user pointer");
        }
        Ok(Self { ptr: raw as *const T, _marker: core::marker::PhantomData })
    }

    /// نسخ قيمة T من فضاء المستخدم إلى فضاء النواة.
    ///
    /// # Safety
    /// يفترض أن SMAP ليس مفعلاً (أو أن نافذة stac/clac مفتوحة).
    /// في Req #14: نستخدم stac/clac صريح هنا.
    #[inline]
    pub unsafe fn copy_to_kernel(&self) -> T {
        crate::arch::user_access_begin();
        crate::arch::speculation_barrier();
        let val = self.ptr.read_volatile();
        crate::arch::user_access_end();
        val
    }
}

/// حارس RAII لنافذة الوصول لذاكرة المستخدم (يفتح SMAP/SUM عند الإنشاء ويغلقه تلقائياً عند الخروج)
pub struct UserAccessGuard {
    _priv: (),
}

impl UserAccessGuard {
    #[inline(always)]
    pub unsafe fn new() -> Self {
        crate::arch::user_access_begin();
        crate::arch::speculation_barrier();
        Self { _priv: () }
    }
}

impl Drop for UserAccessGuard {
    #[inline(always)]
    fn drop(&mut self) {
        unsafe { crate::arch::user_access_end(); }
    }
}

/// نسخ شريحة بايتات من عنوان مستخدم محقَّق مسبقاً عبر `validate_user_buffer`
#[inline]
pub unsafe fn copy_from_user_slice(src: u64, dst: &mut [u8]) {
    if dst.is_empty() { return; }
    let _guard = UserAccessGuard::new();
    core::ptr::copy_nonoverlapping(src as *const u8, dst.as_mut_ptr(), dst.len());
}

/// نسخ شريحة بايتات إلى عنوان مستخدم محقَّق مسبقاً عبر `validate_user_buffer`
#[inline]
pub unsafe fn copy_to_user_slice(dst: u64, src: &[u8]) {
    if src.is_empty() { return; }
    let _guard = UserAccessGuard::new();
    core::ptr::copy_nonoverlapping(src.as_ptr(), dst as *mut u8, src.len());
}

/// كتابة قيمة `T` إلى عنوان مستخدم محقَّق مسبقاً عبر `validate_user_buffer`
#[inline]
pub unsafe fn write_user<T: Copy>(dst: u64, val: T) {
    let _guard = UserAccessGuard::new();
    (dst as *mut T).write_volatile(val);
}

/// قراءة قيمة `T` من عنوان مستخدم محقَّق مسبقاً عبر `validate_user_buffer`
#[inline]
pub unsafe fn read_user<T: Copy>(src: u64) -> T {
    let _guard = UserAccessGuard::new();
    (src as *const T).read_unaligned()
}
