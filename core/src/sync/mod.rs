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
