// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! AArch64 UEFI Bootloader Architecture Backend (ARMv8-A EL1/EL2, GIC/PL011)

use super::KernelSegMap;
use crate::uefi_types::{EFI_SUCCESS, EfiBootServices};

pub const ELF_MACHINE: u16 = 0x00B7;        // EM_AARCH64
pub const ELF_RELOC_RELATIVE: u32 = 1027;   // R_AARCH64_RELATIVE

pub unsafe fn verify_cpu_preflight() -> Result<u8, &'static str> {
    let mmfr0: u64;
    core::arch::asm!("mrs {}, id_aa64mmfr0_el1", out(reg) mmfr0, options(nostack, nomem));
    let pa_range = match mmfr0 & 0xF {
        0 => 32,
        1 => 36,
        2 => 40,
        3 => 42,
        4 => 44,
        5 => 48,
        6 => 52,
        _ => 40,
    };
    Ok(pa_range)
}

#[inline(always)]
pub unsafe fn disable_interrupts() {
    core::arch::asm!("msr daifset, #0xF", options(nostack, preserves_flags));
}

pub unsafe fn halt_forever() -> ! {
    disable_interrupts();
    loop {
        core::arch::asm!("wfi");
    }
}

pub unsafe fn setup_clean_boot_state() {
    // ARMv8 UEFI enters at EL1/EL2 with flat SCTLR/TCR configured; kernel sets VBAR/MAIR/TTBR.
}

pub unsafe fn serial_init() {}

#[inline(always)]
pub unsafe fn serial_write_byte(_b: u8) {
    // Safe fallback until UEFI ConOut / SPCR or FDT PL011 MMIO is probed cleanly.
}

pub unsafe fn serial_init_com2() {}

pub unsafe fn has_hw_random() -> bool {
    let isar0: u64;
    core::arch::asm!("mrs {}, id_aa64isar0_el0", out(reg) isar0, options(nostack, nomem));
    ((isar0 >> 60) & 0xF) != 0
}

pub unsafe fn try_hw_random() -> Option<u64> {
    if !has_hw_random() {
        return None;
    }
    let val: u64;
    let ok: u64;
    // RNDR system register encoding (S3_3_C2_C4_0); nzcv bit Z=0 means valid entropy
    core::arch::asm!(
        "mrs {v}, s3_3_c2_c4_0",
        "cset {ok}, ne",
        v = out(reg) val,
        ok = out(reg) ok,
        options(nostack),
    );
    if ok != 0 { Some(val) } else { None }
}

#[inline(always)]
pub unsafe fn read_cycle_counter() -> u64 {
    let cnt: u64;
    core::arch::asm!("mrs {}, cntvct_el0", out(reg) cnt, options(nostack, nomem));
    cnt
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
    segs: &[KernelSegMap],
    virt_base: u64,
    phys_base: u64,
    _max_phys_gb: u64,
) -> u64 {
    let l0 = match alloc_zero_page(boot_sv) { Some(p) => p, None => return 0 };
    if phys_base == 0 || segs.is_empty() { return l0; }

    // Map kernel 4KB W^X pages in 4-level L0->L1->L2->L3 table for TTBR1/TTBR0 handover
    const DESC_TABLE: u64 = 0b11;
    const AF: u64 = 1 << 10;
    const AP_RO: u64 = 1 << 7;
    const UXN: u64 = 1 << 54;
    const PXN: u64 = 1 << 53;
    const PHYS_MASK: u64 = 0x0000_FFFF_FFFF_F000;

    let l0_p = l0 as *mut u64;
    for seg in segs {
        if seg.phys == 0 || seg.size == 0 { continue; }
        let off = match seg.phys.checked_sub(phys_base) { Some(v) => v, None => continue };
        let vstart = virt_base.wrapping_add(off);
        let is_write = (seg.flags & 0x02) != 0;
        let is_exec  = (seg.flags & 0x04) != 0;
        let attr = 0b11 | AF
            | if is_write { 0 } else { AP_RO }
            | UXN
            | if is_exec && !is_write { 0 } else { PXN };

        let pages = (seg.size + 0xFFF) / 0x1000;
        for pg in 0..pages {
            let p = seg.phys + pg * 0x1000;
            let v = vstart + pg * 0x1000;
            let i0 = ((v >> 39) & 0x1FF) as usize;
            let i1 = ((v >> 30) & 0x1FF) as usize;
            let i2 = ((v >> 21) & 0x1FF) as usize;
            let i3 = ((v >> 12) & 0x1FF) as usize;

            let l1 = if (*l0_p.add(i0) & 1) != 0 { *l0_p.add(i0) & PHYS_MASK } else {
                match alloc_zero_page(boot_sv) { Some(t) => { l0_p.add(i0).write_volatile(t | DESC_TABLE); t } None => return 0 }
            };
            let l1_p = l1 as *mut u64;
            let l2 = if (*l1_p.add(i1) & 1) != 0 { *l1_p.add(i1) & PHYS_MASK } else {
                match alloc_zero_page(boot_sv) { Some(t) => { l1_p.add(i1).write_volatile(t | DESC_TABLE); t } None => return 0 }
            };
            let l2_p = l2 as *mut u64;
            let l3 = if (*l2_p.add(i2) & 1) != 0 { *l2_p.add(i2) & PHYS_MASK } else {
                match alloc_zero_page(boot_sv) { Some(t) => { l2_p.add(i2).write_volatile(t | DESC_TABLE); t } None => return 0 }
            };
            let l3_p = l3 as *mut u64;
            l3_p.add(i3).write_volatile((p & PHYS_MASK) | attr);
        }
    }
    l0
}

pub unsafe fn jump_to_kernel(
    entry_point: u64,
    stack_top:   u64,
    boot_info:   u64,
    root_table:  u64,
) -> ! {
    disable_interrupts();
    if root_table != 0 {
        core::arch::asm!(
            "msr ttbr1_el1, {rt}",
            "isb",
            rt = in(reg) root_table,
            options(nostack),
        );
    }
    let sp_aligned = stack_top & !0xFu64;
    core::arch::asm!(
        "mov sp, {sp_in}",
        "mov x0, {bi}",
        "br {entry}",
        sp_in = in(reg) sp_aligned,
        bi = in(reg) boot_info,
        entry = in(reg) entry_point,
        options(noreturn),
    );
}
