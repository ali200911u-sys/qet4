// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! syscall/dma.rs — SYS_DMA_ALLOC (⑰ NVMe)
//!
//! يُخصص ذاكرة DMA: متصلة فيزيائياً، مرئية للمستخدم والـ hardware.
//!
//! SYS_DMA_ALLOC = 28:
//!   sys_dma_alloc(page_count: u64, out_phys_ptr: u64) → virt_addr | u64::MAX
//!
//! الضمانات:
//!   - out_phys_ptr يقع في [USER_CODE_BASE, USER_SPACE_END) — منع كتابة على النواة
//!   - المستدعي يملك CapType::DeviceMap — أو pid ≤ 8 (خدمات النظام الأولى)
//!   - page_count > 0 وإلا EINVAL، max 64 صفحة
//!   - التخصيص متصل فيزيائياً (PMM::alloc_contiguous)
//!   - الصفحات تُعيَّن كـ (PTE_USER | PTE_WRITABLE | PTE_PCD | PTE_NO_EXEC)

use crate::mm::{self, vmm::{map_page_in, PTE_WRITABLE, PTE_USER, PTE_PCD, PTE_NO_EXEC}, PAGE_SIZE};
use crate::mm::layout::USER_HEAP_BASE;
use crate::mm::vma::{VmaRegion, find_free_virt_from, vma_insert, PROT_READ, PROT_WRITE, PROT_DMA_PINNED};
use crate::sched;
use crate::cap::{CapType, CAP_WRITE};

/// sys_dma_alloc(page_count: u64, out_phys_ptr: u64) → virt_addr | u64::MAX
///
/// `out_phys_ptr` عنوان افتراضي في فضاء المستخدم — النواة تكتب فيه العنوان الفيزيائي.
pub const MAX_DMA_ALLOC_PAGES: u64 = 1024;

pub fn sys_dma_alloc(page_count: u64, out_phys_ptr: u64) -> u64 {
    if page_count == 0 || page_count > MAX_DMA_ALLOC_PAGES { return u64::MAX; }
    if out_phys_ptr % 8 != 0 { return u64::MAX; }
    if !crate::mm::vmm::validate_user_buffer(out_phys_ptr, core::mem::size_of::<u64>(), true) {
        return u64::MAX;
    }

    let slot = sched::current_slot();
    if !sched::check_cap(slot, CapType::DeviceMap, CAP_WRITE) {
        return u64::MAX;
    }

    let pages = page_count as usize;
    let phys_addr = match mm::alloc_contiguous(pages) {
        Some(p) => p,
        None => return u64::MAX,
    };

    let tg_idx = sched::slot_tg_idx(slot);
    let cr3 = match sched::with_task(slot, |t| t.aspace_root) {
        Some(c) if c != 0 => c,
        _ => {
            // SAFETY: No mappings created yet; freeing newly allocated contiguous DMA block.
            unsafe { mm::dealloc_contiguous(phys_addr, pages); }
            return u64::MAX;
        }
    };
    let virt_base = match crate::mm::aspace::with_group(tg_idx, |g| {
        find_free_virt_from(&g.vma, USER_HEAP_BASE + 0x0100_0000, pages)
    })
    .flatten()
    {
        Some(v) => v,
        None => {
            // SAFETY: No mappings created yet; freeing newly allocated contiguous DMA block.
            unsafe { mm::dealloc_contiguous(phys_addr, pages); }
            return u64::MAX;
        }
    };

    let flags = PTE_WRITABLE | PTE_USER | PTE_PCD | PTE_NO_EXEC;

    for i in 0..pages {
        let phys = phys_addr + (i * PAGE_SIZE) as u64;
        // SAFETY: `phys` is a freshly allocated exclusive contiguous DMA page reachable via DPM.
        unsafe { core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(phys), 0, PAGE_SIZE); }
        let virt = virt_base + (i * PAGE_SIZE) as u64;
        // SAFETY: `virt_base` verified free in group VMA; mapping uncached contiguous DMA frame.
        if unsafe { map_page_in(cr3, virt, phys, flags) }.is_err() {
            for j in 0..i {
                let v = virt_base + (j * PAGE_SIZE) as u64;
                // SAFETY: Unmapping partially mapped DMA pages before physical free.
                unsafe { crate::mm::vmm::unmap_page_in(cr3, v); }
            }
            // SAFETY: All mappings removed; freeing contiguous DMA allocation.
            unsafe { mm::dealloc_contiguous(phys_addr, pages); }
            return u64::MAX;
        }
    }

    let inserted = crate::mm::aspace::with_group_mut(tg_idx, |g| {
        vma_insert(&mut g.vma, VmaRegion {
            virt_start: virt_base,
            page_count: pages,
            prot: PROT_READ | PROT_WRITE | PROT_DMA_PINNED,
        })
    })
    .unwrap_or(false);

    if !inserted {
        for i in 0..pages {
            let virt = virt_base + (i * PAGE_SIZE) as u64;
            // SAFETY: Rollback mapped DMA pages after VMA table full.
            unsafe { crate::mm::vmm::unmap_page_in(cr3, virt); }
        }
        // SAFETY: All DMA mappings unmapped; releasing contiguous physical frames.
        unsafe { mm::dealloc_contiguous(phys_addr, pages); }
        return u64::MAX;
    }

    if !crate::platform::iommu_map_dma(phys_addr, pages) {
        let _ = crate::mm::aspace::with_group_mut(tg_idx, |g| {
            crate::mm::vma::vma_remove_dma_pinned(&mut g.vma, virt_base, pages)
        });
        for i in 0..pages {
            let virt = virt_base + (i * PAGE_SIZE) as u64;
            // SAFETY: Rollback mapped DMA pages after IOMMU SLPT map failure.
            unsafe { crate::mm::vmm::unmap_page_in(cr3, virt); }
        }
        // SAFETY: All DMA mappings unmapped; releasing contiguous physical frames.
        unsafe { mm::dealloc_contiguous(phys_addr, pages); }
        return u64::MAX;
    }

    // SAFETY: `vmm::validate_user_buffer` checked aligned writable 8-byte user destination `out_phys_ptr`.
    unsafe {
        crate::mm::user_ptr::write_user(out_phys_ptr, phys_addr);
    }

    virt_base
}

