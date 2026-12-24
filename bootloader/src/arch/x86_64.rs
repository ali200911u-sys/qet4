// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! x86_64 UEFI Bootloader Architecture Backend (GDT, CPUID, COM1/COM2, PML4/HHDM>4GB, Higher-Half Jump)

use super::KernelSegMap;
use crate::uefi_types::{EFI_SUCCESS, EfiBootServices};

pub const ELF_MACHINE: u16 = 0x003E;        // EM_X86_64
pub const ELF_RELOC_RELATIVE: u32 = 8;      // R_X86_64_RELATIVE

#[repr(C, align(8))]
struct AlignedGdt([u64; 3]);
static BOOT_GDT: AlignedGdt = AlignedGdt([
    0x0000_0000_0000_0000,
    0x0020_9A00_0000_0000, // 0x08: 64-bit Kernel Code
    0x0000_9200_0000_0000, // 0x10: 64-bit Kernel Data
]);

#[repr(C, packed)]
struct GdtDescriptor {
    limit: u16,
    base:  u64,
}

#[inline]
pub(crate) unsafe fn raw_cpuid(leaf: u32, sub_leaf: u32) -> (u32, u32, u32, u32) {
    let eax: u32; let ebx: u32; let ecx: u32; let edx: u32;
    core::arch::asm!(
        "xchg {rbx_save:r}, rbx",
        "cpuid",
        "xchg {rbx_save:r}, rbx",
        inout("eax") leaf => eax,
        inout("ecx") sub_leaf => ecx,
        out("edx") edx,
        rbx_save = out(reg) ebx,
    );
    (eax, ebx, ecx, edx)
}

pub unsafe fn verify_cpu_preflight() -> Result<u8, &'static str> {
    let (max_ext, _, _, _) = raw_cpuid(0x8000_0000, 0);
    if max_ext < 0x8000_0001 {
        return Err("CPU: CPUID extended leaves not supported");
    }

    let (_, _, _, edx1) = raw_cpuid(0x8000_0001, 0);
    if edx1 & (1 << 29) == 0 {
        return Err("CPU: Long Mode (64-bit) not supported");
    }
    if edx1 & (1 << 20) == 0 {
        return Err("CPU: NX/XD bit not supported (required for W^X)");
    }

    let (_, _, ecx01, _) = raw_cpuid(0x0000_0001, 0);
    if ecx01 & (1 << 13) == 0 {
        return Err("CPU: CMPXCHG16B not supported");
    }

    if max_ext >= 0x8000_0007 {
        let (_, _, _, edx7) = raw_cpuid(0x8000_0007, 0);
        if edx7 & (1 << 8) == 0 {
            crate::early_log("[cpu] warning: Invariant TSC not detected\r\n");
        }
    }

    let max_phy_addr = if max_ext >= 0x8000_0008 {
        let (eax8, _, _, _) = raw_cpuid(0x8000_0008, 0);
        (eax8 & 0xFF) as u8
    } else {
        36u8
    };

    Ok(max_phy_addr)
}

#[inline(always)]
pub unsafe fn disable_interrupts() {
    core::arch::asm!("cli", options(nostack, preserves_flags));
}

pub unsafe fn halt_forever() -> ! {
    loop {
        core::arch::asm!("cli; hlt");
    }
}

pub unsafe fn setup_clean_boot_state() {
    let gdtr = GdtDescriptor {
        limit: (core::mem::size_of_val(&BOOT_GDT) - 1) as u16,
        base:  BOOT_GDT.0.as_ptr() as u64,
    };

    core::arch::asm!(
        "lgdt [{gdtr}]",
        "mov {ax:x}, 0x10",
        "mov ds, {ax:x}",
        "mov es, {ax:x}",
        "mov ss, {ax:x}",
        "xor {ax:x}, {ax:x}",
        "mov fs, {ax:x}",
        "mov gs, {ax:x}",
        "lea {tmp}, [rip + 2f]",
        "push 0x08",
        "push {tmp}",
        ".byte 0x48, 0xCB",
        "2:",
        gdtr = in(reg) &gdtr,
        ax   = out(reg) _,
        tmp  = out(reg) _,
    );
}

