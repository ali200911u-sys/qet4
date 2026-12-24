// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # kernel/mm/shm.rs — الذاكرة المشتركة Zero-Copy (المرحلة ⑨)
///
/// Phase 35-A: تطهير كامل من `static mut` — الجدول مُغلَّف بـ `SpinlockIrq`
///
/// - SYS_SHM_CREATE: حجز إطارات فيزيائية → handle
/// - SYS_SHM_MAP:    ربط الإطارات بفضاء المستدعي
/// - SYS_SHM_GRANT:  ربط نفس الإطارات بعملية أخرى (Zero-Copy)
/// - SYS_SHM_UNMAP:  فك الربط + ref_count -= 1 + تحرير لو 0

use crate::mm::{alloc_frame, PAGE_SIZE};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};
use qet4_abi::errno;
use qet4_cap::{CAP_GRANT, CAP_READ, CAP_WRITE, CSPACE_SIZE, CapType, Capability, cdt::{CapRef, cdt_register_root}};
use crate::mm::vmm::{map_page_in, unmap_page_in, PTE_WRITABLE, PTE_USER, PTE_NO_EXEC};
use crate::mm::vma::{VmaRegion, check_hint, find_free_virt_from, vma_insert, vma_remove_shm, PROT_READ, PROT_WRITE, PROT_SHM};
use qet4_sync::SpinlockIrq;

/// الحد الأقصى لصفحات كائن SHM واحد (32MB = 8192 صفحة)
pub const MAX_SHM_PAGES: usize = 8192;

/// الحد الأقصى لكائنات SHM المتزامنة في النظام
pub const MAX_SHM_OBJECTS: usize = 64;

/// P43-fix: الحد الأقصى لمناطق الربط بكائن SHM واحد في نفس الوقت
pub const MAX_SHM_ATTACHMENTS: usize = 16;

/// flags الصلاحيات
pub const SHM_WRITE: u8 = 2;

/// P43-fix: سجل ربط عملية (أو نطاق جزئي) بكائن SHM
#[derive(Clone, Copy)]
struct ShmMapping {
    cr3:        u64,   // CR3 للعملية المرتبطة (0 = خانة فارغة)
    virt_base:  u64,   // العنوان الافتراضي الذي رُبط فيه الكائن
    page_count: usize, // عدد الصفحات المربوطة في هذا المدى الجزئي
    task_slot:  usize, // slot المهمة المنشئة لهذا الربط داخل مجموعة الخيوط
    cap_slot:   u64,   // فتحة الـ CSpace المستخدمة في الربط (u64::MAX للمعرّف المباشر)
}

impl ShmMapping {
    const fn empty() -> Self {
        ShmMapping {
            cr3: 0,
            virt_base: 0,
            page_count: 0,
            task_slot: usize::MAX,
            cap_slot: u64::MAX,
        }
    }
    fn is_active(&self) -> bool { self.cr3 != 0 }
}

/// كائن ذاكرة مشتركة
pub struct ShmObject {
    pub frames:     Vec<u64>,
    pub page_count: usize,
    pub owner_slot: usize,
    /// P204-fix: PID حقيقي للمالك — يمنع Slot-Reuse Aliasing
    pub owner_pid:  u64,
    /// Req #11: عداد إسناد ذري — يمنع Double Free عند خروج عمليات متزامنة
    pub ref_count:  AtomicU32,
    pub valid:      bool,
    mappings:       [ShmMapping; MAX_SHM_ATTACHMENTS],
    pub granted_to: [usize; MAX_SHM_ATTACHMENTS],
}

impl ShmObject {
    const fn empty() -> Self {
        ShmObject {
            frames:     Vec::new(),
            page_count: 0,
            owner_slot: 0,
            owner_pid:  0,
            ref_count:  AtomicU32::new(0),
            valid:      false,
            mappings:   [ShmMapping::empty(); MAX_SHM_ATTACHMENTS],
            granted_to: [usize::MAX; MAX_SHM_ATTACHMENTS],
        }
    }

    fn take_reset(&mut self) -> Vec<u64> {
        let frames = core::mem::take(&mut self.frames);
        self.page_count = 0;
        self.owner_slot = 0;
        self.owner_pid = 0;
        self.ref_count.store(0, Ordering::Relaxed);
        self.valid = false;
        self.mappings = [ShmMapping::empty(); MAX_SHM_ATTACHMENTS];
        self.granted_to = [usize::MAX; MAX_SHM_ATTACHMENTS];
        frames
    }

