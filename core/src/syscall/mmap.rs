// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! sys_mmap / sys_munmap — ذاكرة ديناميكية لتطبيقات المستخدم (⑮)
//!
//! SYS_MMAP   = 26: sys_mmap(addr_hint, size, prot_flags) → virt_addr | u64::MAX
//! SYS_MUNMAP = 27: sys_munmap(addr, size)                → 0          | u64::MAX

use crate::mm::{
    self,
    layout::{is_valid_user_vma_range, USER_CODE_BASE, USER_HEAP_BASE},
    vmm::{self, map_page_in, PTE_USER, PTE_WRITABLE, PTE_NO_EXEC},
    PAGE_SIZE, alloc_frame, dealloc_frame,
};
use crate::mm::vma::{
    VmaRegion, VmaTable,
    PROT_ACCESS_MASK, PROT_READ, PROT_EXEC, PROT_WRITE, PROT_DMA_PINNED, PROT_INITRD,
    PROT_LAZY, PROT_SHM, PROT_UNTYPED,
    check_hint, find_free_virt, vma_insert, vma_protect, vma_remove,
};

// ── sys_mmap ─────────────────────────────────────────────────────────────────

/// الحد الأقصى للتخصيص الفوري في طلب `sys_mmap` واحد (4096 × 4KB = 16MB)
const MAX_MMAP_PAGES: usize = 4096;
/// الحد الأقصى للتخصيص الكسول (`PROT_LAZY`) في طلب واحد (16384 × 4KB = 64MB)
const MAX_LAZY_MMAP_PAGES: usize = 16_384;

