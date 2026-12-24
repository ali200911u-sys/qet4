// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! واجهة MMU لـ x86_64: جداول الصفحات والـ TLB
//!
//! هذا الملف هو المكان الوحيد في النواة الذي يحتوي
//! تعليمات CR3/CR2/INVLPG. بقية الكود يستدعي الدوال العامة.

/// قناع لاستخراج العنوان الفيزيائي من entry (bits 12..51)
const ADDR_MASK: u64 = 0x000F_FFFF_FFFF_F000;

// ── قراءة/كتابة جذر جدول الصفحات ────────────────────────

/// قراءة جذر جدول صفحات المستخدم الحالي
/// x86: CR3. ARM: TTBR0_EL1.
#[inline(always)]
pub unsafe fn user_root() -> u64 {
    let val: u64;
    core::arch::asm!("mov {}, cr3", out(reg) val);
    val & ADDR_MASK
}

/// تبديل جدول صفحات المستخدم
/// x86: CR3. ARM: TTBR0_EL1.
#[inline(always)]
pub unsafe fn set_user_root(phys: u64) {
    core::arch::asm!("mov cr3, {}", in(reg) phys, options(nostack));
}

// ── TLB ──────────────────────────────────────────────────

/// إبطال صفحة واحدة من TLB
#[inline(always)]
pub unsafe fn flush(virt: u64) {
    core::arch::asm!("invlpg [{}]", in(reg) virt, options(nostack, preserves_flags));
}

// ── عنوان خطأ الصفحة ─────────────────────────────────────

/// عنوان Page Fault (CR2 على x86, FAR_EL1 على ARM)
#[inline(always)]
pub unsafe fn fault_addr() -> u64 {
    let val: u64;
    core::arch::asm!("mov {}, cr2", out(reg) val);
    val
}

// ── ثوابت PTE — x86_64 فقط! ──────────────────────────────
// ⚠️ لا تنشرها خارج arch/ و vmm.rs
// المستقبل: MapFlags { write, user, exec, device } + encode_pte()

pub const PTE_PRESENT:  u64 = 1 << 0;
pub const PTE_WRITABLE: u64 = 1 << 1;
pub const PTE_USER:     u64 = 1 << 2;
/// PWT — Page Write-Through (bit 3)
/// في PAT index = 0×PAT + 1×PWT + 0×PCD → PAT[2]
/// بعد تفعيل PAT MSR: PAT[2] = WC (Write-Combining)
pub const PTE_PWT:      u64 = 1 << 3;
pub const PTE_PCD:      u64 = 1 << 4;
pub const PTE_HUGE:     u64 = 1 << 7;
pub const PTE_NO_EXEC:  u64 = 1 << 63;

/// Phase 37: Write-Combining لـ Framebuffer (PAT index 2 = PAT[2]=WC)
/// تعيين: PWT=1, PCD=0, PAT(bit7)=0 → index 2
/// بعد إعداد IA32_PAT بحيث PA[2] = WC (0x01)
pub const PTE_WC: u64 = PTE_PWT; // WC = PAT index 2 (PWT=1, PCD=0, PAT4KB=0)

pub const PAGE_SIZE:     usize = 4096;
pub const TABLE_ENTRIES: usize = 512;
pub const PTE_SHM: u64 = 1 << 9;
pub const PTE_COW: u64 = 1 << 10;

/// استخراج العنوان الفيزيائي من PTE
#[inline]
pub fn pte_addr(entry: u64) -> u64 { entry & ADDR_MASK }

/// فحص هل PTE موجود (Present)
#[inline]
pub fn pte_present(entry: u64) -> bool { entry & PTE_PRESENT != 0 }

#[inline]
pub fn pte_is_writable(entry: u64) -> bool { entry & PTE_WRITABLE != 0 }

#[inline]
pub fn pte_make_writable_flags(entry: u64) -> u64 {
    (entry & !PTE_COW) | PTE_WRITABLE
}

#[inline]
pub fn make_table_pte(phys: u64, inter_flags: u64) -> u64 {
    (phys & ADDR_MASK) | inter_flags
}

#[inline]
pub fn make_leaf_pte(phys: u64, flags: u64) -> u64 {
    (phys & ADDR_MASK) | flags | PTE_PRESENT
}

#[inline]
pub fn pte_extract_flags(entry: u64) -> u64 {
    entry & !ADDR_MASK & !PTE_PRESENT
}

