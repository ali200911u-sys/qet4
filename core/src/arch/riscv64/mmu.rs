// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! MMU primitives — RISC-V 64 (Sv48 4-Level 4KB Paging)

const SATP_MODE_SV48: u64 = 9 << 60;
const PPN_MASK: u64 = 0x0FFF_FFFF_FFFF;

#[inline(always)]
pub unsafe fn user_root() -> u64 {
    let satp: u64;
    core::arch::asm!("csrr {0}, satp", out(reg) satp, options(nostack));
    (satp & PPN_MASK) << 12
}

#[inline(always)]
pub unsafe fn set_user_root(phys: u64) {
    let val = SATP_MODE_SV48 | ((phys >> 12) & PPN_MASK);
    core::arch::asm!("csrw satp, {0}; sfence.vma zero, zero", in(reg) val, options(nostack));
}

#[inline(always)]
pub unsafe fn flush(virt: u64) {
    core::arch::asm!("sfence.vma {0}, zero", in(reg) virt, options(nostack));
}

#[inline(always)]
pub unsafe fn flush_all() {
    core::arch::asm!("sfence.vma zero, zero", options(nostack));
}

pub const PTE_PRESENT:  u64 = 1 << 0;  // V (Valid)
pub const PTE_READ:     u64 = 1 << 1;  // R
pub const PTE_WRITABLE: u64 = 1 << 2;  // W
pub const PTE_EXEC:     u64 = 1 << 3;  // X
pub const PTE_USER:     u64 = 1 << 4;  // U
pub const PTE_PCD:      u64 = 1 << 63; // Svpbmt IO/NC hint
pub const PTE_WC:       u64 = 0;
pub const PTE_NO_EXEC:  u64 = 1 << 61; // SW marker stripped on encode_leaf
pub const PTE_SHM:      u64 = 1 << 8;  // RSW[0]
pub const PTE_COW:      u64 = 1 << 9;  // RSW[1]

pub const PAGE_SIZE:          usize = 4096;
pub const TABLE_ENTRIES:      usize = 512;

#[inline]
pub fn pte_addr(entry: u64) -> u64 {
    ((entry >> 10) & PPN_MASK) << 12
}

#[inline]
pub fn pte_present(entry: u64) -> bool { entry & PTE_PRESENT != 0 }

#[inline]
pub fn pte_is_writable(entry: u64) -> bool { entry & PTE_WRITABLE != 0 }

#[inline]
pub fn pte_make_writable_flags(entry: u64) -> u64 {
    (entry & !PTE_COW) | PTE_WRITABLE
}

#[inline]
pub fn make_table_pte(phys: u64, _inter_flags: u64) -> u64 {
    // RISC-V spec: R=W=X=0, V=1 → pointer to next level page table
    ((phys >> 12) << 10) | PTE_PRESENT
}

#[inline]
pub fn make_leaf_pte(phys: u64, flags: u64) -> u64 {
    let hw_flags = (flags & 0x3F0) // U(4), A(6), D(7), RSW(8..9) — strip W/X/SW high bits cleanly
        | if flags & PTE_WRITABLE != 0 { PTE_WRITABLE } else { 0 }
        | if flags & PTE_NO_EXEC == 0  { PTE_EXEC }     else { 0 }
        | PTE_PRESENT
        | PTE_READ
        | (1 << 6)  // Accessed
        | (1 << 7); // Dirty
    ((phys >> 12) << 10) | hw_flags
}

#[inline]
pub fn pte_extract_flags(entry: u64) -> u64 {
    let mut f = entry & ((1 << 10) - 1) & !PTE_PRESENT;
    if entry & PTE_EXEC == 0 { f |= PTE_NO_EXEC; }
    f
}

#[inline]
pub fn pte_merge_flags(old: u64, new_flags: u64) -> u64 {
    let mut f = old;
    if new_flags & PTE_NO_EXEC == 0 { f |= PTE_EXEC; }
    if new_flags & PTE_WRITABLE != 0 { f |= PTE_WRITABLE; }
    f
}

pub unsafe fn allocate_user_root_shell(_boot_root: u64) -> Result<u64, &'static str> {
    let root = crate::mm::alloc_frame().ok_or("VMM: no frame for satp root")?;
    let ptr = crate::mm::phys_to_virt_ptr(root);
    core::ptr::write_bytes(ptr, 0, PAGE_SIZE);
    Ok(root)
}