pub fn sys_mmap(addr_hint: u64, size: u64, prot: u64) -> u64 {
    if size == 0 { return u64::MAX; }

    let pages_u64 = (size + PAGE_SIZE as u64 - 1) / PAGE_SIZE as u64;
    if pages_u64 > MAX_LAZY_MMAP_PAGES as u64 { return u64::MAX; }
    let pages = pages_u64 as usize;

    let prot_raw = prot as u8;
    let allowed_mask = PROT_READ | PROT_WRITE | PROT_EXEC | PROT_LAZY;
    if (prot_raw & !allowed_mask) != 0 {
        return u64::MAX;
    }
    let is_lazy = (prot_raw & PROT_LAZY) != 0;
    if !is_lazy && pages > MAX_MMAP_PAGES {
        return u64::MAX;
    }

    // ② تحديد pte_flags من PROT bits مع فرض W^X الصارم ودعم PROT_NONE
    if (prot_raw & PROT_WRITE != 0) && (prot_raw & PROT_EXEC != 0) {
        return u64::MAX; // W^X violation
    }
    let mut pte_flags = PTE_NO_EXEC;
    if prot_raw & PROT_ACCESS_MASK != 0 {
        pte_flags |= PTE_USER;
    }
    if prot_raw & PROT_WRITE != 0 { pte_flags |= PTE_WRITABLE; }
    if prot_raw & PROT_EXEC  != 0 { pte_flags &= !PTE_NO_EXEC; }

    let slot = crate::sched::current_slot();
    let tg_idx = crate::sched::slot_tg_idx(slot);
    let cr3 = match crate::sched::with_task(slot, |task| task.aspace_root) {
        Some(c) if c != 0 => c,
        _ => return u64::MAX,
    };
    let (quota_ok, virt_base_opt) = match crate::mm::aspace::with_group(tg_idx, |g| {
        let used = g.mem_pages.load(core::sync::atomic::Ordering::Relaxed);
        let q_ok = used.saturating_add(pages) <= g.mem_quota;
        let v_opt = if addr_hint != 0 {
            let hint = addr_hint & !0xFFF;
            if check_hint(&g.vma, hint, pages) { Some(hint) } else { None }
        } else {
            find_free_virt(&g.vma, pages)
        };
        (q_ok, v_opt)
    }) {
        Some(v) => v,
        None    => return u64::MAX,
    };

    if !quota_ok {
        crate::serial_log!("[mmap] EDQUOT: slot {} exceeded memory quota\n", slot);
        return u64::MAX;
    }
    let virt_base = match virt_base_opt {
        Some(v) => v,
        None    => return u64::MAX,
    };

    // ④ فحص نهائي للحدود (checked_add لمنع Integer Overflow)
    let virt_end = match virt_base.checked_add((pages * PAGE_SIZE) as u64) {
        Some(e) => e,
        None    => return u64::MAX,
    };
    if !is_valid_user_vma_range(virt_base, virt_end) { return u64::MAX; }

    // مسار الحجز الكسول (Demand Paging): تسجيل الـ VMA فوراً دون تخصيص إطارات مسبقاً
    if is_lazy {
        let region = VmaRegion { virt_start: virt_base, page_count: pages, prot: prot_raw };
        let vma_ok = crate::mm::aspace::with_group_mut(tg_idx, |g| {
            let used = g.mem_pages.load(core::sync::atomic::Ordering::Relaxed);
            if used.saturating_add(pages) > g.mem_quota {
                return false;
            }
            if !check_hint(&g.vma, virt_base, pages) {
                return false;
            }
            if !vma_insert(&mut g.vma, region) {
                return false;
            }
            g.mem_pages.fetch_add(pages, core::sync::atomic::Ordering::Relaxed);
            true
        }).unwrap_or(false);
        return if vma_ok { virt_base } else { u64::MAX };
    }

    // ⑤ حجز الإطارات الفورية مع Rollback خارج قفل الجدولة
    for i in 0..pages {
        let frame = match alloc_frame() {
            Some(f) => f,
            None => {
                for j in 0..i {
                    let vj = virt_base + (j * PAGE_SIZE) as u64;
                    // SAFETY: Unmapping and freeing frames allocated solely for this failed sys_mmap.
                    unsafe {
                        if let Some(pj) = vmm::virt_to_phys(cr3, vj) {
                            vmm::unmap_page_in(cr3, vj);
                            dealloc_frame(pj);
                        }
                    }
                }
                return u64::MAX; // OOM
            }
        };
        // SAFETY: `frame` is a newly allocated exclusive 4KB physical page reachable via DPM.
        unsafe { core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(frame), 0, PAGE_SIZE); }
        let v = virt_base + (i * PAGE_SIZE) as u64;
        // SAFETY: Mapping freshly zeroed frame into validated user range `[virt_base..virt_end)`.
        if unsafe { map_page_in(cr3, v, frame, pte_flags) }.is_err() {
            // SAFETY: Freeing `frame` that failed to map and rolling back prior pages `0..i`.
            unsafe { dealloc_frame(frame); }
            for j in 0..i {
                let vj = virt_base + (j * PAGE_SIZE) as u64;
                // SAFETY: Unmapping and freeing partially mapped user pages on failure.
                unsafe {
                    if let Some(pj) = vmm::virt_to_phys(cr3, vj) {
                        vmm::unmap_page_in(cr3, vj);
                        dealloc_frame(pj);
                    }
                }
            }
            return u64::MAX;
        }
    }

    // ⑥ تسجيل الـ VMA وتحديث عداد الذاكرة في AspaceGroup
    let region = VmaRegion { virt_start: virt_base, page_count: pages, prot: prot_raw };
    let vma_ok = crate::mm::aspace::with_group_mut(tg_idx, |g| {
        let used = g.mem_pages.load(core::sync::atomic::Ordering::Relaxed);
        if used.saturating_add(pages) > g.mem_quota {
            return false;
        }
        if !check_hint(&g.vma, virt_base, pages) {
            return false;
        }
        if !vma_insert(&mut g.vma, region) {
            return false;
        }
        g.mem_pages.fetch_add(pages, core::sync::atomic::Ordering::Relaxed);
        true
    }).unwrap_or(false);

    if !vma_ok {
        for j in 0..pages {
            let vj = virt_base + (j * PAGE_SIZE) as u64;
            // SAFETY: Rolling back mappings and freeing frames after VMA insertion failed.
            unsafe {
                if let Some(pj) = vmm::virt_to_phys(cr3, vj) {
                    vmm::unmap_page_in(cr3, vj);
                    dealloc_frame(pj);
                }
            }
        }
        return u64::MAX;
    }

    virt_base
}

