// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #23: CDT — شجرة الاشتقاق الرباعية الربط للقدرات
///
/// تُضمن إلغاء شلالي حتمي لكافة القدرات المشتقة عند إلغاء الأصل (`O(1)` stack).
/// المرجع: seL4 Capability Derivation Tree (CDT) + seL4_CNode_Revoke.

use core::cell::UnsafeCell;
use crate::cspace::CSPACE_SIZE;

// ── هيكل مرجع القدرة العام (API) ─────────────────────────────────────────────
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CapRef {
    pub task_slot: usize,
    pub cap_slot:  usize,
}

impl CapRef {
    pub const fn null() -> Self { Self { task_slot: usize::MAX, cap_slot: usize::MAX } }
    pub fn is_null(&self) -> bool { self.task_slot == usize::MAX }
}

// ── تمثيل مضغوط داخلياً (4 بايت بدلاً من 16 بايت لتوفير ذاكرة .bss لـ 256 مهمة) ──
#[derive(Clone, Copy, PartialEq, Eq)]
struct PackedRef {
    task: u16,
    cap:  u16,
}

impl PackedRef {
    const fn null() -> Self { Self { task: u16::MAX, cap: u16::MAX } }
    #[inline]
    fn is_null(self) -> bool { self.task == u16::MAX }
    #[inline]
    fn from_ref(r: CapRef) -> Self {
        if r.is_null() {
            Self::null()
        } else {
            Self { task: r.task_slot as u16, cap: r.cap_slot as u16 }
        }
    }
}

// ── عقدة شجرة الاشتقاق ─────────────────────────────────────────────────────
#[derive(Clone, Copy)]
struct CdtNode {
    parent:       PackedRef,
    first_child:  PackedRef,
    next_sibling: PackedRef,
    prev_sibling: PackedRef,
    active:       bool,
}

impl CdtNode {
    const fn empty() -> Self {
        Self {
            parent:       PackedRef::null(),
            first_child:  PackedRef::null(),
            next_sibling: PackedRef::null(),
            prev_sibling: PackedRef::null(),
            active:       false,
        }
    }
}

pub const MAX_CDT_TASKS: usize = 256; // يطابق MAX_TASKS=256
const CDT_SIZE: usize = MAX_CDT_TASKS * CSPACE_SIZE;

struct CdtTableCell(UnsafeCell<[CdtNode; CDT_SIZE]>);
unsafe impl Sync for CdtTableCell {}
impl CdtTableCell {
    const fn new() -> Self { Self(UnsafeCell::new([CdtNode::empty(); CDT_SIZE])) }
    #[inline(always)]
    fn get(&self) -> *mut [CdtNode; CDT_SIZE] { self.0.get() }
}

// Safety: CDT_TABLE محمية بـ SCHED_STATE من core/src/sched
static CDT_TABLE: CdtTableCell = CdtTableCell::new();

#[inline]
fn cdt_idx_packed(r: PackedRef) -> usize {
    (r.task as usize) * CSPACE_SIZE + (r.cap as usize)
}

#[inline]
fn in_bounds_packed(r: PackedRef) -> bool {
    !r.is_null() && (r.task as usize) < MAX_CDT_TASKS && (r.cap as usize) < CSPACE_SIZE
}

// ── API العامة ──────────────────────────────────────────────────────────────

/// يُسجّل علاقة اشتقاق: child مُشتق من parent
pub fn cdt_link_child(parent: CapRef, child: CapRef) {
    let p = PackedRef::from_ref(parent);
    let c = PackedRef::from_ref(child);
    if !in_bounds_packed(p) || !in_bounds_packed(c) {
        return;
    }
    // Safety: تُستدعى تحت SCHED_STATE lock
    let tbl = unsafe { &mut *CDT_TABLE.get() };
    let pi = cdt_idx_packed(p);
    let ci = cdt_idx_packed(c);

    let old_first = tbl[pi].first_child;
    tbl[ci].parent       = p;
    tbl[ci].next_sibling = old_first;
    tbl[ci].prev_sibling = PackedRef::null();
    tbl[ci].first_child  = PackedRef::null();
    tbl[ci].active       = true;

    if in_bounds_packed(old_first) {
        tbl[cdt_idx_packed(old_first)].prev_sibling = c;
    }
    tbl[pi].first_child = c;
    tbl[pi].active = true;
}

/// يُزيل عقدة من الشجرة
fn cdt_unlink(r: PackedRef, tbl: &mut [CdtNode; CDT_SIZE]) {
    let ri = cdt_idx_packed(r);
    let prev = tbl[ri].prev_sibling;
    let next = tbl[ri].next_sibling;
    let parent = tbl[ri].parent;

    if in_bounds_packed(prev) {
        tbl[cdt_idx_packed(prev)].next_sibling = next;
    } else if in_bounds_packed(parent) {
        tbl[cdt_idx_packed(parent)].first_child = next;
    }
    if in_bounds_packed(next) {
        tbl[cdt_idx_packed(next)].prev_sibling = prev;
    }
    tbl[ri] = CdtNode::empty();
}

