// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! رموز الأخطاء المعيارية لنداءات نظام Qet4 (`qet4_abi::errno`)
//!
//! تتبع ترميز الأخطاء السالبة القياسي ذو الـ 64 بت (`-1 .. -4095` ممثلةً كـ `u64`),
//! بحيث يميز فضاء المستخدم بين كل سبب خطأ دون التباس ودون اصطدام بالقيم الموجبة.

/// حد بداية قيم الأخطاء السالبة في العائد ذي الـ 64 بت (`u64::MAX - 4095`)
pub const ERR_SENTINEL_MIN: u64 = u64::MAX - 4095;

/// خطأ عام أو عملية غير مسموح بها (`-1`)
pub const EPERM:        i64 = -1;
/// الكائن أو المدخل غير موجود (`-2`)
pub const ENOENT:       i64 = -2;
/// العملية أو المهمة غير موجودة أو ميتة (`-3`)
pub const ESRCH:        i64 = -3;
/// مقاطعة أثناء الانتظار (`-4`)
pub const EINTR:        i64 = -4;
/// خطأ إدخال/إخراج في العتاد (`-5`)
pub const EIO:          i64 = -5;
/// مقبض/خانة قدرة غير صالحة (`-9`)
pub const EBADF:        i64 = -9;
/// لا توجد عملية ابن مطابقة (`-10`)
pub const ECHILD:       i64 = -10;
/// المورد مشغول أو غير جاهز — أعد المحاولة (`-11`)
pub const EAGAIN:       i64 = -11;
/// مرادف `EAGAIN` للانتظار غير الحاجب
pub const EWOULDBLOCK:  i64 = EAGAIN;
/// نفاد الذاكرة أو خانات الجدول (`-12`)
pub const ENOMEM:       i64 = -12;
/// رفض الصلاحية (`-13`)
pub const EACCES:       i64 = -13;
/// عنوان مستخدم غير صالح أو غير مربوط (`-14`)
pub const EFAULT:       i64 = -14;
/// المورد محجوز بالفعل (`-16`)
pub const EBUSY:        i64 = -16;
/// تعارض أو وجود مسبق في نفس النطاق (`-17`)
pub const EEXIST:       i64 = -17;
/// معامل غير صالح (`-22`)
pub const EINVAL:       i64 = -22;
/// لا توجد مساحة متبقية في جدول الصلاحيات أو الذاكرة (`-28`)
pub const ENOSPC:       i64 = -28;
/// انقطاع الطرف الآخر للقناة (`-32`)
pub const EPIPE:        i64 = -32;
/// تجاوز النطاق المسموح (`-34`)
pub const ERANGE:       i64 = -34;
/// نداء نظام غير مدعوم (`-38`)
pub const ENOSYS:       i64 = -38;
/// طول الرسالة يتجاوز الحد الأقصى (`-90`)
pub const EMSGSIZE:     i64 = -90;
/// عملية غير مدعومة على هذا الكائن (`-95`)
pub const ENOTSUP:      i64 = -95;
/// انتهاء المهلة الزمنية (`-110`)
pub const ETIMEDOUT:    i64 = -110;
/// رفض الاتصال (`-111`)
pub const ECONNREFUSED: i64 = -111;

/// تحويل رمز خطأ سالب (`i64`) إلى قيمة إرجاع نداء النظام (`u64`)
#[inline(always)]
pub const fn err(code: i64) -> u64 {
    if code < 0 {
        code as u64
    } else if code == 0 {
        u64::MAX
    } else {
        (-code) as u64
    }
}

/// التحقق مما إذا كانت قيمة العائد من `syscall` تمثل رمز خطأ
#[inline(always)]
pub const fn is_err(ret: u64) -> bool {
    ret >= ERR_SENTINEL_MIN
}

/// استخراج رمز الخطأ السالب إذا كانت قيمة العائد تمثل خطأً، أو `None` عند النجاح
#[inline(always)]
pub const fn decode(ret: u64) -> Option<i64> {
    if is_err(ret) {
        Some(ret as i64)
    } else {
        None
    }
}
