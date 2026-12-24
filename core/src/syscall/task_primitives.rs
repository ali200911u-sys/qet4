// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! # Req #6 & Phase 2 — Microkernel Primitive Syscalls (Root Task Loader + TLS + Thread Groups)
//!
//! النواة توفر بدائيات تحميل فضاءات العنونة والخيوط لمحمّل المستخدم (Root Task):
//!   • `sys_aspace_create()` → CR3 لفضاء عنونة فارغ جديد
//!   • `sys_aspace_map(cr3, vaddr, paddr, prot)` → ربط إطار Untyped مع W^X صارم
//!   • `sys_aspace_unmap(cr3, vaddr)` → فك ربط إطار Untyped
//!   • `sys_thread_create(cr3, priority)` → PID للخيط الجديد (Embryo/Blocked)
//!   • `sys_thread_start(pid, rip, rsp)` → تفعيل الخيط
//!   • `sys_set_tls(tls_base)` / `sys_get_tls()` → إدارة سجل TLS للخيط الحالي

use crate::mm::layout::{is_valid_user_vma_range, USER_CODE_BASE, USER_SPACE_END};
use crate::mm::vma::{
    VmaRegion, check_hint, vma_insert, vma_remove_untyped,
    PROT_EXEC, PROT_READ, PROT_UNTYPED, PROT_WRITE,
};
use crate::mm::vmm;
use crate::sched;

// ── SYS_ASPACE_CREATE ───────────────────────────────────────────────────────

/// `sys_aspace_create() -> CR3 | u64::MAX`
///
/// ينشئ فضاء عنونة مستخدم جديداً فارغاً ومجموعة `AspaceGroup` مرتبطة بالمالك.
pub fn sys_aspace_create() -> u64 {
    let caller_slot = sched::current_slot();
    if !sched::check_cap(caller_slot, crate::cap::CapType::Spawn, crate::cap::CAP_WRITE) {
        return u64::MAX;
    }

    // SAFETY: Allocates an isolated user page-table root cloning shared kernel higher-half entries.
    let cr3 = match unsafe { vmm::create_user_address_space() } {
        Ok(c) => c,
        Err(_) => return u64::MAX,
    };

    let caller_pid = sched::current_pid();
    if crate::mm::aspace::create_group(
        cr3,
        caller_pid,
        0,
        0,
        crate::sched::task::DEFAULT_MEM_QUOTA_PAGES,
    )
    .is_none()
    {
        // SAFETY: Newly allocated empty address space never scheduled on any CPU.
        unsafe { vmm::free_user_address_space(cr3); }
        return u64::MAX;
    }

    cr3
}

// ── SYS_ASPACE_MAP / SYS_ASPACE_UNMAP ───────────────────────────────────────

