// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
// ── واجهة Architecture الموحّدة ────────────────────────
//
// بقية النواة تستورد من هنا فقط — لا arch::x86_64:: مباشرة

#[cfg(target_arch = "x86_64")]
pub mod x86_64;
#[cfg(target_arch = "x86_64")]
pub use x86_64 as current;

#[cfg(target_arch = "aarch64")]
pub mod aarch64;
#[cfg(target_arch = "aarch64")]
pub use aarch64 as current;

// ── واجهة CPU ────────────────────────────────────────────
pub use current::cpu::{irq_save, irq_restore, irq_enable, irq_disable, halt, idle, set_kernel_stack, user_trampoline};

// ── واجهة MMU ────────────────────────────────────────────
pub use current::mmu::{user_root, set_user_root, flush, fault_addr};

// ── واجهة المقاطعات ────────────────────────────────────
/// إرسال EOI — يُفوّض للمتحكم الخاص بالمعمارية (PIC/GIC)
pub unsafe fn eoi(irq: u8) { unsafe { current::eoi(irq) } }

/// إرسال LAPIC EOI فقط — للـ APIC Timer وIPI handlers على APs
pub unsafe fn lapic_eoi() { unsafe { current::lapic_eoi() } }

// ── واجهة SMP ────────────────────────────────────────────
/// تشغيل Application Processors — يُستدعى بعد sched::init()
pub unsafe fn init_smp(rsdp_phys: u64) { unsafe { current::init_smp(rsdp_phys); } }

/// عدد الأنوية النشطة (BSP + APs)
pub fn cpu_count() -> usize { current::cpu_count() }

/// رقم النواة الحالية (LAPIC ID)
#[inline]
pub fn current_cpu_id() -> u64 { unsafe { current::apic::current_cpu_id() as u64 } }

/// P122-fix: رقم النواة المنطقي الحالي (Logical CPU Index 0..MAX_CPUS-1)
/// يترجم Hardware LAPIC ID → Logical index عبر APIC_TO_LOGICAL table (P51-fix).
/// يجب استخدام هذه الدالة بدلاً من current_cpu_id() كفهرس في مصفوفات PER_CPU_DATA.
/// على المنصات التي APIC IDs غير متسلسلة (AMD EPYC, HyperThreading)، current_cpu_id()
/// قد تُعيد 2, 4, 8, ... بينما PER_CPU_DATA محجوزة بالفهارس المنطقية 0, 1, 2, ...
#[inline]
pub fn current_logical_cpu_id() -> usize {
    let hw_id = unsafe { current::apic::current_cpu_id() };
    current::smp::apic_id_to_logical(hw_id)
}

/// قراءة current_slot الخاص بـ AP من PerCpu (إصلاح P11)
/// يُستخدم من ap_schedule لتجنب CURRENT العالمي
#[inline]
pub fn get_ap_current_slot(cpu_id: usize) -> usize {
    unsafe {
        use current::percpu::PER_CPU_DATA;
        use current::acpi::MAX_CPUS;
        if cpu_id < MAX_CPUS {
            PER_CPU_DATA[cpu_id].current_slot as usize
        } else {
            0
        }
    }
}

/// تحديث current_slot الخاص بـ AP في PerCpu (إصلاح P11)
#[inline]
pub fn set_ap_current_slot(cpu_id: usize, slot: usize) {
    unsafe {
        use current::percpu::PER_CPU_DATA;
        use current::acpi::MAX_CPUS;
        if cpu_id < MAX_CPUS {
            PER_CPU_DATA[cpu_id].current_slot = slot as u64;
        }
    }
}


/// تهيئة مبكرة للمعمارية (Serial/UART) — بديل arch::current::early_init()
#[inline]
pub fn early_init() { unsafe { current::early_init(); } }

/// تهيئة المعمارية بعد heap (مكدسات النواة، TSS، percpu) — بديل arch::current::init()
#[inline]
pub unsafe fn init(kstack_top: u64) { unsafe { current::init(kstack_top); } }

/// تهيئة جدول المقاطعات — بديل arch::current::idt::init()
#[inline]
pub fn init_interrupts() { current::idt::init(); }

/// Early Boot Console — يُخفي اسم VgaTextOutput الخاص بـ x86
pub use current::VgaTextOutput as EarlyConsole;

/// Early Serial — يُخفي اسم arch::current::serial::Serial
pub use current::serial::Serial as EarlySerial;

// ── سياق المعمارية لكل عملية ────────────────────────────
pub use current::context::ArchContext;
pub use current::context::CpuContext;
pub use current::context::build_initial_context;

// ── ثوابت Architecture ──────────────────────────────────
pub const ELF_MACHINE: u16 = current::ELF_MACHINE;