    fn find_free_mapping(&self) -> Option<usize> {
        self.mappings.iter().position(|m| !m.is_active())
    }

    fn find_mapping_by_cr3(&self, cr3: u64) -> Option<usize> {
        self.mappings.iter().position(|m| m.cr3 == cr3 && m.is_active())
    }

    fn find_mapping_exact(&self, cr3: u64, virt_base: u64) -> Option<usize> {
        self.mappings.iter().position(|m| m.cr3 == cr3 && m.virt_base == virt_base && m.is_active())
    }

    /// تسجيل ربط جديد → true إذا نجح، false إذا امتلأت المصفوفة
    fn add_mapping(
        &mut self,
        cr3: u64,
        virt_base: u64,
        page_count: usize,
        task_slot: usize,
        cap_slot: u64,
    ) -> bool {
        if let Some(i) = self.find_mapping_exact(cr3, virt_base) {
            self.mappings[i].page_count = page_count;
            self.mappings[i].task_slot = task_slot;
            self.mappings[i].cap_slot = cap_slot;
            return true;
        }
        if let Some(i) = self.find_free_mapping() {
            self.mappings[i] = ShmMapping { cr3, virt_base, page_count, task_slot, cap_slot };
            true
        } else {
            false
        }
    }

    fn remove_mapping(&mut self, cr3: u64) -> Option<(u64, u64, usize)> {
        let i = self.find_mapping_by_cr3(cr3)?;
        let m = self.mappings[i];
        self.mappings[i] = ShmMapping::empty();
        Some((m.cr3, m.virt_base, m.page_count))
    }

    fn remove_mapping_for_cap(
        &mut self,
        cr3: u64,
        task_slot: usize,
        cap_slot: u64,
    ) -> Option<(u64, u64, usize)> {
        let i = self.mappings.iter().position(|m| {
            m.is_active()
                && m.cr3 == cr3
                && m.task_slot == task_slot
                && (cap_slot == u64::MAX || m.cap_slot == cap_slot)
        })?;
        let m = self.mappings[i];
        self.mappings[i] = ShmMapping::empty();
        Some((m.cr3, m.virt_base, m.page_count))
    }

    fn remove_mapping_exact(&mut self, cr3: u64, virt_base: u64) -> Option<(u64, u64, usize)> {
        let i = self.find_mapping_exact(cr3, virt_base)?;
        let m = self.mappings[i];
        self.mappings[i] = ShmMapping::empty();
        Some((m.cr3, m.virt_base, m.page_count))
    }

    fn grant_slot(&mut self, slot: usize) -> bool {
        if self.granted_to.iter().any(|&s| s == slot) { return true; }
        if let Some(i) = self.granted_to.iter().position(|&s| s == usize::MAX) {
            self.granted_to[i] = slot;
            true
        } else {
            false
        }
    }

    fn revoke_grant(&mut self, slot: usize) {
        for s in self.granted_to.iter_mut() {
            if *s == slot { *s = usize::MAX; }
        }
    }

    pub fn is_granted(&self, slot: usize) -> bool {
        self.owner_slot == slot || self.granted_to.iter().any(|&s| s == slot)
    }
}

struct ShmTable {
    objects: [ShmObject; MAX_SHM_OBJECTS],
}

impl ShmTable {
    const fn empty() -> Self {
        const EMPTY: ShmObject = ShmObject::empty();
        ShmTable { objects: [EMPTY; MAX_SHM_OBJECTS] }
    }

    fn find_free(&self) -> Option<usize> {
        self.objects.iter().position(|o| !o.valid)
    }
}

static SHM_TABLE: SpinlockIrq<ShmTable> = SpinlockIrq::new(ShmTable::empty());

/// منح عملية حق الوصول لكائن SHM عند تلقي قدرة `ShmHandle` عبر IPC
pub fn shm_grant_slot(shm_id: usize, slot: usize) {
    if shm_id >= MAX_SHM_OBJECTS {
        return;
    }
    let mut table = SHM_TABLE.lock();
    let obj = &mut table.objects[shm_id];
    if obj.valid {
        let _ = obj.grant_slot(slot);
    }
}

fn resolve_shm_handle(caller_slot: usize, handle: u64) -> Option<(usize, u8, u64)> {
    let from_cspace = crate::sched::with_sched(|st| {
        if handle >= CSPACE_SIZE as u64 {
            return None;
        }
        st.task(caller_slot)
            .and_then(|t| t.caps.get(handle as usize))
            .filter(|c| c.cap_type == CapType::ShmHandle)
            .map(|c| (c.target as usize, c.rights, handle))
    });
    if let Some(v) = from_cspace {
        return Some(v);
    }
    if (handle as usize) < MAX_SHM_OBJECTS {
        Some((handle as usize, CAP_READ | CAP_WRITE, u64::MAX))
    } else {
        None
    }
}

