// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
pub mod io;
pub mod cpu;
pub mod mmu;
pub mod keyboard;
pub mod idt;
pub mod context;
pub mod vga_output;
pub mod gdt;
pub mod pic;
pub mod pit;
pub mod percpu;
pub mod syscall;
pub mod serial;
pub mod boot;
pub mod acpi;   // ⑯ MADT parser
pub mod apic;   // ⑯ Local APIC driver
pub mod ioapic; // Phase 35-B: I/O APIC بدلاً من PIC 8259
pub mod smp;    // ⑯ AP boot sequence

pub use vga_output::VgaTextOutput;

/// رمز الآلة لـ ELF x86_64 — يُصدّر عبر arch::ELF_MACHINE
pub const ELF_MACHINE: u16 = 0x3E;

/// عنوان VGA Text Mode Buffer — x86 فقط
pub const VGA_TEXT_BASE: usize = 0xb8000;

/// إرسال EOI (End Of Interrupt) للمتحكم
/// Phase 35-B: LAPIC EOI فقط (I/O APIC لا يحتاج EOI منفصل)
pub unsafe fn eoi(_irq: u8) {
    // LAPIC EOI — إلزامي بعد كل مقاطعة (Timer, IRQ, IPI)
    apic::send_eoi();
}

/// إعادة تحميل LAPIC EOI فقط (لـ APIC Timer على APs)
pub unsafe fn lapic_eoi() {
    apic::send_eoi();
}

/// تهيئة مبكرة — قبل mm::init و IDT
/// Serial فقط: يسمح بـ serial_log! من أول سطر
pub unsafe fn early_init() {
    serial::Serial::init();
}

/// تهيئة كاملة — بعد mm::init و IDT
///
/// Phase 35-B: يُعدّ GDT → PIC (mask فقط) → APIC Timer → PerCPU → Syscall
/// PIT لم يعد يُستخدم — APIC Timer هو مصدر نبضات المجدول
///
/// ⚠️ لا تشمل IDT — يُنادى `interrupts::init()` قبلها!
/// ⚠️ لا تشمل `sched::init()` — يُنادى بعدها!
pub unsafe fn init(kernel_stack: u64) {
    gdt::init(kernel_stack);

    // Phase 35-B: نُهيئ PIC لإخماده (mask all) ثم نعتمد على APIC
    pic_disable_all();

    percpu::init(kernel_stack);
    // P59-fix: حُذفت تعليمة `swapgs` التي كانت تعكس قطبية GS على BSP فقط.
    // الثابت الموحد (BSP و APs معاً):
    //   Ring 0 (kernel): GS_BASE = &PerCpu → [gs:0] يقرأ kernel_rsp مباشرة ✅
    //   Ring 3 (user):   GS_BASE = 0,  KERNEL_GS_BASE = &PerCpu
    //   syscall_entry/interrupt entry: swapgs → GS_BASE=&PerCpu (kernel) ✅
    //   iretq/sysret/user_trampoline:  swapgs → GS_BASE=0 (user)      ✅
    // إزالة swapgs هنا يجعل percpu::init() تضبط GS_BASE=&PerCpu كما هو المطلوب
    // بدون قلب الحالة، متطابقاً مع init_ap() للأنوية الثانوية.
    syscall::init();
}

/// إخماد PIC 8259 تماماً — mask كل IRQs قبل تفعيل I/O APIC
/// نُبقيه موجوداً لأن بعض BIOS تحتاجه للإقلاع
unsafe fn pic_disable_all() {
    use io::{outb, inb};

    // ICW1: Initialize
    outb(0x20, 0x11);
    outb(0xA0, 0x11);
    // ICW2: Remap (نُبقيها لتجنب crash لو جاء interrupt قبل APIC)
    outb(0x21, 0x20); // Master: IRQ0 → 0x20
    outb(0xA1, 0x28); // Slave:  IRQ8 → 0x28
    // ICW3
    outb(0x21, 0x04);
    outb(0xA1, 0x02);
    // ICW4
    outb(0x21, 0x01);
    outb(0xA1, 0x01);
    // Mask ALL — I/O APIC يتولى المهمة
    outb(0x21, 0xFF);
    outb(0xA1, 0xFF);
}

/// تشغيل SMP — يُستدعى بعد init() وبعد sched::init()
/// Phase 35-B: يُهيئ APIC Timer بعد MADT parsing
///
/// # Safety
/// يرسل SIPIs ويكتب على عناوين فيزيائية خام.
pub unsafe fn init_smp(rsdp_phys: u64) {
    smp::init_smp(rsdp_phys);
}

/// عدد الأنوية النشطة (BSP + APs)
pub fn cpu_count() -> usize {
    smp::cpu_count()
}