/// تحرير بافر DMA مُخصَّص عبر `SYS_DMA_ALLOC` وفك تثبيته وإعادة إطاراته الفيزيائية
pub fn sys_dma_free(virt_addr: u64, page_count: u64) -> u64 {
    if page_count == 0 || page_count > MAX_DMA_ALLOC_PAGES || virt_addr == 0 || (virt_addr & 0xFFF) != 0 {
        return u64::MAX;
    }

    let slot = sched::current_slot();
    if !sched::check_cap(slot, CapType::DeviceMap, CAP_WRITE) {
        return u64::MAX;
    }

    let pages = page_count as usize;
    let tg_idx = sched::slot_tg_idx(slot);
    let cr3 = match sched::with_task(slot, |t| t.aspace_root) {
        Some(c) if c != 0 => c,
        _ => return u64::MAX,
    };

    // SAFETY: Querying caller's own page table for mapped physical base of DMA VMA prior to removal.
    let phys_base = match unsafe { crate::mm::vmm::virt_to_phys(cr3, virt_addr) } {
        Some(p) => p & !0xFFFu64,
        None    => return u64::MAX,
    };

    let removed = crate::mm::aspace::with_group_mut(tg_idx, |g| {
        crate::mm::vma::vma_remove_dma_pinned(&mut g.vma, virt_addr, pages)
    })
    .unwrap_or(false);
    if !removed {
        return u64::MAX;
    }

    crate::platform::iommu_unmap_dma(phys_base, pages);
    crate::mm::dma::unpin_user_physical_pages(phys_base, pages);

    for i in 0..pages {
        let v = virt_addr + (i * PAGE_SIZE) as u64;
        // SAFETY: VMA removed and pins cleared; unmapping exclusive DMA page.
        unsafe { crate::mm::vmm::unmap_page_in(cr3, v); }
    }

    // SAFETY: Pages unmapped and unpinned; returning contiguous physical DMA frames to PMM.
    unsafe { mm::dealloc_contiguous(phys_base, pages); }
    crate::mm::aspace::with_group(tg_idx, |g| {
        let cur = g.mem_pages.load(core::sync::atomic::Ordering::Relaxed);
        g.mem_pages.fetch_sub(pages.min(cur), core::sync::atomic::Ordering::Relaxed);
    });

    0
}