/// فك ارتباط عقدة واحدة من الشجرة وإلغاء أبنائها (`SYS_CAP_REVOKE`)
pub fn revoke_and_unlink(root: CapRef) {
    revoke_capability_recursive(root);
    let r = PackedRef::from_ref(root);
    if !in_bounds_packed(r) {
        return;
    }
    // Safety: تُستدعى تحت SCHED_STATE lock
    let tbl = unsafe { &mut *CDT_TABLE.get() };
    if tbl[cdt_idx_packed(r)].active {
        cdt_unlink(r, tbl);
    }
}

/// إغلاق مقبض قدرة واحد (`SYS_CAP_CLOSE`) دون إبطال الأبناء المشتقين منه (يصبحون جذوراً مستقلة)
pub fn cdt_close_slot(root: CapRef) {
    let r = PackedRef::from_ref(root);
    if !in_bounds_packed(r) {
        return;
    }
    // Safety: تُستدعى تحت SCHED_STATE lock
    let tbl = unsafe { &mut *CDT_TABLE.get() };
    let ri = cdt_idx_packed(r);
    if !tbl[ri].active {
        return;
    }
    let mut cur = tbl[ri].first_child;
    let mut guard = 0usize;
    while in_bounds_packed(cur) && guard < CDT_SIZE {
        guard += 1;
        let ci = cdt_idx_packed(cur);
        let next = tbl[ci].next_sibling;
        tbl[ci].parent = PackedRef::null();
        tbl[ci].prev_sibling = PackedRef::null();
        tbl[ci].next_sibling = PackedRef::null();
        cur = next;
    }
    tbl[ri].first_child = PackedRef::null();
    cdt_unlink(r, tbl);
}

/// Req #23: إلغاء شلالي حتمي لكافة الأبناء المشتقين من root (`O(1)` stack)
pub fn revoke_capability_recursive(root: CapRef) {
    let rp = PackedRef::from_ref(root);
    if !in_bounds_packed(rp) {
        return;
    }
    // Safety: تُستدعى تحت SCHED_STATE lock
    let tbl = unsafe { &mut *CDT_TABLE.get() };
    let mut cur = tbl[cdt_idx_packed(rp)].first_child;
    let mut guard = 0usize;

    while in_bounds_packed(cur) && guard < CDT_SIZE {
        guard += 1;
        let child = tbl[cdt_idx_packed(cur)].first_child;
        if in_bounds_packed(child) {
            cur = child;
        } else {
            let parent = tbl[cdt_idx_packed(cur)].parent;
            let sibling = tbl[cdt_idx_packed(cur)].next_sibling;
            cdt_unlink(cur, tbl);
            if in_bounds_packed(sibling) {
                cur = sibling;
            } else if in_bounds_packed(parent) && parent != rp {
                cur = parent;
            } else {
                cur = tbl[cdt_idx_packed(rp)].first_child;
            }
        }
    }
}

/// يُنشئ عقدة جذر جديدة في الشجرة (عند منح قدرة أصلية)
pub fn cdt_register_root(r: CapRef) {
    let rp = PackedRef::from_ref(r);
    if !in_bounds_packed(rp) {
        return;
    }
    // Safety: تُستدعى تحت SCHED_STATE lock
    let tbl = unsafe { &mut *CDT_TABLE.get() };
    let ri = cdt_idx_packed(rp);
    tbl[ri] = CdtNode::empty();
    tbl[ri].active = true;
}

/// يُزيل كافة قدرات عملية (عند موتها) من شجرة CDT
pub fn cdt_cleanup_task(task_slot: usize) {
    if task_slot >= MAX_CDT_TASKS {
        return;
    }
    // Safety: تُستدعى تحت SCHED_STATE lock / reap_dead_task
    let tbl = unsafe { &mut *CDT_TABLE.get() };
    for cap_slot in 0..CSPACE_SIZE {
        let r = PackedRef { task: task_slot as u16, cap: cap_slot as u16 };
        let ri = cdt_idx_packed(r);
        if tbl[ri].active {
            let parent = tbl[ri].parent;
            if in_bounds_packed(parent) {
                let prev = tbl[ri].prev_sibling;
                let next = tbl[ri].next_sibling;
                if in_bounds_packed(prev) {
                    tbl[cdt_idx_packed(prev)].next_sibling = next;
                } else {
                    tbl[cdt_idx_packed(parent)].first_child = next;
                }
                if in_bounds_packed(next) {
                    tbl[cdt_idx_packed(next)].prev_sibling = prev;
                }
            }
            let first = tbl[ri].first_child;
            if in_bounds_packed(first) {
                tbl[cdt_idx_packed(first)].parent = PackedRef::null();
            }
            tbl[ri] = CdtNode::empty();
        }
    }
}