// ── syscall handlers ─────────────────────────────────────────────────

/// `SYS_SHM_CREATE(page_count) → cap_slot | errno`
pub fn sys_shm_create(page_count: u64, owner_slot: usize) -> u64 {
    let n = page_count as usize;
    if n == 0 || n > MAX_SHM_PAGES { return errno::err(errno::EINVAL); }

    let mut frames = Vec::new();
    if frames.try_reserve_exact(n).is_err() {
        return errno::err(errno::ENOMEM);
    }
    for _ in 0..n {
        match alloc_frame() {
            Some(phys) => {
                // SAFETY: `phys` is a freshly allocated exclusive 4KB frame reachable via DPM.
                unsafe { core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(phys), 0, PAGE_SIZE); }
                frames.push(phys);
            }
            None => {
                for &phys in &frames {
                    // SAFETY: Freeing frames allocated solely for failed SHM creation.
                    unsafe { crate::mm::dealloc_frame(phys); }
                }
                return errno::err(errno::ENOMEM);
            }
        }
    }

    let owner_pid = crate::sched::slot_pid(owner_slot);
    let slot = {
        let mut table = SHM_TABLE.lock();
        let Some(s) = table.find_free() else {
            drop(table);
            for &phys in &frames {
                // SAFETY: SHM table full; returning all unreferenced frames to PMM.
                unsafe { crate::mm::dealloc_frame(phys); }
            }
            return errno::err(errno::ENOSPC);
        };
        let obj = &mut table.objects[s];
        obj.frames = frames;
        obj.page_count = n;
        obj.owner_slot = owner_slot;
        obj.owner_pid  = owner_pid;
        obj.ref_count.store(0, Ordering::Relaxed);
        obj.valid      = true;
        s
    };

    let cap = Capability::new(CapType::ShmHandle, slot as u64, CAP_READ | CAP_WRITE | CAP_GRANT);
    let granted = crate::sched::with_sched(|st| {
        st.task_mut(owner_slot)
            .and_then(|t| t.caps.grant(cap).ok())
    });
    match granted {
        Some(cap_idx) => {
            crate::sched::with_sched(|_| {
                cdt_register_root(CapRef { task_slot: owner_slot, cap_slot: cap_idx });
            });
            cap_idx as u64
        }
        None => {
            let cleanup = {
                let mut table = SHM_TABLE.lock();
                if table.objects[slot].valid {
                    Some(table.objects[slot].take_reset())
                } else {
                    None
                }
            };
            if let Some(to_free) = cleanup {
                for phys in to_free {
                    if phys != 0 {
                        // SAFETY: CSpace full on creation; returning unmapped frames to PMM.
                        unsafe { crate::mm::dealloc_frame(phys); }
                    }
                }
            }
            errno::err(errno::ENOSPC)
        }
    }
}

