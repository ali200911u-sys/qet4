// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # syscall/shm.rs — handlers ذاكرة مشتركة (المرحلة ⑨)

use crate::sched;

pub fn sys_shm_create(page_count: u64) -> u64 {
    let slot = sched::current_slot();
    crate::mm::shm::sys_shm_create(page_count, slot)
}

pub fn sys_shm_map(handle: u64, virt_hint: u64, flags: u64, page_offset: u64, map_pages: u64) -> u64 {
    let slot = sched::current_slot();
    let cr3 = sched::with_task(slot, |t| t.aspace_root).unwrap_or(0);
    if cr3 == 0 { return u64::MAX; }
    // P53-fix: تمرير caller_slot للتحقق من صلاحية الربط (مالك أو مُمنَح) وتمرير النطاق الجزئي
    crate::mm::shm::sys_shm_map(handle, virt_hint, flags, page_offset, map_pages, cr3, slot)
}

/// SYS_SHM_GRANT — يسجّل فقط أن target_pid مخوّل لربط الـ handle.
pub fn sys_shm_grant(handle: u64, target_pid: u64) -> u64 {
    let caller_slot = sched::current_slot();
    crate::mm::shm::sys_shm_grant(handle, caller_slot, target_pid)
}

pub fn sys_shm_unmap(handle: u64) -> u64 {
    let slot = sched::current_slot();
    let cr3 = sched::with_task(slot, |t| t.aspace_root).unwrap_or(0);
    if cr3 == 0 { return u64::MAX; }
    crate::mm::shm::sys_shm_unmap(handle, slot, cr3)
}
