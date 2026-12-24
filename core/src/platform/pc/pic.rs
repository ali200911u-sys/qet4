// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # وحدة تحكم المقاطعات القابلة للبرمجة (8259 PIC)
///
/// ## لماذا إعادة التوجيه (Remap)?
/// الـ PIC افتراضياً يوجّه IRQ0-7 إلى vectors 8-15 — نفس نطاق
/// أخطاء المعالج (Double Fault=8, GPF=13). بدون إعادة التوجيه،
/// أول تيك تايمر يتصادم مع IDT entry لخطأ معالج حقيقي.
///
/// نعيد التوجيه لـ vectors 0x20-0x2F (32-47).

// Ports
const PIC1_COMMAND: u16 = 0x20;
const PIC2_COMMAND: u16 = 0xA0;

use super::io::{outb, inb};

// ── P104-fix: معالجة Spurious IRQs (7 و 15) ──────────────────────────────────
//
// وفق مواصفات Intel 8259A:
// - Spurious IRQ7: ضوضاء كهربائية على خطوط Master PIC → يُطلق Vector 0x27
//   الفحص: قراءة ISR للـ Master PIC. إذا كان البت 7 صفراً → Spurious → لا EOI
// - Spurious IRQ15: ضوضاء على خطوط Slave PIC → يُطلق Vector 0x2F
//   الفحص: قراءة ISR للـ Slave PIC. إذا كان البت 7 صفراً → Spurious
//   الإجراء: إرسال EOI للـ Master فقط (تحرير خط Cascade IRQ2) بدون EOI للـ Slave.
//
// إذا لم نُرسَل EOI للـ Master عند Spurious IRQ15:
//   خط Cascade (IRQ2) يبقى "In-Service" → يُجمّد جميع مقاطعات الـ Slave (IRQ8-15)!

/// إرسال OCW3 لطلب قراءة مسجل ISR من الـ PIC
/// OCW3 = 0x0B يطلب قراءة ISR (In-Service Register) عبر port COMMAND
#[inline]
unsafe fn read_pic_isr(command_port: u16) -> u8 {
    outb(command_port, 0x0B); // OCW3: قراءة ISR
    inb(command_port)
}

/// P104-fix: تحقق هل IRQ7 كاذب (Spurious) أم حقيقي
/// يقرأ ISR للـ Master PIC — إذا كان البت 7 صفراً → كاذب → لا نُرسل EOI
/// يعيد true إذا كانت المقاطعة حقيقية (نُتابع المعالجة العادية)
pub unsafe fn check_spurious_irq7() -> bool {
    let isr = read_pic_isr(PIC1_COMMAND);
    (isr & (1 << 7)) != 0 // true = حقيقية، false = كاذبة
}

/// P104-fix: تحقق هل IRQ15 كاذب (Spurious) أم حقيقي
/// يقرأ ISR للـ Slave PIC — إذا كان البت 7 صفراً → كاذب
/// في حالة Spurious IRQ15: نُرسل EOI للـ Master فقط (لتحرير خط Cascade)
/// يعيد true إذا كانت المقاطعة حقيقية (نُتابع المعالجة العادية)
pub unsafe fn check_spurious_irq15() -> bool {
    let isr = read_pic_isr(PIC2_COMMAND);
    if (isr & (1 << 7)) == 0 {
        // Spurious IRQ15 — نُرسل EOI للـ Master فقط لتحرير خط Cascade (IRQ2)
        outb(PIC1_COMMAND, 0x20); // Master EOI فقط
        return false; // كاذبة
    }
    true // حقيقية
}
