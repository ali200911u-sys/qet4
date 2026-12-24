// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! CPU primitives — AArch64 (ARMv8-A EL1)

#[derive(Debug)]
pub struct CpuFeatures {
    pub has_apic:   bool,
    pub has_fxsave: bool,
    pub has_nx:     bool,
    pub has_x2apic: bool,
}

pub unsafe fn cpu_preflight() -> CpuFeatures {
    // تفعيل معالج الفاصلة العائمة NEON/FPSIMD (CPACR_EL1.FPEN = 0b11 @ bits[21:20])
    let mut cpacr: u64;
    core::arch::asm!("mrs {0}, cpacr_el1", out(reg) cpacr, options(nostack));
    cpacr |= 0b11 << 20;
    core::arch::asm!("msr cpacr_el1, {0}; isb", in(reg) cpacr, options(nostack));

    CpuFeatures {
        has_apic: false,
        has_fxsave: true,
        has_nx: true, // UXN/PXN supported natively in ARMv8 Stage-1
        has_x2apic: false,
    }
}

#[inline(always)]
pub unsafe fn irq_save() -> usize {
    let daif: u64;
    core::arch::asm!("mrs {0}, daif; msr daifset, #2", out(reg) daif, options(nostack));
    ((daif >> 7) & 1) as usize // 1 = was masked, 0 = was enabled
}

#[inline(always)]
pub unsafe fn irq_restore(was_masked: usize) {
    if was_masked == 0 {
        core::arch::asm!("msr daifclr, #2", options(nostack));
    }
}

#[inline(always)]
pub unsafe fn irq_enable() {
    core::arch::asm!("msr daifclr, #2", options(nostack));
}

#[inline(always)]
pub unsafe fn halt() {
    core::arch::asm!("wfi", options(nostack));
}

#[inline(always)]
pub unsafe fn idle() {
    core::arch::asm!("msr daifclr, #2; wfi", options(nostack));
}

#[inline(always)]
pub fn memory_barrier() {
    unsafe { core::arch::asm!("dsb sy", options(nostack)); }
}

#[inline(always)]
pub unsafe fn user_access_begin() {}

#[inline(always)]
pub unsafe fn user_access_end() {}

#[inline(always)]
pub unsafe fn speculation_barrier() {
    core::arch::asm!("dsb sy; isb", options(nostack));
}

#[inline(always)]
pub fn read_timestamp() -> u64 {
    let cnt: u64;
    unsafe { core::arch::asm!("mrs {0}, cntvct_el0", out(reg) cnt, options(nostack, nomem)); }
    cnt
}

#[inline(always)]
pub fn current_task_slot() -> usize {
    let cpu = super::current_logical_cpu_id();
    super::get_ap_current_slot(cpu)
}

pub unsafe fn set_kernel_stack(top: u64) {
    if top != 0 {
        core::arch::asm!("msr tpidr_el1, {0}", in(reg) top, options(nostack));
    }
}

#[inline(always)]
pub unsafe fn write_tls_base(base: u64) {
    core::arch::asm!("msr tpidr_el0, {0}", in(reg) base, options(nostack));
}

pub unsafe fn hw_random_u64() -> Option<u64> { None }
pub unsafe fn hw_seed_u64() -> Option<u64> { None }
pub unsafe fn init_dma_cache_attrs() {}

#[unsafe(naked)]
pub unsafe extern "C" fn user_trampoline() -> ! {
    // x19 = user PC (elr_el1), x20 = user SP (sp_el0) — موضوعة من build_initial_context
    core::arch::naked_asm!(
        "bl {finish_switch}",
        "msr elr_el1, x19",
        "msr sp_el0, x20",
        "msr spsr_el1, xzr", // EL0t, IRQ/FIQ unmasked
        "mov x0, xzr",  "mov x1, xzr",  "mov x2, xzr",  "mov x3, xzr",
        "mov x4, xzr",  "mov x5, xzr",  "mov x6, xzr",  "mov x7, xzr",
        "mov x19, xzr", "mov x20, xzr", "mov x29, xzr", "mov x30, xzr",
        "eret",
        finish_switch = sym crate::sched::finish_task_switch,
    );
}
