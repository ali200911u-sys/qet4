// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// syscall/src/error.rs — أكواد أخطاء نداءات النظام

/// كود الخطأ الموحد لنداءات النظام
/// القيمة u64::MAX تعني خطأ (تتوافق مع اتفاقية الكرنل الحالية)
pub type SysResult = u64;

/// نجاح النداء
pub const ESUCCESS:  u64 = 0;

/// نداء نظام غير موجود
pub const ENOSYS:    u64 = u64::MAX;

/// لا صلاحية كافية (Capability مفقودة)
pub const EPERM:     u64 = u64::MAX - 1;

/// معامل غير صالح (مؤشر خاطئ، حجم = 0، إلخ)
pub const EINVAL:    u64 = u64::MAX - 2;

/// طفح في الحسابات أو حدود تجاوزت المسموح
pub const EOVERFLOW: u64 = u64::MAX - 3;

/// الطابور ممتلئ أو الجدول ممتلئ
pub const ENOMEM:    u64 = u64::MAX - 4;

/// العنوان يشير لفضاء الكرنل المحمي
pub const EFAULT:    u64 = u64::MAX - 5;