pub unsafe fn free_user_root_shell(root_phys: u64) {
    free_table_recursive(root_phys, active_levels() - 1);
}

// ── محرك المشي في جداول الصفحات (RISC-V Sv39 3-Level أو Sv48 4-Level تلقائياً) ──

#[inline]
unsafe fn active_levels() -> usize {
    let satp: u64;
    core::arch::asm!("csrr {0}, satp", out(reg) satp, options(nostack));
    match satp >> 60 {
        8 => 3, // Sv39 (VPN[2..=0])
        9 => 4, // Sv48 (VPN[3..=0])
        _ => 4, // افتراضي عند satp == 0 (قبل تفعيل MMU)
    }
}

#[inline(always)]
fn vpn_index(virt: u64, level: usize) -> usize {
    ((virt >> (12 + level * 9)) & 0x1FF) as usize
}

#[inline(always)]
fn is_leaf_pte(entry: u64) -> bool {
    pte_present(entry) && (entry & (PTE_READ | PTE_WRITABLE | PTE_EXEC) != 0)
}

unsafe fn table_is_empty(phys: u64) -> bool {
    let table = crate::mm::phys_to_virt_ptr(phys) as *const u64;
    for i in 0..TABLE_ENTRIES {
        if pte_present(table.add(i).read_volatile()) {
            return false;
        }
    }
    true
}

unsafe fn free_table_recursive(table_phys: u64, level: usize) {
    let table = crate::mm::phys_to_virt_ptr(table_phys) as *const u64;
    for i in 0..TABLE_ENTRIES {
        let e = table.add(i).read_volatile();
        if !pte_present(e) { continue; }
        if level > 0 && !is_leaf_pte(e) {
            free_table_recursive(pte_addr(e), level - 1);
        } else if is_leaf_pte(e) {
            let frame = pte_addr(e);
            if crate::mm::frame_meta::is_frame_allocated(frame) && (e & PTE_SHM == 0) && (e & PTE_PCD == 0) {
                if !crate::mm::is_frame_pinned(frame) && !crate::mm::is_frame_untyped(frame) {
                    if e & PTE_COW != 0 {
                        crate::mm::frame_put(frame);
                    } else {
                        crate::mm::dealloc_frame(frame);
                    }
                }
            }
        }
    }
    if crate::mm::frame_meta::is_frame_allocated(table_phys) {
        crate::mm::dealloc_frame(table_phys);
    }
}

unsafe fn ensure_table(table_phys: u64, index: usize) -> Result<u64, &'static str> {
    let table = crate::mm::phys_to_virt_ptr(table_phys) as *mut u64;
    let entry = table.add(index).read_volatile();
    if pte_present(entry) {
        if is_leaf_pte(entry) {
            return Err("VMM: ensure_table: RISC-V superpage collision");
        }
        Ok(pte_addr(entry))
    } else {
        let new_frame = crate::mm::alloc_frame().ok_or("VMM: out of physical memory")?;
        core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(new_frame), 0, PAGE_SIZE);
        table.add(index).write_volatile(make_table_pte(new_frame, 0));
        Ok(new_frame)
    }
}

pub unsafe fn get_mapped_pte(root_phys: u64, virt: u64) -> Option<u64> {
    let top = active_levels() - 1;
    let mut table_phys = root_phys;
    for level in (0..=top).rev() {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *const u64;
        let e = table.add(vpn_index(virt, level)).read_volatile();
        if !pte_present(e) { return None; }
        if is_leaf_pte(e) { return Some(e); }
        if level == 0 { return None; }
        table_phys = pte_addr(e);
    }
    None
}

pub unsafe fn get_mapped_phys(root_phys: u64, virt: u64) -> Option<u64> {
    let top = active_levels() - 1;
    let mut table_phys = root_phys;
    for level in (0..=top).rev() {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *const u64;
        let e = table.add(vpn_index(virt, level)).read_volatile();
        if !pte_present(e) { return None; }
        if is_leaf_pte(e) {
            let page_mask = (1u64 << (12 + level * 9)) - 1;
            return Some((pte_addr(e) & !page_mask) + (virt & page_mask));
        }
        if level == 0 { return None; }
        table_phys = pte_addr(e);
    }
    None
}