// ── Serial COM1 (0x3F8) + COM2 Fallback (0x2F8) ──────────────────────────────

pub unsafe fn serial_init() {
    core::arch::asm!(
        "mov dx, 0x3F9; mov al, 0x00; out dx, al",
        "mov dx, 0x3FB; mov al, 0x80; out dx, al",
        "mov dx, 0x3F8; mov al, 0x01; out dx, al",
        "mov dx, 0x3F9; mov al, 0x00; out dx, al",
        "mov dx, 0x3FB; mov al, 0x03; out dx, al",
        "mov dx, 0x3FC; mov al, 0x03; out dx, al",
        out("dx") _,
        out("al") _,
    );
}

#[inline(always)]
pub unsafe fn serial_write_byte(b: u8) {
    loop {
        let ready: u8;
        core::arch::asm!(
            "mov dx, 0x3FD; in al, dx",
            out("al") ready, out("dx") _,
        );
        if ready & 0x20 != 0 { break; }
    }
    core::arch::asm!(
        "mov dx, 0x3F8; out dx, al",
        in("al") b, out("dx") _,
    );
}

const COM2_BASE: u16 = 0x2F8;

pub unsafe fn serial_init_com2() {
    core::arch::asm!(
        "mov dx, {base_irq}; mov al, 0x00; out dx, al",
        "mov dx, {base_lcr}; mov al, 0x80; out dx, al",
        "mov dx, {base};     mov al, 0x01; out dx, al",
        "mov dx, {base_irq}; mov al, 0x00; out dx, al",
        "mov dx, {base_lcr}; mov al, 0x03; out dx, al",
        "mov dx, {base_fcr}; mov al, 0xC7; out dx, al",
        "mov dx, {base_mcr}; mov al, 0x03; out dx, al",
        base     = const COM2_BASE,
        base_irq = const COM2_BASE + 1,
        base_lcr = const COM2_BASE + 3,
        base_fcr = const COM2_BASE + 2,
        base_mcr = const COM2_BASE + 4,
        out("dx") _, out("al") _,
    );
    crate::early_log("[serial] COM2 initialized (115200 8N1 FIFO)\r\n");
}

// ── Hardware RNG & Timestamp ─────────────────────────────────────────────────

#[inline]
unsafe fn cpu_has_rdrand() -> bool {
    let (max_leaf, _, _, _) = raw_cpuid(0, 0);
    if max_leaf < 1 { return false; }
    let (_, _, ecx, _) = raw_cpuid(1, 0);
    (ecx & (1 << 30)) != 0
}

#[inline]
unsafe fn cpu_has_rdseed() -> bool {
    let (max_leaf, _, _, _) = raw_cpuid(0, 0);
    if max_leaf < 7 { return false; }
    let (_, ebx, _, _) = raw_cpuid(7, 0);
    (ebx & (1 << 18)) != 0
}

pub unsafe fn has_hw_random() -> bool {
    cpu_has_rdrand() || cpu_has_rdseed()
}

pub unsafe fn try_hw_random() -> Option<u64> {
    if cpu_has_rdseed() {
        for _ in 0..16u32 {
            let val: u64;
            let ok: u8;
            core::arch::asm!("rdseed {v}; setc {c}", v = out(reg) val, c = out(reg_byte) ok);
            if ok != 0 { return Some(val); }
            core::hint::spin_loop();
        }
    }
    if cpu_has_rdrand() {
        for _ in 0..10u32 {
            let val: u64;
            let ok: u8;
            core::arch::asm!("rdrand {v}; setc {c}", v = out(reg) val, c = out(reg_byte) ok);
            if ok != 0 { return Some(val); }
            core::hint::spin_loop();
        }
    }
    None
}

#[inline]
pub unsafe fn read_cycle_counter() -> u64 {
    let lo: u32;
    let hi: u32;
    core::arch::asm!(
        "rdtsc",
        out("eax") lo,
        out("edx") hi,
        options(nomem, nostack, preserves_flags),
    );
    ((hi as u64) << 32) | (lo as u64)
}

