// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! # kernel/cap/mod.rs — Capability System (P10: طبقة توافق → qet4_cap)
//!
//! هذا الملف أصبح طبقة توافق فقط — الكود الحقيقي في qet4_cap (مُثبت بـ Kani).
//! الدوال المساعدة (grant_cap, lookup_cap, ...) تُفوّض لـ qet4_cap::CSpace methods.
//!
//! ## API القديم (محفوظ للتوافق):
//! - `CSpace`         ← الآن qet4_cap::CSpace (struct) بدل type alias
//! - `empty_cspace()` ← يستدعي CSpace::empty()
//! - `grant_cap()`    ← يستدعي cs.grant() → bool
//! - `lookup_cap()`   ← يستدعي cs.lookup() → bool
//! - `lookup_cap_target()` ← يستدعي cs.lookup_target() → bool
//! - `revoke_cap()`   ← يستدعي cs.revoke() → ()

// إعادة تصدير كل أنواع qet4_cap النقية
pub use qet4_cap::{
    CSpace, CSPACE_SIZE,
    Capability, CapType,
    CAP_READ, CAP_WRITE, CAP_GRANT,
};

/// بناء CSpace فارغة — shim للتوافق مع الكود القديم
pub const fn empty_cspace() -> CSpace { CSpace::empty() }

/// منح صلاحية — shim يُفوّض لـ CSpace::grant()
pub fn grant_cap(cspace: &mut CSpace, cap: Capability) -> bool {
    cspace.grant(cap).is_ok()
}

/// البحث عن صلاحية — shim يُفوّض لـ CSpace::lookup()
pub fn lookup_cap(cspace: &CSpace, cap_type: CapType, required_rights: u8) -> bool {
    cspace.lookup(cap_type, required_rights).is_ok()
}

/// البحث مع تطابق target — shim يُفوّض لـ CSpace::lookup_target()
///
/// [NQ5] يجب استدعاؤها دائماً تحت SCHED_LOCK لمنع سباق القراءة/الكتابة على CSpace في SMP.
pub fn lookup_cap_target(
    cspace: &CSpace,
    cap_type: CapType,
    target: u64,
    required_rights: u8,
) -> bool {
    cspace.lookup_target(cap_type, target, required_rights).is_ok()
}

/// حذف صلاحية — shim يُفوّض لـ CSpace::revoke()
pub fn revoke_cap(cspace: &mut CSpace, cap_type: CapType, target: u64) {
    let _ = cspace.revoke(cap_type, target);
}