#[inline]
pub fn pte_merge_flags(old: u64, new_flags: u64) -> u64 {
    let mut f = old;
    if new_flags & PTE_NO_EXEC == 0 { f &= !PTE_NO_EXEC; }
    if new_flags & PTE_WRITABLE != 0 { f |= PTE_WRITABLE; }
    f
}

#[inline]
pub fn upgrade_table_entry(entry: u64, inter_flags: u64) -> u64 {
    entry | (inter_flags & !entry)
}

/// إنشاء الهيكل الأساسي لجدول صفحات مستخدم جديد مع ربط نافذة النواة (PML4[0x88,256,511] + PDP[0,1,3])
pub unsafe fn allocate_user_root_shell(boot_root: u64) -> Result<u64, &'static str> {
    let new_pml4_phys = crate::mm::alloc_frame().ok_or("VMM: no frame for PML4")?;
    let new_pml4 = crate::mm::phys_to_virt_ptr(new_pml4_phys) as *mut u64;
    core::ptr::write_bytes(new_pml4 as *mut u8, 0, PAGE_SIZE);

    let boot_pml4_ptr = crate::mm::phys_to_virt_ptr(boot_root) as *const u64;
    let boot_pml4_entry0 = boot_pml4_ptr.read_volatile();
    if boot_pml4_entry0 & PTE_PRESENT == 0 {
        crate::mm::dealloc_frame(new_pml4_phys);
        return Err("VMM: boot PML4[0] not present");
    }
    let boot_pdp_phys = boot_pml4_entry0 & ADDR_MASK;

    let new_pdp_phys = match crate::mm::alloc_frame() {
        Some(f) => f,
        None => {
            crate::mm::dealloc_frame(new_pml4_phys);
            return Err("VMM: no frame for PDP");
        }
    };
    let new_pdp = crate::mm::phys_to_virt_ptr(new_pdp_phys) as *mut u64;
    core::ptr::write_bytes(new_pdp as *mut u8, 0, PAGE_SIZE);

    let boot_pdp = crate::mm::phys_to_virt_ptr(boot_pdp_phys) as *const u64;
    new_pdp.add(0).write_volatile(boot_pdp.add(0).read_volatile());
    new_pdp.add(1).write_volatile(boot_pdp.add(1).read_volatile());
    let raw3 = boot_pdp.add(3).read_volatile();
    new_pdp.add(3).write_volatile(raw3 & !PTE_USER);

    new_pml4.add(0).write_volatile(
        (new_pdp_phys & ADDR_MASK) | PTE_PRESENT | PTE_WRITABLE | PTE_USER
    );

    for idx in [256usize, 511] {
        let entry = boot_pml4_ptr.add(idx).read_volatile();
        if entry & PTE_PRESENT != 0 {
            new_pml4.add(idx).write_volatile(entry);
        }
    }

    Ok(new_pml4_phys)
}

/// تحرير جداول صفحات المستخدم بالكامل (pdp[2] و pdp[4..128] حتى 128GB) مع حماية نطاقات النواة و MMIO و SHM و CoW
pub unsafe fn free_user_root_shell(pml4_phys: u64) {
    let phys_ram_end = crate::mm::total_frames() * 4096;
    let is_ram_frame = |phys: u64| phys != 0 && phys & 0xFFF == 0 && phys < phys_ram_end;

    let pml4 = crate::mm::phys_to_virt_ptr(pml4_phys) as *const u64;
    let pdp_entry = pml4.add(0).read_volatile();
    if pdp_entry & PTE_PRESENT == 0 {
        crate::mm::dealloc_frame(pml4_phys);
        return;
    }
    let pdp = crate::mm::phys_to_virt_ptr(pdp_entry & ADDR_MASK) as *const u64;
    // pdp[0], pdp[1], pdp[3] مملوكة للنواة (identity 0..2GB + LAPIC/IOAPIC 3..4GB) — نحرر فقط نطاقات المستخدم
    for pdp_i in 2..128usize {
        if pdp_i == 3 {
            continue;
        }
        let pdp_slot_entry = pdp.add(pdp_i).read_volatile();
        if pdp_slot_entry & PTE_PRESENT == 0 {
            continue;
        }
        let pd_phys = pdp_slot_entry & ADDR_MASK;
        let pd = crate::mm::phys_to_virt_ptr(pd_phys) as *mut u64;
        for pd_i in 0..512usize {
            let pd_entry = pd.add(pd_i).read_volatile();
            if pd_entry & PTE_PRESENT == 0 { continue; }
            let pt = crate::mm::phys_to_virt_ptr(pd_entry & ADDR_MASK) as *mut u64;
            for pt_i in 0..512usize {
                let pte = pt.add(pt_i).read_volatile();
                if pte & PTE_PRESENT != 0 {
                    let frame = pte & ADDR_MASK;
                    if is_ram_frame(frame) && (pte & PTE_PCD == 0) && (pte & PTE_SHM == 0) {
                        if crate::mm::is_frame_pinned(frame) || crate::mm::is_frame_untyped(frame) {
                            pt.add(pt_i).write_volatile(0);
                            continue;
                        }
                        if pte & PTE_COW != 0 {
                            crate::mm::frame_put(frame);
                        } else {
                            crate::mm::dealloc_frame(frame);
                        }
                    }
                    pt.add(pt_i).write_volatile(0);
                }
            }
            crate::mm::dealloc_frame(pd_entry & ADDR_MASK);
        }
        crate::mm::dealloc_frame(pd_phys);
    }
    crate::mm::dealloc_frame(pdp_entry & ADDR_MASK);
    crate::mm::dealloc_frame(pml4_phys);
}