pub unsafe fn virt_to_phys(root_phys: u64, virt: u64) -> Option<u64> {
    let top = active_levels() - 1;
    let mut table_phys = root_phys;
    for level in (0..=top).rev() {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *const u64;
        let e = table.add(vpn_index(virt, level)).read_volatile();
        if !pte_present(e) { return None; }
        if level == 0 {
            return if is_leaf_pte(e) { Some(pte_addr(e)) } else { None };
        }
        if is_leaf_pte(e) { return None; }
        table_phys = pte_addr(e);
    }
    None
}

pub unsafe fn update_page_flags_in(root_phys: u64, virt: u64, new_flags: u64) {
    let top = active_levels() - 1;
    let mut table_phys = root_phys;
    for level in (0..=top).rev() {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *mut u64;
        let idx = vpn_index(virt, level);
        let e = table.add(idx).read_volatile();
        if !pte_present(e) { return; }
        if level == 0 {
            if is_leaf_pte(e) {
                table.add(idx).write_volatile(pte_merge_flags(e, new_flags));
            }
            return;
        }
        if is_leaf_pte(e) { return; }
        table_phys = pte_addr(e);
    }
}

pub unsafe fn set_page_flags_in(root_phys: u64, virt: u64, leaf_flags: u64) {
    let top = active_levels() - 1;
    let mut table_phys = root_phys;
    for level in (0..=top).rev() {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *mut u64;
        let idx = vpn_index(virt, level);
        let e = table.add(idx).read_volatile();
        if !pte_present(e) { return; }
        if level == 0 {
            if is_leaf_pte(e) {
                let sw = e & (PTE_SHM | PTE_COW);
                table.add(idx).write_volatile(make_leaf_pte(pte_addr(e), leaf_flags | sw));
            }
            return;
        }
        if is_leaf_pte(e) { return; }
        table_phys = pte_addr(e);
    }
}

pub unsafe fn update_pte_in(root_phys: u64, virt: u64, new_pte: u64) {
    let top = active_levels() - 1;
    let mut table_phys = root_phys;
    for level in (0..=top).rev() {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *mut u64;
        let idx = vpn_index(virt, level);
        let e = table.add(idx).read_volatile();
        if !pte_present(e) { return; }
        if level == 0 {
            table.add(idx).write_volatile(new_pte);
            return;
        }
        if is_leaf_pte(e) { return; }
        table_phys = pte_addr(e);
    }
}

pub unsafe fn map_page_in(root_phys: u64, virt: u64, phys: u64, flags: u64) -> Result<(), &'static str> {
    let top = active_levels() - 1;
    let mut table_phys = root_phys;
    for level in (1..=top).rev() {
        table_phys = ensure_table(table_phys, vpn_index(virt, level))?;
    }
    let pt = crate::mm::phys_to_virt_ptr(table_phys) as *mut u64;
    let idx = vpn_index(virt, 0);
    if pte_present(pt.add(idx).read_volatile()) {
        return Err("VMM: page already mapped");
    }
    pt.add(idx).write_volatile(make_leaf_pte(phys, flags));
    Ok(())
}

pub unsafe fn unmap_page_in(root_phys: u64, virt: u64, shootdown: bool) {
    let top = active_levels() - 1;
    let mut path_phys = [0u64; 4];
    let mut path_idx = [0usize; 4];
    let mut table_phys = root_phys;

    for level in (0..=top).rev() {
        path_phys[level] = table_phys;
        let idx = vpn_index(virt, level);
        path_idx[level] = idx;
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *const u64;
        let e = table.add(idx).read_volatile();
        if !pte_present(e) { return; }
        if level > 0 {
            if is_leaf_pte(e) { return; }
            table_phys = pte_addr(e);
        }
    }

    let pt = crate::mm::phys_to_virt_ptr(path_phys[0]) as *mut u64;
    pt.add(path_idx[0]).write_volatile(0);

    if !shootdown || root_phys == user_root() {
        flush(virt);
    }
    if shootdown {
        crate::platform::broadcast_tlb_flush();
    }

    for level in 0..top {
        let cur = path_phys[level];
        if table_is_empty(cur) && crate::mm::frame_meta::is_frame_allocated(cur) {
            let parent = crate::mm::phys_to_virt_ptr(path_phys[level + 1]) as *mut u64;
            parent.add(path_idx[level + 1]).write_volatile(0);
            crate::arch::memory_barrier();
            crate::mm::dealloc_frame(cur);
        } else {
            break;
        }
    }
}

