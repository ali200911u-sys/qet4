// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! Task & FPU Context — AArch64 (callee-saved x19..x30 + sp + FPSIMD)

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct CpuContext {
    pub x19: u64,
    pub x20: u64,
    pub x21: u64,
    pub x22: u64,
    pub x23: u64,
    pub x24: u64,
    pub x25: u64,
    pub x26: u64,
    pub x27: u64,
    pub x28: u64,
    pub x29: u64,
    pub x30: u64,
    pub rsp: u64, // Stack Pointer (اسم موحد للتوافق مع TaskContext.rsp)
}

impl CpuContext {
    pub const fn zero() -> Self {
        Self {
            x19: 0, x20: 0, x21: 0, x22: 0, x23: 0, x24: 0,
            x25: 0, x26: 0, x27: 0, x28: 0, x29: 0, x30: 0,
            rsp: 0,
        }
    }
}

#[repr(C, align(16))]
pub struct ArchContext {
    _fpsimd: [u8; 528],
}

impl ArchContext {
    pub const fn zeroed() -> Self {
        Self { _fpsimd: [0u8; 528] }
    }
    pub fn save_ptr(&mut self) -> *mut u8 { self._fpsimd.as_mut_ptr() }
    pub fn restore_ptr(&self) -> *const u8 { self._fpsimd.as_ptr() }
}

pub unsafe fn init_fpu_subsystem() {
    let _ = super::cpu::cpu_preflight();
}

pub unsafe fn build_initial_context(
    kstack_top: u64,
    _kstack_top_phys: u64,
    entry_point: u64,
    user_stack_top: u64,
) -> CpuContext {
    let mut ctx = CpuContext::zero();
    ctx.x19 = entry_point;
    ctx.x20 = user_stack_top;
    ctx.x30 = super::cpu::user_trampoline as *const () as u64;
    ctx.rsp = kstack_top;
    ctx
}

#[unsafe(naked)]
pub unsafe extern "C" fn switch_to_light(
    prev_sp_ptr: *mut u64,
    next_sp: u64,
    next_root: u64,
) {
    // x0 = prev_sp_ptr, x1 = next_sp, x2 = next_root
    core::arch::naked_asm!(
        "sub sp, sp, #96",
        "stp x19, x20, [sp, #0]",
        "stp x21, x22, [sp, #16]",
        "stp x23, x24, [sp, #32]",
        "stp x25, x26, [sp, #48]",
        "stp x27, x28, [sp, #64]",
        "stp x29, x30, [sp, #80]",
        "mov x9, sp",
        "str x9, [x0]",
        "mov sp, x1",
        "mrs x9, ttbr0_el1",
        "cmp x9, x2",
        "b.eq 1f",
        "msr ttbr0_el1, x2",
        "tlbi vmalle1is",
        "dsb ish",
        "isb",
        "1:",
        "ldp x19, x20, [sp, #0]",
        "ldp x21, x22, [sp, #16]",
        "ldp x23, x24, [sp, #32]",
        "ldp x25, x26, [sp, #48]",
        "ldp x27, x28, [sp, #64]",
        "ldp x29, x30, [sp, #80]",
        "add sp, sp, #96",
        "ret",
    );
}

#[inline(always)]
pub unsafe fn context_switch(
    old_rsp_ptr: *mut u64,
    new_rsp: u64,
    new_root: u64,
    _new_kstack: u64,
    _old_xstate: *mut u8,
    _new_xstate: *const u8,
) {
    switch_to_light(old_rsp_ptr, new_rsp, new_root);
}

#[inline(always)]
pub fn apply_signal_restore(
    ctx: &mut CpuContext,
    sp: u64,
    pc: u64,
    _flags: u64,
    callee_regs: &[u64; 6],
) {
    ctx.x19 = pc;
    ctx.x20 = sp;
    ctx.x21 = callee_regs[0];
    ctx.x22 = callee_regs[1];
    ctx.x23 = callee_regs[2];
    ctx.x24 = callee_regs[3];
    ctx.x25 = callee_regs[4];
    ctx.x26 = callee_regs[5];
    ctx.rsp = sp;
}

static AP_DUMMY_ARCH_CTX: crate::sync::SyncCell<[ArchContext; 8]> =
    crate::sync::SyncCell::new([
        ArchContext::zeroed(), ArchContext::zeroed(), ArchContext::zeroed(), ArchContext::zeroed(),
        ArchContext::zeroed(), ArchContext::zeroed(), ArchContext::zeroed(), ArchContext::zeroed(),
    ]);

#[inline(always)]
pub unsafe fn dummy_arch_ctx_save_ptr(cpu_id: usize) -> *mut u8 {
    (*AP_DUMMY_ARCH_CTX.get())[cpu_id.min(7)].save_ptr()
}