// ── محرك المشي في جداول الصفحات (x86_64 4-Level: PML4 → PDP → PD → PT) ─────

#[inline(always)]
fn pml4_index(virt: u64) -> usize { ((virt >> 39) & 0x1FF) as usize }
#[inline(always)]
fn pdp_index(virt: u64)  -> usize { ((virt >> 30) & 0x1FF) as usize }
#[inline(always)]
fn pd_index(virt: u64)   -> usize { ((virt >> 21) & 0x1FF) as usize }
#[inline(always)]
fn pt_index(virt: u64)   -> usize { ((virt >> 12) & 0x1FF) as usize }

#[inline]
fn inter_flags_for(flags: u64) -> u64 {
    if flags & PTE_USER != 0 {
        PTE_PRESENT | PTE_WRITABLE | PTE_USER
    } else {
        PTE_PRESENT | PTE_WRITABLE
    }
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

unsafe fn ensure_table(table_phys: u64, index: usize, flags: u64) -> Result<u64, &'static str> {
    let table = crate::mm::phys_to_virt_ptr(table_phys) as *mut u64;
    let entry = table.add(index).read_volatile();

    if pte_present(entry) {
        if entry & PTE_HUGE != 0 {
            return Err("VMM: ensure_table: huge page collision (PD entry has PTE_HUGE set)");
        }
        let upgraded = upgrade_table_entry(entry, flags);
        if upgraded != entry {
            table.add(index).write_volatile(upgraded);
        }
        Ok(pte_addr(entry))
    } else {
        let new_frame = crate::mm::alloc_frame().ok_or("VMM: out of physical memory")?;
        core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(new_frame), 0, PAGE_SIZE);
        table.add(index).write_volatile(make_table_pte(new_frame, flags));
        Ok(new_frame)
    }
}

pub unsafe fn get_mapped_pte(root_phys: u64, virt: u64) -> Option<u64> {
    let pml4 = crate::mm::phys_to_virt_ptr(root_phys) as *const u64;
    let e4 = pml4.add(pml4_index(virt)).read_volatile();
    if !pte_present(e4) { return None; }
    let pdp = crate::mm::phys_to_virt_ptr(pte_addr(e4)) as *const u64;
    let e3 = pdp.add(pdp_index(virt)).read_volatile();
    if !pte_present(e3) { return None; }
    if e3 & PTE_HUGE != 0 { return Some(e3); }
    let pd = crate::mm::phys_to_virt_ptr(pte_addr(e3)) as *const u64;
    let e2 = pd.add(pd_index(virt)).read_volatile();
    if !pte_present(e2) { return None; }
    if e2 & PTE_HUGE != 0 { return Some(e2); }
    let pt = crate::mm::phys_to_virt_ptr(pte_addr(e2)) as *const u64;
    let e1 = pt.add(pt_index(virt)).read_volatile();
    if !pte_present(e1) { return None; }
    Some(e1)
}

