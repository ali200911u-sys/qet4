// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # syscall/shm.rs — handlers ذاكرة مشتركة (المرحلة ⑨)

use crate::sched;

pub fn sys_shm_create(page_count: u64) -> u64 {
    let slot = sched::current_slot();
    unsafe { crate::mm::shm::sys_shm_create(page_count, slot) }
}

pub fn sys_shm_map(handle: u64, virt_hint: u64, flags: u64) -> u64 {
    let slot = sched::current_slot();
    unsafe {
        let tasks = sched::tasks_ptr();
        let cr3 = if let Some(t) = &(*tasks)[slot] { t.aspace_root } else { return u64::MAX; };
        // P53-fix: تمرير caller_slot للتحقق من صلاحية الربط (مالك أو مُمنَح)
        crate::mm::shm::sys_shm_map(handle, virt_hint, flags, cr3, slot)
    }
}

/// SYS_SHM_GRANT — يسجّل فقط أن target_pid مخوّل لربط الـ handle.
/// لا يرسم أي صفحات في فضاء الضحية (P53-fix: Grant-Token Model).
/// P119-fix: يقبل target_pid (PID حقيقي) لا target_slot (index عشوائي)
///           → يمنع Slot-Reuse Hijacking عند إعادة تدوير خانات المهام.
pub fn sys_shm_grant(handle: u64, target_pid: u64) -> u64 {
    let caller_slot = sched::current_slot();
    unsafe {
        crate::mm::shm::sys_shm_grant(handle, caller_slot, target_pid)
    }
}

pub fn sys_shm_unmap(handle: u64) -> u64 {
    let slot = sched::current_slot();
    unsafe {
        let tasks = sched::tasks_ptr();
        let cr3 = if let Some(t) = &(*tasks)[slot] { t.aspace_root } else { return u64::MAX; };
        crate::mm::shm::sys_shm_unmap(handle, slot, cr3)
    }
}