/// `sys_aspace_map(aspace_cr3, vaddr, paddr, prot_flags) -> 0 | u64::MAX`
///
/// يربط صفحة `4KB` مُعاداً تصنيفها من `Untyped` في عنوان `vaddr` ضمن فضاء يملكه المستدعي مع فرض `W^X`.
pub fn sys_aspace_map(aspace_cr3: u64, vaddr: u64, paddr: u64, prot_flags: u64) -> u64 {
    let caller_slot = sched::current_slot();
    if !sched::check_cap(caller_slot, crate::cap::CapType::Spawn, crate::cap::CAP_WRITE)
        || !sched::check_cap(caller_slot, crate::cap::CapType::Untyped, crate::cap::CAP_WRITE)
    {
        return u64::MAX;
    }

    if (vaddr & 0xFFF) != 0
        || (paddr & 0xFFF) != 0
        || vaddr < USER_CODE_BASE
        || vaddr >= USER_SPACE_END
    {
        return u64::MAX;
    }

    let allowed = (PROT_READ | PROT_WRITE | PROT_EXEC) as u64;
    if prot_flags == 0 || (prot_flags & !allowed) != 0 {
        return u64::MAX;
    }
    if (prot_flags & (PROT_WRITE as u64) != 0) && (prot_flags & (PROT_EXEC as u64) != 0) {
        return u64::MAX; // strict W^X
    }

    if !crate::mm::untyped::is_retyped_frame(paddr)
        || crate::platform::is_protected_mmio(paddr, 4096)
    {
        return u64::MAX;
    }

    let caller_pid = sched::current_pid();
    let caller_cr3 = vmm::current_root();
    let caller_tg_idx = sched::slot_tg_idx(caller_slot);
    let target_cr3 = if aspace_cr3 == 0 || aspace_cr3 == u64::MAX {
        caller_cr3
    } else {
        aspace_cr3
    };

    let tg_idx = match crate::mm::aspace::find_owned_group(
        target_cr3,
        caller_pid,
        caller_cr3,
        caller_tg_idx,
    ) {
        Some(idx) => idx,
        None => return u64::MAX,
    };

    // SAFETY: `target_cr3` is a verified active user page-table root owned by `caller_pid`.
    if unsafe { vmm::get_mapped_pte(target_cr3, vaddr) }.is_some() {
        return u64::MAX;
    }

    let in_heap_window = is_valid_user_vma_range(vaddr, vaddr + 4096);
    if in_heap_window {
        let prot_vma = (prot_flags as u8) | PROT_UNTYPED;
        let reserved = crate::mm::aspace::with_group_mut(tg_idx, |g| {
            check_hint(&g.vma, vaddr, 1)
                && vma_insert(
                    &mut g.vma,
                    VmaRegion {
                        virt_start: vaddr,
                        page_count: 1,
                        prot: prot_vma,
                    },
                )
        })
        .unwrap_or(false);
        if !reserved {
            return u64::MAX;
        }
    }

    let mut pte_flags = vmm::PTE_USER | vmm::PTE_NO_EXEC;
    if prot_flags & (PROT_WRITE as u64) != 0 {
        pte_flags |= vmm::PTE_WRITABLE;
    }
    if prot_flags & (PROT_EXEC as u64) != 0 {
        pte_flags &= !vmm::PTE_NO_EXEC;
    }

    // SAFETY: `vaddr` is canonical user-range and unmapped; `paddr` is verified retyped `Untyped` frame.
    if unsafe { vmm::map_page_in(target_cr3, vaddr, paddr, pte_flags) }.is_err() {
        if in_heap_window {
            crate::mm::aspace::with_group_mut(tg_idx, |g| {
                let _ = vma_remove_untyped(&mut g.vma, vaddr, 1);
            });
        }
        return u64::MAX;
    }

    if target_cr3 == caller_cr3 {
        // SAFETY: Propagate new user mapping across TLBs when mapping into an active address space.
        unsafe { crate::platform::broadcast_tlb_flush(); }
    }

    0
}

/// `sys_aspace_unmap(aspace_cr3, vaddr) -> 0 | u64::MAX`
///
/// يفك ربط صفحة `4KB` كانت مربوطة بإطار `Untyped` دون إعادتها إلى `Buddy`.
pub fn sys_aspace_unmap(aspace_cr3: u64, vaddr: u64) -> u64 {
    let caller_slot = sched::current_slot();
    if !sched::check_cap(caller_slot, crate::cap::CapType::Spawn, crate::cap::CAP_WRITE)
        || !sched::check_cap(caller_slot, crate::cap::CapType::Untyped, crate::cap::CAP_WRITE)
    {
        return u64::MAX;
    }

    if (vaddr & 0xFFF) != 0 || vaddr < USER_CODE_BASE || vaddr >= USER_SPACE_END {
        return u64::MAX;
    }

    let caller_pid = sched::current_pid();
    let caller_cr3 = vmm::current_root();
    let caller_tg_idx = sched::slot_tg_idx(caller_slot);
    let target_cr3 = if aspace_cr3 == 0 || aspace_cr3 == u64::MAX {
        caller_cr3
    } else {
        aspace_cr3
    };

    let tg_idx = match crate::mm::aspace::find_owned_group(
        target_cr3,
        caller_pid,
        caller_cr3,
        caller_tg_idx,
    ) {
        Some(idx) => idx,
        None => return u64::MAX,
    };

    // SAFETY: `target_cr3` is verified owned by `caller_pid`; checking whether `vaddr` maps an `Untyped` frame.
    let phys = match unsafe { vmm::virt_to_phys(target_cr3, vaddr) } {
        Some(p) => p & !0xFFFu64,
        None => return u64::MAX,
    };
    if !crate::mm::is_frame_untyped(phys) {
        return u64::MAX;
    }

    // SAFETY: Verified `Untyped`-backed user mapping; unmapping does not return frame to Buddy.
    unsafe { vmm::unmap_page_in(target_cr3, vaddr); }

    if is_valid_user_vma_range(vaddr, vaddr + 4096) {
        crate::mm::aspace::with_group_mut(tg_idx, |g| {
            let _ = vma_remove_untyped(&mut g.vma, vaddr, 1);
        });
    }

    // SAFETY: Ensure SMP cores drop stale TLB entry for unmapped user page.
    unsafe { crate::platform::broadcast_tlb_flush(); }

    0
}