pub unsafe fn get_mapped_phys(root_phys: u64, virt: u64) -> Option<u64> {
    let pml4 = crate::mm::phys_to_virt_ptr(root_phys) as *const u64;
    let e4 = pml4.add(pml4_index(virt)).read_volatile();
    if !pte_present(e4) { return None; }
    let pdp = crate::mm::phys_to_virt_ptr(pte_addr(e4)) as *const u64;
    let e3 = pdp.add(pdp_index(virt)).read_volatile();
    if !pte_present(e3) { return None; }
    if e3 & PTE_HUGE != 0 {
        let phys_base = pte_addr(e3) & !((1u64 << 30) - 1);
        return Some(phys_base + (virt & 0x3FFF_FFFF));
    }
    let pd = crate::mm::phys_to_virt_ptr(pte_addr(e3)) as *const u64;
    let e2 = pd.add(pd_index(virt)).read_volatile();
    if !pte_present(e2) { return None; }
    if e2 & PTE_HUGE != 0 {
        let phys_base = pte_addr(e2) & !((1u64 << 21) - 1);
        return Some(phys_base + (virt & 0x1F_FFFF));
    }
    let pt = crate::mm::phys_to_virt_ptr(pte_addr(e2)) as *const u64;
    let e1 = pt.add(pt_index(virt)).read_volatile();
    if !pte_present(e1) { return None; }
    Some(pte_addr(e1))
}

pub unsafe fn virt_to_phys(root_phys: u64, virt: u64) -> Option<u64> {
    let pml4 = crate::mm::phys_to_virt_ptr(root_phys) as *const u64;
    let e4 = pml4.add(pml4_index(virt)).read_volatile();
    if !pte_present(e4) { return None; }
    let pdp = crate::mm::phys_to_virt_ptr(pte_addr(e4)) as *const u64;
    let e3 = pdp.add(pdp_index(virt)).read_volatile();
    if !pte_present(e3) || (e3 & PTE_HUGE != 0) { return None; }
    let pd = crate::mm::phys_to_virt_ptr(pte_addr(e3)) as *const u64;
    let e2 = pd.add(pd_index(virt)).read_volatile();
    if !pte_present(e2) || (e2 & PTE_HUGE != 0) { return None; }
    let pt = crate::mm::phys_to_virt_ptr(pte_addr(e2)) as *const u64;
    let pte = pt.add(pt_index(virt)).read_volatile();
    if !pte_present(pte) { return None; }
    Some(pte_addr(pte))
}

pub unsafe fn update_page_flags_in(root_phys: u64, virt: u64, new_flags: u64) {
    let pml4 = crate::mm::phys_to_virt_ptr(root_phys) as *const u64;
    let e4 = pml4.add(pml4_index(virt)).read_volatile();
    if !pte_present(e4) { return; }
    let pdp = crate::mm::phys_to_virt_ptr(pte_addr(e4)) as *const u64;
    let e3 = pdp.add(pdp_index(virt)).read_volatile();
    if !pte_present(e3) || (e3 & PTE_HUGE != 0) { return; }
    let pd = crate::mm::phys_to_virt_ptr(pte_addr(e3)) as *const u64;
    let e2 = pd.add(pd_index(virt)).read_volatile();
    if !pte_present(e2) || (e2 & PTE_HUGE != 0) { return; }
    let pt = crate::mm::phys_to_virt_ptr(pte_addr(e2)) as *mut u64;
    let idx = pt_index(virt);
    let old = pt.add(idx).read_volatile();
    if !pte_present(old) { return; }
    pt.add(idx).write_volatile(pte_merge_flags(old, new_flags));
}

pub unsafe fn set_page_flags_in(root_phys: u64, virt: u64, leaf_flags: u64) {
    let pml4 = crate::mm::phys_to_virt_ptr(root_phys) as *const u64;
    let e4 = pml4.add(pml4_index(virt)).read_volatile();
    if !pte_present(e4) { return; }
    let pdp = crate::mm::phys_to_virt_ptr(pte_addr(e4)) as *const u64;
    let e3 = pdp.add(pdp_index(virt)).read_volatile();
    if !pte_present(e3) || (e3 & PTE_HUGE != 0) { return; }
    let pd = crate::mm::phys_to_virt_ptr(pte_addr(e3)) as *const u64;
    let e2 = pd.add(pd_index(virt)).read_volatile();
    if !pte_present(e2) || (e2 & PTE_HUGE != 0) { return; }
    let pt = crate::mm::phys_to_virt_ptr(pte_addr(e2)) as *mut u64;
    let idx = pt_index(virt);
    let old = pt.add(idx).read_volatile();
    if !pte_present(old) { return; }
    let sw = old & (PTE_SHM | PTE_COW);
    pt.add(idx).write_volatile(make_leaf_pte(pte_addr(old), leaf_flags | sw));
}

