// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! CPU primitives — RISC-V 64 (RV64GC Supervisor Mode S-mode)

#[derive(Debug)]
pub struct CpuFeatures {
    pub has_apic:   bool,
    pub has_fxsave: bool,
    pub has_nx:     bool,
    pub has_x2apic: bool,
}

pub unsafe fn cpu_preflight() -> CpuFeatures {
    // تفعيل FS (bits[14:13]=Initial) في sstatus لدعم الفاصلة العائمة D/F
    let fs_bits: u64 = 1 << 13;
    core::arch::asm!("csrs sstatus, {0}", in(reg) fs_bits, options(nostack));

    CpuFeatures {
        has_apic: false,
        has_fxsave: true,
        has_nx: true,
        has_x2apic: false,
    }
}

#[inline(always)]
pub unsafe fn irq_save() -> usize {
    let sstatus: u64;
    core::arch::asm!("csrrci {0}, sstatus, 2", out(reg) sstatus, options(nostack));
    ((sstatus >> 1) & 1) as usize // bit 1 = SIE
}

#[inline(always)]
pub unsafe fn irq_restore(was_enabled: usize) {
    if was_enabled != 0 {
        core::arch::asm!("csrsi sstatus, 2", options(nostack));
    }
}

#[inline(always)]
pub unsafe fn irq_enable() {
    core::arch::asm!("csrsi sstatus, 2", options(nostack));
}

#[inline(always)]
pub unsafe fn halt() {
    core::arch::asm!("wfi", options(nostack));
}

#[inline(always)]
pub unsafe fn idle() {
    core::arch::asm!("csrsi sstatus, 2; wfi", options(nostack));
}

#[inline(always)]
pub fn memory_barrier() {
    unsafe { core::arch::asm!("fence iorw, iorw", options(nostack)); }
}

#[inline(always)]
pub unsafe fn user_access_begin() {
    // sstatus.SUM (bit 18): يسمح للمشرف بالوصول المؤقت لصفحات U=1
    let sum: u64 = 1 << 18;
    core::arch::asm!("csrs sstatus, {0}", in(reg) sum, options(nostack));
}

#[inline(always)]
pub unsafe fn user_access_end() {
    let sum: u64 = 1 << 18;
    core::arch::asm!("csrc sstatus, {0}", in(reg) sum, options(nostack));
}

#[inline(always)]
pub unsafe fn speculation_barrier() {
    core::arch::asm!("fence rw, rw", options(nostack));
}

#[inline(always)]
pub fn read_timestamp() -> u64 {
    let t: u64;
    unsafe { core::arch::asm!("rdtime {0}", out(reg) t, options(nostack, nomem)); }
    t
}

#[inline(always)]
pub fn current_task_slot() -> usize {
    let cpu = super::current_logical_cpu_id();
    super::get_ap_current_slot(cpu)
}

pub unsafe fn set_kernel_stack(top: u64) {
    if top != 0 {
        core::arch::asm!("csrw sscratch, {0}", in(reg) top, options(nostack));
    }
}

#[inline(always)]
pub unsafe fn write_tls_base(base: u64) {
    core::arch::asm!("mv tp, {0}", in(reg) base, options(nostack));
}

pub unsafe fn hw_random_u64() -> Option<u64> { None }
pub unsafe fn hw_seed_u64() -> Option<u64> { None }
pub unsafe fn init_dma_cache_attrs() {}

#[unsafe(naked)]
pub unsafe extern "C" fn user_trampoline() -> ! {
    // s0 = user PC (sepc), s1 = user SP
    core::arch::naked_asm!(
        "call {finish_switch}",
        "csrw sepc, s0",
        "mv sp, s1",
        "li t0, 1 << 5",    // SPIE=1, SPP=0 (User mode)
        "csrs sstatus, t0",
        "li t0, 1 << 8",
        "csrc sstatus, t0", // SPP=0
        "li ra, 0", "li gp, 0",
        "li t0, 0", "li t1, 0", "li t2, 0",
        "li s0, 0", "li s1, 0",
        "li a0, 0", "li a1, 0", "li a2, 0", "li a3, 0",
        "li a4, 0", "li a5, 0", "li a6, 0", "li a7, 0",
        "sret",
        finish_switch = sym crate::sched::finish_task_switch,
    );
}
