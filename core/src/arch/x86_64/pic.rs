// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
/// # وحدة تحكم المقاطعات القابلة للبرمجة (8259 PIC)
///
/// ## لماذا إعادة التوجيه (Remap)?
/// الـ PIC افتراضياً يوجّه IRQ0-7 إلى vectors 8-15 — نفس نطاق
/// أخطاء المعالج (Double Fault=8, GPF=13). بدون إعادة التوجيه،
/// أول تيك تايمر يتصادم مع IDT entry لخطأ معالج حقيقي.
///
/// نعيد التوجيه لـ vectors 0x20-0x2F (32-47).

/// بداية vectors الـ Master PIC (IRQ 0-7)
pub const PIC1_OFFSET: u8 = 0x20; // 32
/// بداية vectors الـ Slave PIC (IRQ 8-15)
pub const PIC2_OFFSET: u8 = 0x28; // 40

/// vector رقم IRQ0 (Timer)
pub const TIMER_INTERRUPT_ID: u8 = PIC1_OFFSET;

// Ports
const PIC1_COMMAND: u16 = 0x20;
const PIC1_DATA: u16    = 0x21;
const PIC2_COMMAND: u16 = 0xA0;
const PIC2_DATA: u16    = 0xA1;

use super::io::{outb, inb};

/// تأخير قصير (I/O port 0x80 يُستخدم تقليدياً لهذا الغرض)
unsafe fn io_wait() {
    outb(0x80, 0);
}

/// إعادة برمجة الـ PIC
///
/// ICW1: Initialize + ICW4 needed
/// ICW2: Vector offset
/// ICW3: Master/Slave wiring
/// ICW4: 8086 mode
pub unsafe fn init() {
    // حفظ masks الحالية
    let mask1 = inb(PIC1_DATA);
    let mask2 = inb(PIC2_DATA);

    // ICW1: بدء التهيئة (cascade mode + ICW4 needed)
    outb(PIC1_COMMAND, 0x11); io_wait();
    outb(PIC2_COMMAND, 0x11); io_wait();

    // ICW2: Vector offsets
    outb(PIC1_DATA, PIC1_OFFSET); io_wait();  // Master: IRQ0 → vector 0x20
    outb(PIC2_DATA, PIC2_OFFSET); io_wait();  // Slave:  IRQ8 → vector 0x28

    // ICW3: Master/Slave wiring
    outb(PIC1_DATA, 0x04); io_wait();  // Slave on IRQ2 (bit 2)
    outb(PIC2_DATA, 0x02); io_wait();  // Slave cascade identity = 2

    // ICW4: 8086 mode
    outb(PIC1_DATA, 0x01); io_wait();
    outb(PIC2_DATA, 0x01); io_wait();

    // تفعيل IRQ0 (Timer) فقط — تعطيل البقية
    outb(PIC1_DATA, 0xFE);  // Master: كل شيء معطل ما عدا bit 0 (IRQ0)
    outb(PIC2_DATA, 0xFF);  // Slave: كل شيء معطل
}

/// إرسال EOI (End-Of-Interrupt) — 🔴 إلزامي بعد كل IRQ!
/// بدونه الـ PIC يعتبر المقاطعة "قيد المعالجة" ولا يرسل IRQs جديدة.
pub unsafe fn send_eoi(irq: u8) {
    if irq >= 8 {
        outb(PIC2_COMMAND, 0x20);  // Slave EOI
    }
    outb(PIC1_COMMAND, 0x20);      // Master EOI (دائماً)
}

/// تعطيل IRQ معين — يُستدعى بعد إرسال pulse لـ userspace
/// لا تتراكم المقاطعات قبل أن يُكملها الـ driver
pub unsafe fn mask_irq(irq: u8) {
    let n = irq & 15;
    if n < 8 {
        let m = inb(PIC1_DATA) | (1 << n);
        outb(PIC1_DATA, m);
    } else {
        let m = inb(PIC2_DATA) | (1 << (n - 8));
        outb(PIC2_DATA, m);
    }
}

/// تفعيل IRQ معين — يُستدعى عند SYS_IRQ_ACK من الـ driver
pub unsafe fn unmask_irq(irq: u8) {
    let n = irq & 15;
    if n < 8 {
        let m = inb(PIC1_DATA) & !(1 << n);
        outb(PIC1_DATA, m);
    } else {
        let m = inb(PIC2_DATA) & !(1 << (n - 8));
        outb(PIC2_DATA, m);
    }
}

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