// ── sys_mprotect ──────────────────────────────────────────────────────────────

/// `sys_mprotect(addr, size, prot) -> 0 | err`
///
/// تعديل صلاحيات الحماية (`PROT_NONE` / `PROT_READ` / `PROT_WRITE` / `PROT_EXEC`) لنطاق صفحات
/// مع فرض `W^X` الصارم، يدعم `.relro` والحماية الصفريّة لصفحات حراسة المكدسات.
pub fn sys_mprotect(addr: u64, size: u64, prot: u64) -> u64 {
    use qet4_abi::errno;
    if size == 0 || (addr & 0xFFF) != 0 {
        return errno::err(errno::EINVAL);
    }
    if (prot & !(PROT_ACCESS_MASK as u64)) != 0 {
        return errno::err(errno::EINVAL);
    }
    let access = prot as u8;
    if (access & PROT_WRITE != 0) && (access & PROT_EXEC != 0) {
        return errno::err(errno::EACCES); // strict W^X
    }

    let pages_u64 = (size + PAGE_SIZE as u64 - 1) / PAGE_SIZE as u64;
    if pages_u64 == 0 || pages_u64 > MAX_LAZY_MMAP_PAGES as u64 {
        return errno::err(errno::EINVAL);
    }
    let pages = pages_u64 as usize;
    let end = match addr.checked_add(pages_u64 * PAGE_SIZE as u64) {
        Some(e) => e,
        None    => return errno::err(errno::EINVAL),
    };

    let slot = crate::sched::current_slot();
    let tg_idx = crate::sched::slot_tg_idx(slot);
    let cr3 = match crate::sched::with_task(slot, |task| task.aspace_root) {
        Some(c) if c != 0 => c,
        _ => return errno::err(errno::EINVAL),
    };

    let mut leaf_flags = vmm::PTE_NO_EXEC;
    if access != 0 {
        leaf_flags |= PTE_USER;
    }
    if access & PROT_WRITE != 0 { leaf_flags |= PTE_WRITABLE; }
    if access & PROT_EXEC  != 0 { leaf_flags &= !PTE_NO_EXEC; }

    let in_vma = is_valid_user_vma_range(addr, end);
    if in_vma {
        let updated = crate::mm::aspace::with_group_mut(tg_idx, |g| {
            vma_protect(&mut g.vma, addr, pages, access)
        })
        .unwrap_or(false);
        if !updated {
            return errno::err(errno::ENOMEM);
        }
    } else if addr >= USER_CODE_BASE && end <= USER_HEAP_BASE {
        // السماح بتقييد صلاحيات مقاطع ELF المحملة مسبقاً (.relro) فقط على صفحات غير خاصة
        for i in 0..pages {
            let v = addr + (i * PAGE_SIZE) as u64;
            // SAFETY: Inspecting current task's page table entries inside `[USER_CODE_BASE..USER_HEAP_BASE)`.
            let pte = match unsafe { vmm::get_mapped_pte(cr3, v) } {
                Some(p) => p,
                None    => return errno::err(errno::ENOMEM),
            };
            if (pte & (vmm::PTE_PCD | vmm::PTE_SHM | vmm::PTE_COW)) != 0 {
                return errno::err(errno::EACCES);
            }
        }
    } else {
        return errno::err(errno::EINVAL);
    }

    for i in 0..pages {
        let v = addr + (i * PAGE_SIZE) as u64;
        // SAFETY: `v` belongs to caller's validated VMA/ELF region; applying W^X leaf flags cleanly.
        unsafe {
            vmm::set_page_flags_in(cr3, v, leaf_flags);
            crate::arch::flush(v);
        }
    }
    // SAFETY: Broadcast TLB invalidation across SMP cores sharing `cr3`.
    unsafe { crate::platform::broadcast_tlb_flush(); }
    0
}

