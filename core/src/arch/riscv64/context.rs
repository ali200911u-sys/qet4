// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! Task & FPU Context — RISC-V 64 (ra, s0..s11, sp)

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct CpuContext {
    pub ra:  u64,
    pub s0:  u64,
    pub s1:  u64,
    pub s2:  u64,
    pub s3:  u64,
    pub s4:  u64,
    pub s5:  u64,
    pub s6:  u64,
    pub s7:  u64,
    pub s8:  u64,
    pub s9:  u64,
    pub s10: u64,
    pub s11: u64,
    pub rsp: u64, // Stack Pointer
}

impl CpuContext {
    pub const fn zero() -> Self {
        Self {
            ra: 0, s0: 0, s1: 0, s2: 0, s3: 0, s4: 0, s5: 0,
            s6: 0, s7: 0, s8: 0, s9: 0, s10: 0, s11: 0, rsp: 0,
        }
    }
}

#[repr(C, align(16))]
pub struct ArchContext {
    _fpregs: [u64; 33], // f0..f31 + fcsr
}

impl ArchContext {
    pub const fn zeroed() -> Self { Self { _fpregs: [0u64; 33] } }
    pub fn save_ptr(&mut self) -> *mut u8 { self._fpregs.as_mut_ptr() as *mut u8 }
    pub fn restore_ptr(&self) -> *const u8 { self._fpregs.as_ptr() as *const u8 }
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
    ctx.s0 = entry_point;
    ctx.s1 = user_stack_top;
    ctx.ra = super::cpu::user_trampoline as *const () as u64;
    ctx.rsp = kstack_top;
    ctx
}

#[unsafe(naked)]
pub unsafe extern "C" fn switch_to_light(
    prev_sp_ptr: *mut u64,
    next_sp: u64,
    next_root: u64,
) {
    // a0 = prev_sp_ptr, a1 = next_sp, a2 = next_root (phys)
    core::arch::naked_asm!(
        "addi sp, sp, -112",
        "sd ra,  0(sp)",
        "sd s0,  8(sp)",
        "sd s1,  16(sp)",
        "sd s2,  24(sp)",
        "sd s3,  32(sp)",
        "sd s4,  40(sp)",
        "sd s5,  48(sp)",
        "sd s6,  56(sp)",
        "sd s7,  64(sp)",
        "sd s8,  72(sp)",
        "sd s9,  80(sp)",
        "sd s10, 88(sp)",
        "sd s11, 96(sp)",
        "sd sp, 0(a0)",
        "mv sp, a1",
        "srli t0, a2, 12",
        "li t1, 9 << 60",
        "or t0, t0, t1",
        "csrr t2, satp",
        "beq t2, t0, 1f",
        "csrw satp, t0",
        "sfence.vma zero, zero",
        "1:",
        "ld ra,  0(sp)",
        "ld s0,  8(sp)",
        "ld s1,  16(sp)",
        "ld s2,  24(sp)",
        "ld s3,  32(sp)",
        "ld s4,  40(sp)",
        "ld s5,  48(sp)",
        "ld s6,  56(sp)",
        "ld s7,  64(sp)",
        "ld s8,  72(sp)",
        "ld s9,  80(sp)",
        "ld s10, 88(sp)",
        "ld s11, 96(sp)",
        "addi sp, sp, 112",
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
    ctx.s0 = pc;
    ctx.s1 = sp;
    ctx.s2 = callee_regs[0];
    ctx.s3 = callee_regs[1];
    ctx.s4 = callee_regs[2];
    ctx.s5 = callee_regs[3];
    ctx.s6 = callee_regs[4];
    ctx.s7 = callee_regs[5];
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
