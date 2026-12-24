// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! إدارة مجموعات فضاء العنونة والخيوط (`AspaceGroup` — Thread-Group Semantics)
//!
//! يُشارك جميع الخيوط داخل نفس العملية/فضاء العنونة (`CLONE_VM`) بنية VMA واحدة
//! وعدّاد مراجع واحد لجذر جداول الصفحات `cr3`، بحيث لا يُفكّ الـ VMA أو يُحرّر
//! `aspace_root` إلا عند موت آخر خيط في المجموعة.

use core::sync::atomic::{AtomicUsize, Ordering};
use crate::mm::vma::{
    vma_find_containing, VmaTable, PROT_ACCESS_MASK, PROT_LAZY, PROT_WRITE,
};
use crate::sync::SpinlockIrq;

pub const MAX_ASPACE_GROUPS: usize = 256;
pub const INVALID_TG_IDX: usize = usize::MAX;

pub struct AspaceGroup {
    pub active:      bool,
    pub cr3:         u64,
    pub owner_pid:   u64,
    pub tgid:        u64,
    pub thread_refs: usize,
    pub mem_pages:   AtomicUsize,
    pub mem_quota:   usize,
    pub vma:         VmaTable,
}

impl AspaceGroup {
    pub const fn const_empty() -> Self {
        Self {
            active:      false,
            cr3:         0,
            owner_pid:   0,
            tgid:        0,
            thread_refs: 0,
            mem_pages:   AtomicUsize::new(0),
            mem_quota:   0,
            vma:         VmaTable::new(),
        }
    }

    #[inline(never)]
    fn reset_in_place(
        &mut self,
        cr3: u64,
        owner_pid: u64,
        tgid: u64,
        thread_refs: usize,
        mem_quota: usize,
    ) {
        self.active = true;
        self.cr3 = cr3;
        self.owner_pid = owner_pid;
        self.tgid = tgid;
        self.thread_refs = thread_refs;
        self.mem_pages.store(0, Ordering::Relaxed);
        self.mem_quota = mem_quota;
        self.vma.clear();
    }
}

struct AspaceTable([AspaceGroup; MAX_ASPACE_GROUPS]);

impl AspaceTable {
    const fn new() -> Self {
        Self([const { AspaceGroup::const_empty() }; MAX_ASPACE_GROUPS])
    }
}

static ASPACE_GROUPS: SpinlockIrq<AspaceTable> = SpinlockIrq::new(AspaceTable::new());

/// إنشاء مجموعة فضاء عنونة جديدة (خالية من أي نسخ مؤقتة على المكدس)
pub fn create_group(
    cr3: u64,
    owner_pid: u64,
    tgid: u64,
    initial_refs: usize,
    mem_quota: usize,
) -> Option<usize> {
    if cr3 == 0 { return None; }
    let mut tbl = ASPACE_GROUPS.lock();
    let idx = tbl.0.iter().position(|g| !g.active)?;
    tbl.0[idx].reset_in_place(cr3, owner_pid, tgid, initial_refs, mem_quota);
    Some(idx)
}

/// تنفيذ عملية آمنة على `AspaceGroup` عبر فهرسها
#[inline]
pub fn with_group<R>(tg_idx: usize, f: impl FnOnce(&AspaceGroup) -> R) -> Option<R> {
    if tg_idx >= MAX_ASPACE_GROUPS { return None; }
    let tbl = ASPACE_GROUPS.lock();
    let g = &tbl.0[tg_idx];
    if g.active { Some(f(g)) } else { None }
}

/// تنفيذ تعديل آمن على `AspaceGroup` عبر فهرسها
#[inline]
pub fn with_group_mut<R>(tg_idx: usize, f: impl FnOnce(&mut AspaceGroup) -> R) -> Option<R> {
    if tg_idx >= MAX_ASPACE_GROUPS { return None; }
    let mut tbl = ASPACE_GROUPS.lock();
    let g = &mut tbl.0[tg_idx];
    if g.active { Some(f(g)) } else { None }
}

/// التحقق من حق `caller_pid` أو `caller_cr3` على `target_cr3` وإرجاع `tg_idx`
pub fn find_owned_group(target_cr3: u64, caller_pid: u64, caller_cr3: u64, caller_tg_idx: usize) -> Option<usize> {
    if target_cr3 == 0 { return None; }
    let tbl = ASPACE_GROUPS.lock();
    if target_cr3 == caller_cr3 && caller_tg_idx < MAX_ASPACE_GROUPS {
        let g = &tbl.0[caller_tg_idx];
        if g.active && g.cr3 == caller_cr3 {
            return Some(caller_tg_idx);
        }
    }
    tbl.0.iter().position(|g| g.active && g.cr3 == target_cr3 && g.owner_pid == caller_pid)
}

