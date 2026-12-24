// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! RISC-V 64 UEFI Bootloader Architecture Backend (Sv39/Sv48, S-mode)

use super::KernelSegMap;
use crate::uefi_types::{EFI_SUCCESS, EfiBootServices};

pub const ELF_MACHINE: u16 = 0x00F3;      // EM_RISCV
pub const ELF_RELOC_RELATIVE: u32 = 3;    // R_RISCV_RELATIVE

pub unsafe fn verify_cpu_preflight() -> Result<u8, &'static str> {
    Ok(48)
}

#[inline(always)]
pub unsafe fn disable_interrupts() {
    core::arch::asm!("csrci sstatus, 2", options(nostack));
}

pub unsafe fn halt_forever() -> ! {
    disable_interrupts();
    loop {
        core::arch::asm!("wfi");
    }
}

pub unsafe fn setup_clean_boot_state() {}
pub unsafe fn serial_init() {}
#[inline(always)]
pub unsafe fn serial_write_byte(_b: u8) {}
pub unsafe fn serial_init_com2() {}
pub unsafe fn has_hw_random() -> bool { false }
pub unsafe fn try_hw_random() -> Option<u64> { None }

#[inline(always)]
pub unsafe fn read_cycle_counter() -> u64 {
    let val: u64;
    core::arch::asm!("rdtime {}", out(reg) val, options(nostack, nomem));
    val
}

unsafe fn alloc_zero_page(boot_sv: *mut EfiBootServices) -> Option<u64> {
    let mut paddr: u64 = 0xFFFF_FFFF;
    let s = ((*boot_sv).allocate_pages)(
        crate::uefi_types::AllocateType::AllocateMaxAddress,
        2,
        1,
        &mut paddr,
    );
    if s != EFI_SUCCESS || paddr == 0 { return None; }
    let p = paddr as *mut u64;
    for i in 0..512usize { p.add(i).write_volatile(0); }
    Some(paddr)
}

pub unsafe fn build_canonical_boot_tables(
    boot_sv: *mut EfiBootServices,
    _segs: &[KernelSegMap],
    _virt_base: u64,
    _phys_base: u64,
    _max_phys_gb: u64,
) -> u64 {
    alloc_zero_page(boot_sv).unwrap_or(0)
}

pub unsafe fn jump_to_kernel(
    entry_point: u64,
    stack_top:   u64,
    boot_info:   u64,
    root_table:  u64,
) -> ! {
    disable_interrupts();
    if root_table != 0 {
        let satp_val = (9u64 << 60) | (root_table >> 12);
        core::arch::asm!("csrw satp, {}; sfence.vma zero, zero", in(reg) satp_val, options(nostack));
    }
    core::arch::asm!(
        "andi sp, {sp_in}, -16",
        "mv a0, {bi}",
        "jr {entry}",
        sp_in = in(reg) stack_top,
        bi = in(reg) boot_info,
        entry = in(reg) entry_point,
        options(noreturn),
    );
}