/// `SYS_SHM_MAP(handle, virt_hint, flags, page_offset, map_pages) → virt_addr | errno`
pub fn sys_shm_map(
    handle: u64,
    virt_hint: u64,
    flags: u64,
    page_offset: u64,
    map_pages: u64,
    cr3: u64,
    caller_slot: usize,
) -> u64 {
    let Some((h, cap_rights, cap_key)) = resolve_shm_handle(caller_slot, handle) else {
        return errno::err(errno::EBADF);
    };
    if h >= MAX_SHM_OBJECTS { return errno::err(errno::EBADF); }

    let writable = (flags & SHM_WRITE as u64) != 0;
    if writable && (cap_rights & CAP_WRITE) == 0 {
        return errno::err(errno::EACCES);
    }
    if (cap_rights & CAP_READ) == 0 {
        return errno::err(errno::EACCES);
    }

    let mut table = SHM_TABLE.lock();
    let obj = &mut table.objects[h];
    if !obj.valid { return errno::err(errno::ENOENT); }
    if !obj.is_granted(caller_slot) {
        return errno::err(errno::EACCES);
    }

    let off = page_offset as usize;
    if off >= obj.page_count {
        return errno::err(errno::ERANGE);
    }
    let pages = if map_pages == 0 {
        obj.page_count - off
    } else {
        map_pages as usize
    };
    if pages == 0 || off.checked_add(pages).map_or(true, |end| end > obj.page_count) {
        return errno::err(errno::ERANGE);
    }

    use crate::mm::layout::{USER_CODE_BASE, USER_HEAP_BASE, USER_SPACE_END};
    let tg_idx = crate::sched::slot_tg_idx(caller_slot);
    let virt_base = if virt_hint == 0 {
        match crate::mm::aspace::with_group(tg_idx, |g| {
            find_free_virt_from(&g.vma, USER_HEAP_BASE, pages)
        })
        .flatten()
        {
            Some(v) => v,
            None => return errno::err(errno::ENOMEM),
        }
    } else {
        let vb = virt_hint & !0xFFF;
        let virt_end = vb.saturating_add((pages as u64).saturating_mul(PAGE_SIZE as u64));
        if vb < USER_CODE_BASE || virt_end > USER_SPACE_END {
            return errno::err(errno::EINVAL);
        }
        let vma_free = crate::mm::aspace::with_group(tg_idx, |g| check_hint(&g.vma, vb, pages))
            .unwrap_or(false);
        if !vma_free {
            return errno::err(errno::ENOMEM);
        }
        vb
    };

    let mut pte_flags = PTE_USER | PTE_NO_EXEC | crate::mm::vmm::PTE_SHM;
    if writable { pte_flags |= PTE_WRITABLE; }

    for i in 0..pages {
        let phys = obj.frames[off + i];
        let virt = virt_base + (i * PAGE_SIZE) as u64;
        // SAFETY: `virt` was verified unused in VMA bounds and `phys` belongs to valid `obj.frames` tagged `PTE_SHM`.
        if unsafe { map_page_in(cr3, virt, phys, pte_flags) }.is_err() {
            for j in 0..i {
                let rollback_virt = virt_base + (j * PAGE_SIZE) as u64;
                // SAFETY: Rollback SHM mappings on partial failure.
                unsafe { unmap_page_in(cr3, rollback_virt); }
            }
            return errno::err(errno::ENOMEM);
        }
    }

    obj.ref_count.fetch_add(1, Ordering::AcqRel);
    if !obj.add_mapping(cr3, virt_base, pages, caller_slot, cap_key) {
        obj.ref_count.fetch_sub(1, Ordering::AcqRel);
        for i in 0..pages {
            let virt = virt_base + (i * PAGE_SIZE) as u64;
            // SAFETY: Rollback SHM mappings when mapping array is full.
            unsafe { unmap_page_in(cr3, virt); }
        }
        return errno::err(errno::ENOSPC);
    }

    let prot = PROT_READ | PROT_SHM | if writable { PROT_WRITE } else { 0 };
    let region = VmaRegion { virt_start: virt_base, page_count: pages, prot };
    let vma_ok = crate::mm::aspace::with_group_mut(tg_idx, |g| vma_insert(&mut g.vma, region))
        .unwrap_or(false);
    if !vma_ok {
        obj.ref_count.fetch_sub(1, Ordering::AcqRel);
        obj.remove_mapping_exact(cr3, virt_base);
        for i in 0..pages {
            let virt = virt_base + (i * PAGE_SIZE) as u64;
            // SAFETY: Rollback SHM mappings on VMA table overflow.
            unsafe { unmap_page_in(cr3, virt); }
        }
        return errno::err(errno::ENOSPC);
    }

    virt_base
}

/// `SYS_SHM_GRANT(handle, caller_slot, target_pid) → 0 | u64::MAX`
pub fn sys_shm_grant(handle: u64, caller_slot: usize, target_pid: u64) -> u64 {
    let Some((h, cap_rights, _)) = resolve_shm_handle(caller_slot, handle) else {
        return u64::MAX;
    };
    if h >= MAX_SHM_OBJECTS || (cap_rights & CAP_GRANT) == 0 {
        return u64::MAX;
    }

    let mut table = SHM_TABLE.lock();
    let obj = &mut table.objects[h];
    if !obj.valid { return u64::MAX; }
    if obj.owner_slot != caller_slot { return u64::MAX; }

    let target_slot = match crate::sched::with_sched(|st| {
        st.find_slot(target_pid).filter(|&s| st.is_alive(s))
    }) {
        Some(s) => s,
        None    => return u64::MAX,
    };

    if obj.grant_slot(target_slot) { 0 } else { u64::MAX }
}

