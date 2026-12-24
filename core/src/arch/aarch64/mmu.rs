// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! MMU primitives — AArch64 (Stage-1 4-Level 4KB Granule)

const ADDR_MASK: u64 = 0x0000_FFFF_FFFF_F000;

#[inline(always)]
pub unsafe fn user_root() -> u64 {
    let val: u64;
    core::arch::asm!("mrs {0}, ttbr0_el1", out(reg) val, options(nostack));
    val & ADDR_MASK
}

#[inline(always)]
pub unsafe fn set_user_root(phys: u64) {
    core::arch::asm!(
        "msr ttbr0_el1, {0}",
        "tlbi vmalle1is",
        "dsb ish",
        "isb",
        in(reg) phys,
        options(nostack),
    );
}

#[inline(always)]
pub unsafe fn flush(virt: u64) {
    let page = virt >> 12;
    core::arch::asm!(
        "tlbi vaae1is, {0}",
        "dsb ish",
        "isb",
        in(reg) page,
        options(nostack),
    );
}

#[inline(always)]
pub unsafe fn flush_all() {
    core::arch::asm!("tlbi vmalle1is; dsb ish; isb", options(nostack));
}

pub const PTE_PRESENT:  u64 = 0b11 | (1 << 10); // Valid + Page/Table + Access Flag
pub const PTE_WRITABLE: u64 = 1 << 56;          // OS-tracked write enable (inverted vs AP[2])
pub const PTE_USER:     u64 = 1 << 6;           // AP[1] = EL0 access
pub const PTE_PCD:      u64 = 1 << 3;           // AttrIndx device-nGnRnE
pub const PTE_WC:       u64 = 1 << 2;           // Write-Combining MAIR slot
pub const PTE_HUGE:     u64 = 1 << 58;          // Block descriptor marker
pub const PTE_NO_EXEC:  u64 = 1 << 54;          // UXN (User Execute Never)
pub const PTE_SHM:      u64 = 1 << 55;          // SW SHM bit
pub const PTE_COW:      u64 = 1 << 57;          // SW CoW bit

pub const PAGE_SIZE:          usize = 4096;
pub const TABLE_ENTRIES:      usize = 512;

#[inline]
pub fn pte_addr(entry: u64) -> u64 { entry & ADDR_MASK }

#[inline]
pub fn pte_present(entry: u64) -> bool { entry & 0b1 != 0 }

#[inline]
pub fn pte_is_writable(entry: u64) -> bool {
    (entry & (1 << 7)) == 0 && (entry & PTE_WRITABLE != 0)
}

#[inline]
pub fn pte_make_writable_flags(entry: u64) -> u64 {
    ((entry & !(1 << 7)) & !PTE_COW) | PTE_WRITABLE // AP[2]=0 (RW)
}

#[inline]
pub fn make_table_pte(phys: u64, _inter_flags: u64) -> u64 {
    (phys & ADDR_MASK) | PTE_PRESENT
}

#[inline]
pub fn make_leaf_pte(phys: u64, flags: u64) -> u64 {
    let ap_ro = if flags & PTE_WRITABLE == 0 { 1 << 7 } else { 0 };
    (phys & ADDR_MASK) | (flags & !PTE_HUGE) | PTE_PRESENT | ap_ro
}

#[inline]
pub fn pte_extract_flags(entry: u64) -> u64 {
    entry & !ADDR_MASK & !PTE_PRESENT & !(1 << 7)
}

#[inline]
pub fn pte_merge_flags(old: u64, new_flags: u64) -> u64 {
    let mut f = old;
    if new_flags & PTE_NO_EXEC == 0 { f &= !PTE_NO_EXEC; }
    if new_flags & PTE_WRITABLE != 0 { f = pte_make_writable_flags(f); }
    f
}

pub unsafe fn allocate_user_root_shell(_boot_root: u64) -> Result<u64, &'static str> {
    let root = crate::mm::alloc_frame().ok_or("VMM: no frame for TTBR0 L0")?;
    let ptr = crate::mm::phys_to_virt_ptr(root);
    core::ptr::write_bytes(ptr, 0, PAGE_SIZE);
    Ok(root)
}

pub unsafe fn free_user_root_shell(root_phys: u64) {
    free_table_recursive(root_phys, 0);
}