pub unsafe fn update_pte_in(root_phys: u64, virt: u64, new_pte: u64) {
    let pml4 = crate::mm::phys_to_virt_ptr(root_phys) as *const u64;
    let e4 = pml4.add(pml4_index(virt)).read_volatile();
    if !pte_present(e4) { return; }
    let pdp = crate::mm::phys_to_virt_ptr(pte_addr(e4)) as *const u64;
    let e3 = pdp.add(pdp_index(virt)).read_volatile();
    if !pte_present(e3) || (e3 & PTE_HUGE != 0) { return; }
    let pd = crate::mm::phys_to_virt_ptr(pte_addr(e3)) as *const u64;
    let e2 = pd.add(pd_index(virt)).read_volatile();
    if !pte_present(e2) || (e2 & PTE_HUGE != 0) { return; }
    let pt = crate::mm::phys_to_virt_ptr(pte_addr(e2)) as *mut u64;
    pt.add(pt_index(virt)).write_volatile(new_pte);
}

pub unsafe fn map_page_in(root_phys: u64, virt: u64, phys: u64, flags: u64) -> Result<(), &'static str> {
    let intermediate = inter_flags_for(flags);

    let pml4_entry_ptr = (crate::mm::phys_to_virt_ptr(root_phys) as *mut u64).add(pml4_index(virt));
    let pml4_was_present = pte_present(*pml4_entry_ptr);
    let pdp_phys = ensure_table(root_phys, pml4_index(virt), intermediate)?;

    let pdp_entry_ptr = (crate::mm::phys_to_virt_ptr(pdp_phys) as *mut u64).add(pdp_index(virt));
    let pdp_was_present = pte_present(*pdp_entry_ptr);
    let pd_phys = match ensure_table(pdp_phys, pdp_index(virt), intermediate) {
        Ok(p) => p,
        Err(e) => {
            if !pml4_was_present {
                pml4_entry_ptr.write_volatile(0);
                crate::mm::dealloc_frame(pdp_phys);
            }
            return Err(e);
        }
    };

    let pt_phys = match ensure_table(pd_phys, pd_index(virt), intermediate) {
        Ok(p) => p,
        Err(e) => {
            if !pdp_was_present {
                pdp_entry_ptr.write_volatile(0);
                crate::mm::dealloc_frame(pd_phys);
            }
            if !pml4_was_present {
                pml4_entry_ptr.write_volatile(0);
                crate::mm::dealloc_frame(pdp_phys);
            }
            return Err(e);
        }
    };

    let pt = crate::mm::phys_to_virt_ptr(pt_phys) as *mut u64;
    let idx = pt_index(virt);
    let entry = pt.add(idx).read_volatile();
    if pte_present(entry) {
        return Err("VMM: page already mapped");
    }
    pt.add(idx).write_volatile(make_leaf_pte(phys, flags));
    Ok(())
}

pub unsafe fn unmap_page_in(root_phys: u64, virt: u64, shootdown: bool) {
    let pml4 = crate::mm::phys_to_virt_ptr(root_phys) as *mut u64;
    let e4 = pml4.add(pml4_index(virt)).read_volatile();
    if !pte_present(e4) || (e4 & PTE_HUGE != 0) { return; }

    let pdp = crate::mm::phys_to_virt_ptr(pte_addr(e4)) as *mut u64;
    let e3 = pdp.add(pdp_index(virt)).read_volatile();
    if !pte_present(e3) || (e3 & PTE_HUGE != 0) { return; }

    let pd = crate::mm::phys_to_virt_ptr(pte_addr(e3)) as *mut u64;
    let e2 = pd.add(pd_index(virt)).read_volatile();
    if !pte_present(e2) || (e2 & PTE_HUGE != 0) { return; }

    let pt_phys = pte_addr(e2);
    let pt = crate::mm::phys_to_virt_ptr(pt_phys) as *mut u64;
    pt.add(pt_index(virt)).write_volatile(0);

    if !shootdown || root_phys == user_root() {
        flush(virt);
    }
    if shootdown {
        crate::platform::broadcast_tlb_flush();
    }

    let pd_idx = pd_index(virt);
    if table_is_empty(pt_phys) && crate::mm::frame_meta::is_frame_allocated(pt_phys) {
        pd.add(pd_idx).write_volatile(0);
        crate::arch::memory_barrier();
        crate::mm::dealloc_frame(pt_phys);

        let pd_phys = pte_addr(e3);
        let pdp_idx = pdp_index(virt);
        if table_is_empty(pd_phys) && crate::mm::frame_meta::is_frame_allocated(pd_phys) {
            pdp.add(pdp_idx).write_volatile(0);
            crate::arch::memory_barrier();
            crate::mm::dealloc_frame(pd_phys);
        }
    }
}

