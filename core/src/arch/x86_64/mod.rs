// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.


//! x86_64 CPU ISA Layer — يُنفِّذ فقط بدائيات المعالج (GDT, IDT, MMU, Syscall, Context, SMP, Boot).
//! عتاد اللوحة (ACPI/APIC/IOAPIC/PIC/PIT/Serial/PS2) معزول في `core/src/platform/pc/`.

pub mod boot;
pub mod context;
pub mod cpu;
pub mod gdt;
pub mod idt;
pub mod mmu;
pub mod percpu;
pub mod smp;
pub mod syscall;

pub const ELF_MACHINE: u16 = 0x3E;
pub const ELF_REL_RELATIVE: u32 = qet4_elf::R_X86_64_RELATIVE;

pub unsafe fn early_init() {
    crate::platform::early_init();
}

pub unsafe fn init(kernel_stack: u64) {
    gdt::init(kernel_stack);
    crate::platform::pc::disable_legacy_pic();
    percpu::init(kernel_stack);
    syscall::init();
}

#[inline]
pub fn init_interrupts() {
    idt::init();
}

#[inline]
pub fn post_mm_init() {
    unsafe { cpu::pat_enable_write_combining(); }
    crate::serial_log!("[qet4] PAT[2]=WC active — FB pages mapped Write-Combining\n");
}

#[inline(always)]
pub unsafe fn unmap_boot_low_half() {
    boot::null_guard_unmap_zero_page();
}

#[inline(always)]
pub fn has_1gb_pages() -> bool {
    boot::has_1gb_pages()
}

pub unsafe fn init_smp(rsdp_phys: u64) {
    smp::init_smp(rsdp_phys);
}

#[inline]
pub fn cpu_count() -> usize {
    smp::cpu_count()
}

#[inline(always)]
pub fn current_logical_cpu_id() -> usize {
    percpu::fast_cpu_id()
}

#[inline]
pub fn get_ap_current_slot(cpu_id: usize) -> usize {
    unsafe {
        if cpu_id < percpu::MAX_CPUS {
            (*percpu::PER_CPU_DATA.get())[cpu_id].current_slot as usize
        } else {
            0
        }
    }
}

#[inline]
pub fn set_ap_current_slot(cpu_id: usize, slot: usize) {
    unsafe {
        if cpu_id < percpu::MAX_CPUS {
            (*percpu::PER_CPU_DATA.get())[cpu_id].current_slot = slot as u64;
        }
    }
}
