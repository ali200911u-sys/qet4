// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// irq/src/entry.rs — مدخل المقاطعة وحالتها

/// مدخل IRQ واحد في الجدول
///
/// يخزن هوية العملية المستمعة وقناع الإشعار وحالتي التسجيل والحظر
#[derive(Clone, Copy, Debug)]
pub struct IrqEntry {
    /// خانة العملية المستمعة في جدول العمليات
    pub slot:          usize,
    /// قناع بتات الإشعار المُرسَل عند وقوع المقاطعة
    pub signal_bit:    u64,
    /// هل هذا المدخل مسجّل لعملية نشطة؟
    pub is_registered: bool,
    /// هل المقاطعة محجوبة حتى يُرسَل ACK؟
    pub is_masked:     bool,
}

impl IrqEntry {
    /// مدخل فارغ — الافتراضي للتهيئة
    pub const fn empty() -> Self {
        IrqEntry {
            slot:          0,
            signal_bit:    0,
            is_registered: false,
            is_masked:     true, // دائماً محجوبة حتى يُسجَّل مستمع
        }
    }
}