// ── sys_munmap ────────────────────────────────────────────────────────────────

/// تحرير منطقة ذاكرة سبق حجزها بـ sys_mmap.
pub fn sys_munmap(addr: u64, size: u64) -> u64 {
    if size == 0 || addr == 0 { return u64::MAX; }

    let addr  = addr & !0xFFF;
    let pages = ((size + PAGE_SIZE as u64 - 1) / PAGE_SIZE as u64) as usize;
    let slot  = crate::sched::current_slot();
    let tg_idx = crate::sched::slot_tg_idx(slot);
    let cr3 = match crate::sched::with_task(slot, |task| task.aspace_root) {
        Some(c) if c != 0 => c,
        _ => return u64::MAX,
    };

    let freed = crate::mm::aspace::with_group_mut(tg_idx, |g| {
        vma_remove(&mut g.vma, addr, pages)
    }).unwrap_or(0);
    if freed == 0 {
        return u64::MAX;
    }

    for i in 0..pages {
        let virt = addr + (i * PAGE_SIZE) as u64;
        // SAFETY: VMA ownership removed above; unmapping user page before freeing its exclusive frame.
        unsafe {
            if let Some(phys) = vmm::virt_to_phys(cr3, virt) {
                vmm::unmap_page_in(cr3, virt);
                mm::dealloc_frame(phys);
            }
        }
    }

    crate::mm::aspace::with_group(tg_idx, |g| {
        let cur = g.mem_pages.load(core::sync::atomic::Ordering::Relaxed);
        g.mem_pages.fetch_sub(freed.min(cur), core::sync::atomic::Ordering::Relaxed);
    });

    0
}

// ── تحرير VMAs عند موت العملية (يُستدعى من reap_dead_task) ──────────────────

/// يُحرر كل VMAs عملية ميتة — يُستدعى من sched::reap_dead_task
///
/// # Safety
/// يجب استدعاؤه فقط لعملية ميتة لم تعد نشطة على أي معالج ولن تُستخدم خرائط `cr3` مجدداً.
pub unsafe fn free_all_vmas(vmas: &mut VmaTable, cr3: u64) {
    for region in vmas.0.drain(..) {
        if region.prot & (PROT_INITRD | PROT_SHM | PROT_UNTYPED) != 0 {
            for i in 0..region.page_count {
                let virt = region.virt_start + (i * PAGE_SIZE) as u64;
                vmm::unmap_page_in(cr3, virt);
            }
        } else if region.prot & PROT_DMA_PINNED != 0 {
            if let Some(phys_base) = vmm::virt_to_phys(cr3, region.virt_start) {
                for i in 0..region.page_count {
                    let virt = region.virt_start + (i * PAGE_SIZE) as u64;
                    vmm::unmap_page_in(cr3, virt);
                }
                mm::dealloc_contiguous(phys_base, region.page_count);
            }
        } else {
            for i in 0..region.page_count {
                let virt = region.virt_start + (i * PAGE_SIZE) as u64;
                if let Some(phys) = vmm::virt_to_phys(cr3, virt) {
                    let is_ram = crate::mm::is_ram_range(phys, phys + PAGE_SIZE as u64)
                        && !crate::mm::is_frame_pinned(phys)
                        && !crate::mm::is_frame_untyped(phys);
                    vmm::unmap_page_in(cr3, virt);
                    if is_ram {
                        mm::dealloc_frame(phys);
                    }
                }
            }
        }
    }
}
