// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// irq/src/table.rs
//
// IrqTable — جدول المقاطعات النقي
// ==================================
// مصفوفة ثابتة [IrqEntry; 16] — zero-alloc — بلا static mut

use crate::entry::IrqEntry;
use crate::error::IrqError;

/// الحد الأقصى لعدد المقاطعات (PIC 8259)
pub const MAX_IRQS: usize = 16;

/// رقم IRQ المؤقت — محمي بصرامة من الكرنل
pub const TIMER_IRQ: usize = 0;

/// نتيجة on_interrupt — ما يجب على الكرنل فعله
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IrqFired {
    /// خانة العملية التي يجب إيقاظها
    pub slot:       usize,
    /// قناع البتات المُرسَل لها
    pub signal_bit: u64,
}

/// جدول المقاطعات النقي — كائن مستقل بلا static
///
/// الكرنل يُغلّفه داخل `SpinlockIrq<IrqTable>` للحماية
pub struct IrqTable {
    entries: [IrqEntry; MAX_IRQS],
}

impl IrqTable {
    // ── البناء ────────────────────────────────────────────────────────

    /// جدول فارغ — كل المقاطعات محجوبة وغير مسجلة
    pub const fn empty() -> Self {
        const BLANK: IrqEntry = IrqEntry::empty();
        IrqTable { entries: [BLANK; MAX_IRQS] }
    }

    // ── التسجيل ───────────────────────────────────────────────────────

    /// تسجيل عملية مستمعة لمقاطعة
    ///
    /// # الأخطاء
    /// - `TimerProtected` إذا كان `irq == 0`
    /// - `OutOfBounds`    إذا كان `irq >= MAX_IRQS`
    /// - `SignalBitZero`  إذا كان `signal_bit == 0`
    pub fn register(&mut self, irq: usize, slot: usize, signal_bit: u64)
        -> Result<(), IrqError>
    {
        if irq == TIMER_IRQ      { return Err(IrqError::TimerProtected); }
        if irq >= MAX_IRQS       { return Err(IrqError::OutOfBounds);    }
        if signal_bit == 0       { return Err(IrqError::SignalBitZero);  }

        // P64-fix: رفض التسجيل المزدوج — منع اختطاف مقاطعة عملية أخرى
        // إذا كانت المقاطعة مسجلة بالفعل لعملية مختلفة → خطأ صريح
        // العملية ذاتها يمكنها إعادة التسجيل (تحديث signal_bit) إن احتاجت
        if self.entries[irq].is_registered && self.entries[irq].slot != slot {
            return Err(IrqError::AlreadyRegistered);
        }

        self.entries[irq] = IrqEntry {
            slot,
            signal_bit,
            is_registered: true,
            is_masked:     false, // unmask عند التسجيل
        };
        Ok(())
    }

    // ── إلغاء التسجيل ─────────────────────────────────────────────────

    /// إلغاء تسجيل كل المقاطعات التابعة لـ `slot` (عند موت العملية)
    ///
    /// يُعيد قائمة بأرقام IRQ التي يجب حظرها عتادياً (لمنع Ghost Interrupts)
    pub fn unregister_slot(&mut self, slot: usize) -> UnregisterResult {
        let mut result = UnregisterResult::empty();
        for (irq, entry) in self.entries.iter_mut().enumerate() {
            if entry.is_registered && entry.slot == slot {
                *entry = IrqEntry::empty(); // تصفير كامل
                if result.count < MAX_IRQS {
                    result.irqs[result.count] = irq as u8;
                    result.count += 1;
                }
            }
        }
        result
    }

    // ── معالجة المقاطعة ───────────────────────────────────────────────

    /// معالجة وقوع IRQ n
    ///
    /// - يحجب المقاطعة حتى يُرسَل ACK
    /// - يُرجع بيانات العملية التي يجب إيقاظها
    ///
    /// # الأخطاء
    /// - `OutOfBounds`   إذا كان `irq >= MAX_IRQS`
    /// - `NotRegistered` إذا لم تكن هناك عملية مستمعة
    pub fn on_interrupt(&mut self, irq: usize) -> Result<IrqFired, IrqError> {
        if irq >= MAX_IRQS { return Err(IrqError::OutOfBounds); }

        let entry = &mut self.entries[irq];
        if !entry.is_registered { return Err(IrqError::NotRegistered); }

        // حجب حتى ACK — يمنع تراكم المقاطعات
        entry.is_masked = true;

        Ok(IrqFired {
            slot:       entry.slot,
            signal_bit: entry.signal_bit,
        })
    }

    // ── التأكيد (ACK) ─────────────────────────────────────────────────

    /// فك حجب IRQ بعد انتهاء التعريف (SYS_IRQ_ACK)
    ///
    /// # الأخطاء
    /// - `OutOfBounds`   إذا كان `irq >= MAX_IRQS`
    /// - `NotRegistered` إذا لم تكن هناك عملية مستمعة
    pub fn ack(&mut self, irq: usize) -> Result<(), IrqError> {
        if irq >= MAX_IRQS { return Err(IrqError::OutOfBounds); }

        let entry = &mut self.entries[irq];
        if !entry.is_registered { return Err(IrqError::NotRegistered); }

        entry.is_masked = false; // unmask — جاهز لاستقبال المقاطعة القادمة
        Ok(())
    }

    // ── الاستعلام ─────────────────────────────────────────────────────

    /// هل المقاطعة مسجلة؟
    pub fn is_registered(&self, irq: usize) -> bool {
        irq < MAX_IRQS && self.entries[irq].is_registered
    }

    /// هل المقاطعة محجوبة؟
    pub fn is_masked(&self, irq: usize) -> bool {
        irq >= MAX_IRQS || self.entries[irq].is_masked
    }

    /// قراءة مدخل مباشرة (للاختبارات والـ Kani)
    pub fn entry(&self, irq: usize) -> Option<&IrqEntry> {
        if irq < MAX_IRQS { Some(&self.entries[irq]) } else { None }
    }
}

// ── نتيجة unregister_slot ─────────────────────────────────────────────

/// قائمة IRQ التي يجب حظرها عتادياً (ثابتة بلا alloc)
#[derive(Debug)]
pub struct UnregisterResult {
    pub irqs:  [u8; MAX_IRQS],
    pub count: usize,
}

impl UnregisterResult {
    const fn empty() -> Self {
        UnregisterResult { irqs: [0u8; MAX_IRQS], count: 0 }
    }

    /// شريحة IRQ التي يجب حظرها
    pub fn affected(&self) -> &[u8] {
        &self.irqs[..self.count]
    }
}