// ── Canonical Higher-Half PML4 + Dynamic HHDM (>4GB) + 4KB W^X ───────────────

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

#[inline(always)]
unsafe fn has_1gb_pages() -> bool {
    let (max_ext, _, _, _) = raw_cpuid(0x8000_0000, 0);
    if max_ext < 0x8000_0001 { return false; }
    let (_, _, _, edx) = raw_cpuid(0x8000_0001, 0);
    (edx & (1 << 26)) != 0
}

pub unsafe fn build_canonical_boot_tables(
    boot_sv: *mut EfiBootServices,
    segs: &[KernelSegMap],
    virt_base: u64,
    phys_base: u64,
    max_phys_gb: u64,
) -> u64 {
    let has_1gb = has_1gb_pages();

    const PTE_P_W: u64 = 0x03;
    const PTE_HUGE: u64 = 0x83;

    let pml4      = match alloc_zero_page(boot_sv) { Some(p) => p, None => return 0 };
    let pdpt_low  = match alloc_zero_page(boot_sv) { Some(p) => p, None => return 0 };
    let pdpt_dpm  = match alloc_zero_page(boot_sv) { Some(p) => p, None => return 0 };
    let pdpt_kern = match alloc_zero_page(boot_sv) { Some(p) => p, None => return 0 };

    let pml4_p  = pml4 as *mut u64;
    let pdpt_lp = pdpt_low as *mut u64;
    let pdpt_dp = pdpt_dpm as *mut u64;

    if has_1gb {
        for i in 0u64..4 {
            pdpt_lp.add(i as usize).write_volatile(i * 0x4000_0000 | PTE_HUGE);
        }
        // Full 512GB Direct Physical Map (HHDM > 4GB supported automatically)
        for i in 0u64..512 {
            pdpt_dp.add(i as usize).write_volatile(i * 0x4000_0000 | PTE_HUGE);
        }
        crate::early_log("[pml4] 1GB pages mode: identity=0..4GB, HHDM=0..512GB\r\n");
    } else {
        crate::early_log("[pml4] PDPE1GB not supported — using dynamic 2MB HHDM fallback\r\n");
        let build_pd_1gb = |boot_sv: *mut EfiBootServices, base: u64| -> Option<u64> {
            let pd = alloc_zero_page(boot_sv)?;
            let pd_p = pd as *mut u64;
            for i in 0u64..512 {
                pd_p.add(i as usize).write_volatile(base + i * 0x20_0000 | PTE_HUGE);
            }
            Some(pd)
        };
        for gb in 0u64..4 {
            if let Some(pd) = build_pd_1gb(boot_sv, gb * 0x4000_0000) {
                pdpt_lp.add(gb as usize).write_volatile(pd | PTE_P_W);
            } else { return 0; }
        }
        // Dynamically map 0..max(4GB, detected physical RAM) up to 64GB in 2MB fallback
        let dpm_gbs = max_phys_gb.clamp(4, 64);
        for gb in 0u64..dpm_gbs {
            if let Some(pd) = build_pd_1gb(boot_sv, gb * 0x4000_0000) {
                pdpt_dp.add(gb as usize).write_volatile(pd | PTE_P_W);
            } else { return 0; }
        }
    }

    pml4_p.add(0).write_volatile(pdpt_low | PTE_P_W);
    pml4_p.add(256).write_volatile(pdpt_dpm | PTE_P_W);
    pml4_p.add(511).write_volatile(pdpt_kern | PTE_P_W);

    if !add_kernel_4kb_wx_to_pml4(boot_sv, pml4, segs, virt_base, phys_base) {
        crate::early_log("[pml4] FATAL: 4KB W^X mapping failed — halting\r\n");
        return 0;
    }

    pml4
}