// ── محرك المشي في جداول الصفحات (ARMv8-A 4-Level 4KB Granule: L0→L1→L2→L3) ───

const DESC_MASK: u64 = 0b11;
const DESC_BLOCK: u64 = 0b01;
const DESC_TABLE_OR_PAGE: u64 = 0b11;

#[inline(always)]
fn level_index(virt: u64, level: usize) -> usize {
    let shift = 39 - level * 9;
    ((virt >> shift) & 0x1FF) as usize
}

#[inline(always)]
fn is_table_desc(entry: u64, level: usize) -> bool {
    level < 3 && (entry & DESC_MASK) == DESC_TABLE_OR_PAGE
}

#[inline(always)]
fn is_block_desc(entry: u64, level: usize) -> bool {
    (level == 1 || level == 2) && (entry & DESC_MASK) == DESC_BLOCK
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
    if level < 3 {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *const u64;
        for i in 0..TABLE_ENTRIES {
            let e = table.add(i).read_volatile();
            if is_table_desc(e, level) {
                free_table_recursive(pte_addr(e), level + 1);
            } else if level == 3 && pte_present(e) {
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
    } else {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *const u64;
        for i in 0..TABLE_ENTRIES {
            let e = table.add(i).read_volatile();
            if pte_present(e) {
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
    }
    if crate::mm::frame_meta::is_frame_allocated(table_phys) {
        crate::mm::dealloc_frame(table_phys);
    }
}

unsafe fn ensure_table(table_phys: u64, index: usize, level: usize) -> Result<(u64, bool), &'static str> {
    let table = crate::mm::phys_to_virt_ptr(table_phys) as *mut u64;
    let entry = table.add(index).read_volatile();
    if pte_present(entry) {
        if is_block_desc(entry, level) {
            return Err("VMM: ensure_table: ARMv8 block descriptor collision");
        }
        Ok((pte_addr(entry), false))
    } else {
        let new_frame = crate::mm::alloc_frame().ok_or("VMM: out of physical memory")?;
        core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(new_frame), 0, PAGE_SIZE);
        table.add(index).write_volatile(make_table_pte(new_frame, 0));
        Ok((new_frame, true))
    }
}

pub unsafe fn get_mapped_pte(root_phys: u64, virt: u64) -> Option<u64> {
    let mut table_phys = root_phys;
    for level in 0..4 {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *const u64;
        let entry = table.add(level_index(virt, level)).read_volatile();
        if !pte_present(entry) { return None; }
        if level == 3 || is_block_desc(entry, level) {
            return Some(entry);
        }
        table_phys = pte_addr(entry);
    }
    None
}

pub unsafe fn get_mapped_phys(root_phys: u64, virt: u64) -> Option<u64> {
    let mut table_phys = root_phys;
    for level in 0..4 {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *const u64;
        let entry = table.add(level_index(virt, level)).read_volatile();
        if !pte_present(entry) { return None; }
        if level == 1 && is_block_desc(entry, level) {
            return Some((pte_addr(entry) & !((1u64 << 30) - 1)) + (virt & 0x3FFF_FFFF));
        }
        if level == 2 && is_block_desc(entry, level) {
            return Some((pte_addr(entry) & !((1u64 << 21) - 1)) + (virt & 0x1F_FFFF));
        }
        if level == 3 {
            return Some(pte_addr(entry));
        }
        table_phys = pte_addr(entry);
    }
    None
}

pub unsafe fn virt_to_phys(root_phys: u64, virt: u64) -> Option<u64> {
    let mut table_phys = root_phys;
    for level in 0..4 {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *const u64;
        let entry = table.add(level_index(virt, level)).read_volatile();
        if !pte_present(entry) { return None; }
        if level < 3 {
            if is_block_desc(entry, level) { return None; }
            table_phys = pte_addr(entry);
        } else {
            return Some(pte_addr(entry));
        }
    }
    None
}

pub unsafe fn update_page_flags_in(root_phys: u64, virt: u64, new_flags: u64) {
    let mut table_phys = root_phys;
    for level in 0..4 {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *mut u64;
        let idx = level_index(virt, level);
        let entry = table.add(idx).read_volatile();
        if !pte_present(entry) { return; }
        if level < 3 {
            if is_block_desc(entry, level) { return; }
            table_phys = pte_addr(entry);
        } else {
            table.add(idx).write_volatile(pte_merge_flags(entry, new_flags));
            return;
        }
    }
}

pub unsafe fn set_page_flags_in(root_phys: u64, virt: u64, leaf_flags: u64) {
    let mut table_phys = root_phys;
    for level in 0..4 {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *mut u64;
        let idx = level_index(virt, level);
        let entry = table.add(idx).read_volatile();
        if !pte_present(entry) { return; }
        if level < 3 {
            if is_block_desc(entry, level) { return; }
            table_phys = pte_addr(entry);
        } else {
            let sw = entry & (PTE_SHM | PTE_COW);
            table.add(idx).write_volatile(make_leaf_pte(pte_addr(entry), leaf_flags | sw));
            return;
        }
    }
}

pub unsafe fn update_pte_in(root_phys: u64, virt: u64, new_pte: u64) {
    let mut table_phys = root_phys;
    for level in 0..4 {
        let table = crate::mm::phys_to_virt_ptr(table_phys) as *mut u64;
        let idx = level_index(virt, level);
        let entry = table.add(idx).read_volatile();
        if !pte_present(entry) { return; }
        if level < 3 {
            if is_block_desc(entry, level) { return; }
            table_phys = pte_addr(entry);
        } else {
            table.add(idx).write_volatile(new_pte);
            return;
        }
    }
}

pub unsafe fn map_page_in(root_phys: u64, virt: u64, phys: u64, flags: u64) -> Result<(), &'static str> {
    let (l1, _) = ensure_table(root_phys, level_index(virt, 0), 0)?;
    let (l2, l1_new) = match ensure_table(l1, level_index(virt, 1), 1) {
        Ok(v) => v,
        Err(e) => return Err(e),
    };
    let (l3, _) = match ensure_table(l2, level_index(virt, 2), 2) {
        Ok(v) => v,
        Err(e) => {
            if l1_new && crate::mm::frame_meta::is_frame_allocated(l2) {
                let p = crate::mm::phys_to_virt_ptr(l1) as *mut u64;
                p.add(level_index(virt, 1)).write_volatile(0);
                crate::mm::dealloc_frame(l2);
            }
            return Err(e);
        }
    };
    let l3_tbl = crate::mm::phys_to_virt_ptr(l3) as *mut u64;
    let idx = level_index(virt, 3);
    if pte_present(l3_tbl.add(idx).read_volatile()) {
        return Err("VMM: page already mapped");
    }
    l3_tbl.add(idx).write_volatile(make_leaf_pte(phys, flags));
    Ok(())
}

pub unsafe fn unmap_page_in(root_phys: u64, virt: u64, shootdown: bool) {
    let l0 = crate::mm::phys_to_virt_ptr(root_phys) as *mut u64;
    let e0 = l0.add(level_index(virt, 0)).read_volatile();
    if !is_table_desc(e0, 0) { return; }

    let l1_phys = pte_addr(e0);
    let l1 = crate::mm::phys_to_virt_ptr(l1_phys) as *mut u64;
    let e1 = l1.add(level_index(virt, 1)).read_volatile();
    if !is_table_desc(e1, 1) { return; }

    let l2_phys = pte_addr(e1);
    let l2 = crate::mm::phys_to_virt_ptr(l2_phys) as *mut u64;
    let e2 = l2.add(level_index(virt, 2)).read_volatile();
    if !is_table_desc(e2, 2) { return; }

    let l3_phys = pte_addr(e2);
    let l3 = crate::mm::phys_to_virt_ptr(l3_phys) as *mut u64;
    l3.add(level_index(virt, 3)).write_volatile(0);

    if !shootdown || root_phys == user_root() {
        flush(virt);
    }
    if shootdown {
        crate::platform::broadcast_tlb_flush();
    }

    if table_is_empty(l3_phys) && crate::mm::frame_meta::is_frame_allocated(l3_phys) {
        l2.add(level_index(virt, 2)).write_volatile(0);
        crate::arch::memory_barrier();
        crate::mm::dealloc_frame(l3_phys);
        if table_is_empty(l2_phys) && crate::mm::frame_meta::is_frame_allocated(l2_phys) {
            l1.add(level_index(virt, 1)).write_volatile(0);
            crate::arch::memory_barrier();
            crate::mm::dealloc_frame(l2_phys);
        }
    }
}

