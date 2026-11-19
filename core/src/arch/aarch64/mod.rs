// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! # AArch64 Architecture Stubs
//!
//! ## ⚠️ P30-fix: حالة دعم AArch64 — UNIMPLEMENTED
//!
//! هذا المجلد يحتوي على stubs فارغة لمعمارية ARM64.
//! **لا يوجد أي تنفيذ فعلي** — النواة تعمل حصرياً على x86_64 حالياً.
//!
//! ### الوظائف غير المُنفَّذة:
//! - GICv3 Interrupt Controller (بديل APIC/PIC)
//! - PL011 UART Serial Driver
//! - TTBR0/TTBR1 MMU (بديل CR3/جداول الصفحات)
//! - VBAR_EL1 Exception Vector Table (بديل IDT)
//! - SMP via PSCI (بديل INIT/SIPI)
//!
//! ### للمساهمة في دعم AArch64:
//! ابدأ بـ `idt.rs` → `mmu.rs` → `mod.rs` وفق الخطوات الموثقة.

pub mod cpu;
pub mod mmu;
pub mod context;
pub mod keyboard;
pub mod idt;
pub mod serial;
pub mod vga_output;

pub use vga_output::VgaTextOutput;

/// رمز الآلة لـ ELF AArch64
pub const ELF_MACHINE: u16 = 0xB7;

/// عنوان VGA Text Mode Buffer — غير متوفر على ARM (P30: توضيح صريح)
pub const VGA_TEXT_BASE: usize = 0;

/// إرسال EOI للـ GIC
///
/// # ⚠️ P30-fix: غير مُنفَّذ
/// يتطلب تهيئة GICv2/v3 Driver وقراءة IAR ثم كتابة EOIR.
pub unsafe fn eoi(_irq: u8) {
    // P30-fix: todo!() استُبدل بـ loop+serial للوضوح — لا panic مجهول المصدر
    // على العتاد الحقيقي: اكتب GICC_EOIR بـ interrupt ID المقروء من GICC_IAR
    crate::serial_log!("[arm64] FATAL: eoi() not implemented — GICv3 driver required");
    loop { core::hint::spin_loop(); }
}

/// تهيئة مبكرة (UART)
///
/// # ⚠️ P30-fix: غير مُنفَّذ
/// يتطلب تهيئة PL011 UART أو UART0 عبر MMIO.
pub unsafe fn early_init() {
    crate::serial_log!("[arm64] FATAL: early_init() not implemented — PL011 UART driver required");
    loop { core::hint::spin_loop(); }
}

/// تهيئة كاملة (GIC + Timer + PerCPU)
///
/// # ⚠️ P30-fix: غير مُنفَّذ
/// يتطلب: GICv3 init + ARM Generic Timer + VBAR_EL1 + PerCPU tpidr_el1.
pub unsafe fn init(_kernel_stack: u64) {
    crate::serial_log!("[arm64] FATAL: init() not implemented — full ARM64 HAL required");
    loop { core::hint::spin_loop(); }
}