/// `SYS_SHM_UNMAP(handle, caller_slot, caller_cr3) → 0 | u64::MAX`
pub fn sys_shm_unmap(handle: u64, caller_slot: usize, caller_cr3: u64) -> u64 {
    let Some((h, _, cap_key)) = resolve_shm_handle(caller_slot, handle) else {
        return u64::MAX;
    };
    if h >= MAX_SHM_OBJECTS { return u64::MAX; }

    let mut freed_frames: Option<Vec<u64>> = None;
    {
        let mut table = SHM_TABLE.lock();
        let obj = &mut table.objects[h];
        if !obj.valid { return u64::MAX; }

        let is_owner  = obj.owner_slot == caller_slot;
        let is_mapper = caller_cr3 != 0
            && obj.mappings.iter().any(|m| {
                m.is_active()
                    && m.cr3 == caller_cr3
                    && (cap_key == u64::MAX || (m.task_slot == caller_slot && m.cap_slot == cap_key))
            });
        if !is_owner && !is_mapper { return u64::MAX; }

        if caller_cr3 != 0 {
            let tg_idx = crate::sched::slot_tg_idx(caller_slot);
            while let Some((cr3, virt_base, pages)) = obj.remove_mapping_for_cap(caller_cr3, caller_slot, cap_key) {
                for i in 0..pages {
                    let virt = virt_base + (i * PAGE_SIZE) as u64;
                    // SAFETY: Unmapping caller's recorded SHM subrange in its address space.
                    unsafe { unmap_page_in(cr3, virt); }
                }
                crate::mm::aspace::with_group_mut(tg_idx, |g| {
                    let _ = vma_remove_shm(&mut g.vma, virt_base, pages);
                });
                if obj.ref_count.load(Ordering::Acquire) > 0 {
                    obj.ref_count.fetch_sub(1, Ordering::AcqRel);
                }
            }
        }

        if obj.ref_count.load(Ordering::Acquire) == 0 {
            freed_frames = Some(obj.take_reset());
        }
    }

    if let Some(frames) = freed_frames {
        for phys in frames {
            if phys != 0 {
                // SAFETY: `ref_count == 0`; zeroing and releasing unmapped SHM frame outside lock.
                unsafe {
                    core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(phys), 0, PAGE_SIZE);
                    crate::mm::dealloc_frame(phys);
                }
            }
        }
    }
    0
}

/// P34+P43-fix + Thread Groups: تنظيف SHM عند خروج خيط أو آخر خيط في مجموعة فضاء العنونة
pub fn reap_aspace_shm(
    slot: usize,
    aspace: u64,
    teardown_cr3: bool,
    sibling_handoff: Option<(usize, u64)>,
) {
    let mut to_free: Vec<Vec<u64>> = Vec::new();

    {
        let mut table = SHM_TABLE.lock();
        for obj in table.objects.iter_mut() {
            if !obj.valid { continue; }

            if !teardown_cr3 {
                if obj.owner_slot == slot {
                    if let Some((new_slot, new_pid)) = sibling_handoff {
                        obj.owner_slot = new_slot;
                        obj.owner_pid  = new_pid;
                        let _ = obj.grant_slot(new_slot);
                    }
                }
                obj.revoke_grant(slot);
                continue;
            }

            obj.revoke_grant(slot);
            if aspace != 0 {
                while let Some((cr3, virt_base, pages)) = obj.remove_mapping(aspace) {
                    for i in 0..pages {
                        let virt = virt_base + (i * PAGE_SIZE) as u64;
                        // SAFETY: Removing SHM mapping from dead group's address space prior to free_user_address_space.
                        unsafe { unmap_page_in(cr3, virt); }
                    }
                    if obj.ref_count.load(Ordering::Acquire) > 0 {
                        obj.ref_count.fetch_sub(1, Ordering::AcqRel);
                    }
                }
            }

            if obj.ref_count.load(Ordering::Acquire) == 0 {
                let owner_dead = obj.owner_slot == slot || !crate::sched::with_task(obj.owner_slot, |t| {
                    t.pid == obj.owner_pid
                        && t.state != crate::sched::task::TaskState::Exited
                        && t.state != crate::sched::task::TaskState::Dead
                }).unwrap_or(false);
                if owner_dead {
                    let _ = to_free.try_reserve(1);
                    to_free.push(obj.take_reset());
                }
            }
        }
    }

    for frames in to_free {
        for phys in frames {
            if phys != 0 {
                // SAFETY: Owner/mappings dead and zero references remain; releasing frame outside lock.
                unsafe {
                    core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(phys), 0, PAGE_SIZE);
                    crate::mm::dealloc_frame(phys);
                }
            }
        }
    }
}