unsafe fn add_kernel_4kb_wx_to_pml4(
    boot_sv:   *mut EfiBootServices,
    pml4_addr: u64,
    segs:      &[KernelSegMap],
    virt_base: u64,
    phys_base: u64,
) -> bool {
    if segs.is_empty() || phys_base == 0 { return true; }

    const P:    u64 = 1;
    const WRIT: u64 = 1 << 1;
    const NX:   u64 = 1 << 63;
    const P_W:  u64 = P | WRIT;
    const PHYS_MASK: u64 = 0x000F_FFFF_FFFF_F000;

    let pml4_p = pml4_addr as *mut u64;
    let pdpt_kern = {
        let existing = *pml4_p.add(511);
        if existing & P != 0 {
            existing & PHYS_MASK
        } else {
            match alloc_zero_page(boot_sv) {
                Some(p) => { pml4_p.add(511).write_volatile(p | P_W); p }
                None => return false,
            }
        }
    };
    let pdpt_p = pdpt_kern as *mut u64;

    for seg in segs {
        if seg.phys == 0 || seg.size == 0 { continue; }
        let virt_offset = match seg.phys.checked_sub(phys_base) {
            Some(o) => o,
            None    => continue,
        };
        let virt_start = virt_base.wrapping_add(virt_offset);

        let is_write = (seg.flags & 0x02) != 0;
        let is_exec  = (seg.flags & 0x04) != 0;
        let pte_flags: u64 = match (is_write, is_exec) {
            (true,  false) => P | WRIT | NX,
            (false, true)  => P,
            (false, false) => P | NX,
            (true,  true)  => P | NX,
        };

        let pages = (seg.size + 0xFFF) / 0x1000;
        for page_i in 0..pages {
            let phys = seg.phys + page_i * 0x1000;
            let virt = virt_start + page_i * 0x1000;

            let pdpt_idx = ((virt >> 30) & 0x1FF) as usize;
            let pd_idx   = ((virt >> 21) & 0x1FF) as usize;
            let pt_idx   = ((virt >> 12) & 0x1FF) as usize;

            let pd_phys: u64 = {
                let pdpt_e = *pdpt_p.add(pdpt_idx);
                if pdpt_e & P != 0 {
                    pdpt_e & PHYS_MASK
                } else {
                    match alloc_zero_page(boot_sv) {
                        Some(p) => { pdpt_p.add(pdpt_idx).write_volatile(p | P_W); p }
                        None => return false,
                    }
                }
            };
            let pd_p = pd_phys as *mut u64;

            let pt_phys: u64 = {
                let pd_e = *pd_p.add(pd_idx);
                if pd_e & P != 0 && pd_e & (1 << 7) == 0 {
                    pd_e & PHYS_MASK
                } else if pd_e & P != 0 {
                    crate::early_log("[pml4] FATAL: 2MB huge page conflicts with 4KB W^X\r\n");
                    return false;
                } else {
                    match alloc_zero_page(boot_sv) {
                        Some(p) => { pd_p.add(pd_idx).write_volatile(p | P_W); p }
                        None => return false,
                    }
                }
            };
            let pt_p = pt_phys as *mut u64;
            pt_p.add(pt_idx).write_volatile(phys | pte_flags);
        }
    }
    crate::early_log("[pml4] 4KB W^X kernel mappings in PML4[511] done\r\n");
    true
}

pub unsafe fn jump_to_kernel(
    entry_point: u64,
    stack_top:   u64,
    boot_info:   u64,
    pml4_addr:   u64,
) -> ! {
    if pml4_addr != 0 {
        core::arch::asm!(
            "mov ecx, 0xC0000080",
            "rdmsr",
            "or eax, 0x800",
            "wrmsr",
            "mov cr3, {pml4}",
            pml4 = in(reg) pml4_addr,
            out("eax") _,
            out("ecx") _,
            out("edx") _,
            options(nostack, preserves_flags)
        );
    }
    core::arch::asm!(
        "cli",
        "mov rsp, r10",
        "and rsp, -16",
        "mov rdi, r11",
        "xor rbp, rbp",
        "push 0",
        "jmp r9",
        in("r9")  entry_point,
        in("r10") stack_top,
        in("r11") boot_info,
        options(noreturn)
    );
}