// ── SYS_THREAD_CREATE ───────────────────────────────────────────────────────

pub fn sys_thread_create(aspace_cr3: u64, priority_raw: u64) -> u64 {
    let caller_slot = sched::current_slot();
    if !sched::check_cap(caller_slot, crate::cap::CapType::Spawn, crate::cap::CAP_WRITE) {
        return u64::MAX;
    }

    let priority = (priority_raw as u8).max(4).min(14);
    let caller_pid = sched::current_pid();
    let caller_cr3 = vmm::current_root();

    let aspace = if aspace_cr3 == 0 || aspace_cr3 == u64::MAX {
        caller_cr3
    } else {
        aspace_cr3
    };

    sched::allocate_embryo_task(aspace, priority, caller_pid, caller_slot)
}

// ── SYS_THREAD_START ────────────────────────────────────────────────────────

pub fn sys_thread_start(target_pid: u64, entry_rip: u64, user_rsp: u64) -> u64 {
    if entry_rip < USER_CODE_BASE
        || entry_rip >= USER_SPACE_END
        || user_rsp < USER_CODE_BASE
        || user_rsp >= USER_SPACE_END
    {
        return u64::MAX; // EFAULT
    }

    let caller_slot = sched::current_slot();
    if !sched::check_cap(caller_slot, crate::cap::CapType::Spawn, crate::cap::CAP_WRITE) {
        return u64::MAX;
    }

    let caller_pid = sched::current_pid();
    let target_slot = match sched::find_task_slot(target_pid) {
        Some(s) => s,
        None    => return u64::MAX,
    };

    let owns_target = sched::with_task(target_slot, |t| t.parent_pid == caller_pid).unwrap_or(false);
    if !owns_target && caller_slot != 0 {
        return u64::MAX;
    }

    let (kstack_top, kstack_top_phys) = match sched::get_embryo_kstack(target_slot) {
        Some(k) => k,
        None    => return u64::MAX,
    };

    // SAFETY: `kstack_top` and `kstack_top_phys` point to the embryo task's mapped zeroed kernel stack; RIP/RSP validated in `[USER_CODE_BASE..USER_SPACE_END)`.
    let init_ctx = unsafe {
        crate::arch::build_initial_context(kstack_top, kstack_top_phys, entry_rip, user_rsp)
    };

    if sched::activate_embryo_task(target_slot, init_ctx) { 0 } else { u64::MAX }
}

// ── SYS_SET_TLS / SYS_GET_TLS ───────────────────────────────────────────────

/// `sys_set_tls(tls_base) -> 0 | u64::MAX`
pub fn sys_set_tls(tls_base: u64) -> u64 {
    if tls_base != 0 && (tls_base < USER_CODE_BASE || tls_base >= USER_SPACE_END) {
        return u64::MAX;
    }
    sched::set_current_tls(tls_base);
    0
}

/// `sys_get_tls() -> tls_base`
pub fn sys_get_tls() -> u64 {
    sched::current_slot_tls()
}
