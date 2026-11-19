// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// irq/src/error.rs — أخطاء جدول المقاطعات الصريحة

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IrqError {
    /// محاولة تسجيل IRQ 0 (المؤقت) — محمي من الكرنل دائماً
    TimerProtected,
    /// رقم المقاطعة ≥ 16 (خارج نطاق PIC 8259)
    OutOfBounds,
    /// قناع الإشارة = 0 — لا معنى لمقاطعة بلا بت إشعار
    SignalBitZero,
    /// محاولة ack أو قراءة مقاطعة غير مسجلة
    NotRegistered,
    /// P64-fix: محاولة تسجيل IRQ مُسجَّلة بالفعل لعملية أخرى
    /// منع التسجيل المزدوج — قد يعني اختطاف مقاطعة عملية أخرى
    AlreadyRegistered,
}
