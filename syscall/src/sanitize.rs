// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// syscall/src/sanitize.rs
//
// مطهّر مؤشرات المستخدم — صمام الأمان الأول
// ===========================================
// يمنع أي وصول لفضاء الكرنل العالي (Higher-Half)

use crate::error::{EFAULT, EINVAL, EOVERFLOW, SysResult};

/// حد فضاء المستخدم — أي عنوان ≥ هذا يخص الكرنل
pub const KERNEL_SPACE_START: u64 = 0xFFFF_8000_0000_0000;

/// نهاية فضاء المستخدم المسموح به
pub const USER_SPACE_END: u64 = 0x0000_8000_0000_0000;

/// نتيجة فحص المؤشر
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SanitizeResult {
    /// المؤشر آمن ويمكن استخدامه
    Ok,
    /// المؤشر يشير لفضاء الكرنل
    KernelSpace,
    /// (ptr + len) يلتف حسابياً أو يتجاوز حد المستخدم
    Overflow,
    /// الحجم = 0 أو الطول غير صالح
    InvalidLength,
}

impl SanitizeResult {
    /// تحويل لكود خطأ Syscall
    pub fn to_err(self) -> SysResult {
        match self {
            SanitizeResult::Ok            => 0, // لا يُستخدم من هذا الاتجاه
            SanitizeResult::KernelSpace   => EFAULT,
            SanitizeResult::Overflow      => EOVERFLOW,
            SanitizeResult::InvalidLength => EINVAL,
        }
    }
}

/// فحص مؤشر مستخدم + طول
///
/// # الضمانات
/// - يرفض أي مؤشر ≥ `KERNEL_SPACE_START`
/// - يرفض إذا كان `(ptr + len)` يلتف حسابياً
/// - يرفض إذا كان `(ptr + len) > USER_SPACE_END`
/// - يرفض إذا كان `len == 0`
pub fn sanitize_user_ptr(ptr: u64, len: u64) -> SanitizeResult {
    // لا نسمح بطول صفر في السياقات الحساسة
    if len == 0 {
        return SanitizeResult::InvalidLength;
    }
    // المؤشر نفسه في فضاء الكرنل
    if ptr >= KERNEL_SPACE_START {
        return SanitizeResult::KernelSpace;
    }
    // فحص التفاف (ptr + len)
    let end = match ptr.checked_add(len) {
        Some(e) => e,
        None    => return SanitizeResult::Overflow,
    };
    // النهاية تتجاوز حد المستخدم أو تصل لفضاء الكرنل
    if end > USER_SPACE_END || end > KERNEL_SPACE_START {
        return SanitizeResult::Overflow;
    }
    SanitizeResult::Ok
}

/// فحص مؤشر مستخدم وإرجاع كود الخطأ المباشر
///
/// يُعيد `0` إذا كان المؤشر آمناً، وإلا كود الخطأ المناسب
pub fn check_user_ptr(ptr: u64, len: u64) -> SysResult {
    match sanitize_user_ptr(ptr, len) {
        SanitizeResult::Ok => 0,
        other              => other.to_err(),
    }
}