/// ربط خيط جديد بمجموعة قائمة (`CLONE_VM`) أو بفضاء أنشأه الوالد عبر `sys_aspace_create`
pub fn attach_thread(
    target_cr3: u64,
    caller_pid: u64,
    caller_cr3: u64,
    caller_tg_idx: usize,
) -> Option<(usize, u64)> {
    let mut tbl = ASPACE_GROUPS.lock();
    if target_cr3 == caller_cr3 && caller_tg_idx < MAX_ASPACE_GROUPS {
        let g = &mut tbl.0[caller_tg_idx];
        if g.active && g.cr3 == caller_cr3 {
            g.thread_refs = g.thread_refs.saturating_add(1);
            return Some((caller_tg_idx, g.tgid));
        }
    }
    let idx = tbl.0.iter().position(|g| g.active && g.cr3 == target_cr3 && g.owner_pid == caller_pid)?;
    tbl.0[idx].thread_refs = tbl.0[idx].thread_refs.saturating_add(1);
    Some((idx, tbl.0[idx].tgid))
}

/// تثبيت `tgid` لفضاء أُنشئ عبر `sys_aspace_create` عند ربط أول خيط فيه
pub fn set_group_tgid_if_unset(tg_idx: usize, leader_pid: u64) -> u64 {
    if tg_idx >= MAX_ASPACE_GROUPS { return leader_pid; }
    let mut tbl = ASPACE_GROUPS.lock();
    let g = &mut tbl.0[tg_idx];
    if g.active && g.tgid == 0 {
        g.tgid = leader_pid;
    }
    g.tgid
}

/// فك ارتباط خيط واحد عند خطأ مبكر (rollback) أو حصد؛ يعيد `Some((cr3, VmaTable))` فقط إذا هبط `thread_refs` إلى 0
pub fn release_thread_ref(tg_idx: usize) -> Option<(u64, VmaTable)> {
    if tg_idx >= MAX_ASPACE_GROUPS { return None; }
    let mut tbl = ASPACE_GROUPS.lock();
    let g = &mut tbl.0[tg_idx];
    if !g.active { return None; }
    g.thread_refs = g.thread_refs.saturating_sub(1);
    if g.thread_refs > 0 {
        return None;
    }
    g.active = false;
    let cr3 = g.cr3;
    g.cr3 = 0;
    g.owner_pid = 0;
    g.tgid = 0;
    let vma_owned = core::mem::replace(&mut g.vma, VmaTable::new());
    Some((cr3, vma_owned))
}

/// فحص `PROT_LAZY` لخطأ صفحة (Demand Paging) في `root_phys` دون حيازة قفل المجدول
pub fn resolve_lazy_vma(root_phys: u64, page_virt: u64, need_write: bool) -> Option<u8> {
    let tbl = ASPACE_GROUPS.lock();
    for g in tbl.0.iter() {
        if g.active && g.cr3 == root_phys && g.thread_refs > 0 {
            if let Some(reg) = vma_find_containing(&g.vma, page_virt) {
                if (reg.prot & PROT_LAZY) == 0 || (reg.prot & PROT_ACCESS_MASK) == 0 {
                    return None;
                }
                if need_write && (reg.prot & PROT_WRITE) == 0 {
                    return None;
                }
                return Some(reg.prot);
            }
        }
    }
    None
}

/// تنظيف فضاءات `sys_aspace_create` غير المشغّلة التي مات مالكها قبل إطلاق أي خيط
pub fn reap_orphan_created_aspaces(dead_pid: u64) {
    if dead_pid == 0 { return; }
    loop {
        let orphan_cr3 = {
            let mut tbl = ASPACE_GROUPS.lock();
            let mut found = 0u64;
            for g in tbl.0.iter_mut() {
                if g.active && g.owner_pid == dead_pid && g.thread_refs == 0 && g.cr3 != 0 {
                    found = g.cr3;
                    g.active = false;
                    g.cr3 = 0;
                    g.owner_pid = 0;
                    g.vma.clear();
                    break;
                }
            }
            found
        };
        if orphan_cr3 == 0 {
            break;
        }
        // SAFETY: Orphaned embryonic address space had 0 live threads and owner is dead.
        unsafe { crate::mm::vmm::free_user_address_space(orphan_cr3); }
    }
}
