// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// cap/src/lib.rs
//
// qet4_cap — نظام القدرات النقي (seL4-style Capability System)
// =============================================================
// no_std | zero-alloc | مصفوفات ثابتة | قابل للتحقق رياضياً

#![no_std]

pub mod cspace;
pub mod cdt;    // Req #23: CDT Recursive Revocation
pub mod error;
pub mod types;

pub use cspace::{CSpace, CSPACE_SIZE};
pub use error::CapError;
pub use types::{
    Capability, CapType,
    CAP_READ, CAP_WRITE, CAP_GRANT, CAP_RW, CAP_ALL,
};

// ── اختبارات الوحدة (13 اختباراً) ────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    // ─── أدوات مساعدة ───────────────────────────────────────────────

    fn spawn_cap()   -> Capability { Capability::new(CapType::Spawn,     0, CAP_WRITE) }
    fn irq1_cap()    -> Capability { Capability::new(CapType::Irq,       1, CAP_READ)  }
    fn irq12_cap()   -> Capability { Capability::new(CapType::Irq,      12, CAP_READ)  }
    fn endpt_cap(t: u64) -> Capability { Capability::new(CapType::Endpoint, t, CAP_RW) }

    // ─── [1] جدول جديد فارغ تماماً ──────────────────────────────────

    #[test]
    fn test_empty_cspace() {
        let cs = CSpace::empty();
        assert!(cs.is_empty());
        assert_eq!(cs.used_count(), 0);
        assert_eq!(cs.free_count(), CSPACE_SIZE);
        // كل الخانات None
        assert!(cs.slots().iter().all(|s| s.is_none()));
    }

    // ─── [2] منح صلاحية وتخزينها ─────────────────────────────────────

    #[test]
    fn test_grant_stores_in_first_slot() {
        let mut cs = CSpace::empty();
        let idx = cs.grant(spawn_cap()).unwrap();
        assert_eq!(idx, 0, "First grant should use slot 0");
        assert_eq!(cs.used_count(), 1);
        assert_eq!(cs.free_count(), CSPACE_SIZE - 1);
    }

    // ─── [3] رفض المنح عند امتلاء الجدول ────────────────────────────

    #[test]
    fn test_grant_full_rejected() {
        let mut cs = CSpace::empty();
        for i in 0..CSPACE_SIZE {
            let cap = Capability::new(CapType::Irq, i as u64, CAP_READ);
            cs.grant(cap).unwrap();
        }
        assert!(cs.is_full());
        let result = cs.grant(Capability::new(CapType::Spawn, 0, CAP_WRITE));
        assert_eq!(result, Err(CapError::CSpaceFull));
    }

    // ─── [4] نجاح البحث العام بالنوع والحقوق ─────────────────────────

    #[test]
    fn test_lookup_success() {
        let mut cs = CSpace::empty();
        cs.grant(irq1_cap()).unwrap();
        let found = cs.lookup(CapType::Irq, CAP_READ);
        assert!(found.is_ok());
        assert_eq!(found.unwrap().target, 1);
    }

    // ─── [5] فشل البحث عند طلب حقوق أعلى ───────────────────────────

    #[test]
    fn test_lookup_insufficient_rights() {
        let mut cs = CSpace::empty();
        // منح READ فقط
        cs.grant(Capability::new(CapType::Io, 0, CAP_READ)).unwrap();
        // طلب WRITE — يجب أن يفشل
        let result = cs.lookup(CapType::Io, CAP_WRITE);
        assert_eq!(result, Err(CapError::NotFound));
    }

    // ─── [6] نجاح البحث الدقيق بالهدف ───────────────────────────────

    #[test]
    fn test_lookup_target_success() {
        let mut cs = CSpace::empty();
        cs.grant(irq1_cap()).unwrap();
        cs.grant(irq12_cap()).unwrap();
        // البحث عن IRQ 12 تحديداً
        let found = cs.lookup_target(CapType::Irq, 12, CAP_READ);
        assert!(found.is_ok());
        assert_eq!(found.unwrap().target, 12);
    }

    // ─── [7] فشل البحث الدقيق عند اختلاف الهدف ──────────────────────

    #[test]
    fn test_lookup_target_mismatch() {
        let mut cs = CSpace::empty();
        cs.grant(irq1_cap()).unwrap(); // IRQ 1 فقط
        // محاولة الوصول لـ IRQ 12 — مفتاح IRQ 1 لا يصلح!
        let result = cs.lookup_target(CapType::Irq, 12, CAP_READ);
        assert_eq!(result, Err(CapError::NotFound));
    }

    // ─── [8] السحب وتأكيد فراغ الخانة ───────────────────────────────

    #[test]
    fn test_revoke_clears_slot() {
        let mut cs = CSpace::empty();
        cs.grant(endpt_cap(5)).unwrap();
        assert!(cs.lookup(CapType::Endpoint, CAP_READ).is_ok());

        cs.revoke(CapType::Endpoint, 5).unwrap();

        // البحث بعد السحب يجب أن يفشل
        assert_eq!(cs.lookup(CapType::Endpoint, CAP_READ), Err(CapError::NotFound));
        assert_eq!(cs.used_count(), 0);
    }

    // ─── [9] صلاحيات متعددة بنفس النوع وأهداف مختلفة ────────────────

    #[test]
    fn test_multiple_targets_same_type() {
        let mut cs = CSpace::empty();
        cs.grant(irq1_cap()).unwrap();
        cs.grant(irq12_cap()).unwrap();
        // كلاهما موجود ومستقل
        assert!(cs.lookup_target(CapType::Irq, 1,  CAP_READ).is_ok());
        assert!(cs.lookup_target(CapType::Irq, 12, CAP_READ).is_ok());
        // IRQ 99 غير موجود
        assert!(cs.lookup_target(CapType::Irq, 99, CAP_READ).is_err());
    }

    // ─── [10] إعادة استخدام الخانة بعد السحب ────────────────────────

    #[test]
    fn test_slot_reuse_after_revoke() {
        let mut cs = CSpace::empty();
        let idx1 = cs.grant(irq1_cap()).unwrap();
        cs.revoke(CapType::Irq, 1).unwrap();
        // المنح مجدداً — يجب أن يستعيد نفس الخانة
        let idx2 = cs.grant(irq12_cap()).unwrap();
        assert_eq!(idx1, idx2, "Revoked slot must be reused");
        assert_eq!(cs.used_count(), 1);
    }

    // ─── [11] تقليص الحقوق (Right Attenuation) ───────────────────────

    #[test]
    fn test_right_attenuation() {
        let mut cs = CSpace::empty();
        // منح RW (READ | WRITE)
        cs.grant(Capability::new(CapType::ShmHandle, 42, CAP_RW)).unwrap();

        // اشتقاق READ فقط — يجب أن ينجح
        let derived = cs.derive(CapType::ShmHandle, 42, CAP_READ).unwrap();
        assert_eq!(derived.rights, CAP_READ);

        // اشتقاق مع إضافة GRANT — يجب أن يُرفض
        let escalation = cs.derive(CapType::ShmHandle, 42, CAP_RW | CAP_GRANT);
        assert_eq!(escalation, Err(CapError::EscalationAttempt));

        // اشتقاق مع وسم (derive_mint): لا يمكن تجاوز وسم مضبوط مسبقاً
        let master = Capability::new(CapType::EndpointObj, 7, CAP_ALL);
        let badged = master.derive_mint(CAP_WRITE, 42).unwrap();
        assert_eq!(badged.badge, 42);
        let re_badged = badged.derive_mint(CAP_WRITE, 99).unwrap();
        assert_eq!(re_badged.badge, 42);
    }

    // ─── [12] عدّ الخانات المستخدمة والشاغرة ────────────────────────

    #[test]
    fn test_slot_counting() {
        let mut cs = CSpace::empty();
        assert_eq!(cs.used_count(), 0);
        assert_eq!(cs.free_count(), CSPACE_SIZE);

        let idx0 = cs.grant(spawn_cap()).unwrap();
        assert_eq!(cs.get(idx0).unwrap().cap_type, CapType::Spawn);
        cs.grant(irq1_cap()).unwrap();
        assert_eq!(cs.used_count(), 2);
        assert_eq!(cs.free_count(), CSPACE_SIZE - 2);

        cs.revoke(CapType::Spawn, 0).unwrap();
        assert_eq!(cs.used_count(), 1);
        assert_eq!(cs.free_count(), CSPACE_SIZE - 1);
    }

    // ─── [13] استقلالية جدولين مختلفين ──────────────────────────────

    #[test]
    fn test_cspace_isolation() {
        let mut cs1 = CSpace::empty();
        let cs2 = CSpace::empty();

        // منح في cs1 فقط
        cs1.grant(spawn_cap()).unwrap();

        // cs2 يجب أن يبقى فارغاً ولا يرى صلاحيات cs1
        assert!(cs2.lookup(CapType::Spawn, CAP_WRITE).is_err());
        assert_eq!(cs2.used_count(), 0);
        assert_eq!(cs1.used_count(), 1);
    }
}

// ── إثباتات Kani الرياضية (5 إثباتات) ────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;

    /// [1] حتمية السحب:
    /// بعد revoke — يستحيل أن ينجح lookup_target للصلاحية المسحوبة
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_revocation_determinism() {
        let mut cs = CSpace::empty();
        let cap_type = CapType::Irq;
        let target: u64 = kani::any();
        kani::assume(target < 256);

        let cap = Capability::new(cap_type, target, CAP_READ);
        if cs.grant(cap).is_ok() {
            // تأكيد الوجود
            assert!(cs.lookup_target(cap_type, target, CAP_READ).is_ok());
            // سحب
            let _ = cs.revoke(cap_type, target);
            // بعد السحب — يستحيل الوجود
            assert!(
                cs.lookup_target(cap_type, target, CAP_READ).is_err(),
                "After revoke: lookup_target must always fail"
            );
        }
    }

    /// [2] صيانة الحقوق (Rights Containment):
    /// lookup لا يُرجع Ok إلا إذا كانت الحقوق المطلوبة ⊆ الممنوحة
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_rights_containment() {
        let mut cs = CSpace::empty();
        let granted: u8 = kani::any();
        let required: u8 = kani::any();
        kani::assume(granted <= CAP_ALL);
        kani::assume(required <= CAP_ALL);

        let cap = Capability::new(CapType::Io, 0, granted);
        if cs.grant(cap).is_ok() {
            if let Ok(found) = cs.lookup(CapType::Io, required) {
                // إذا نجح البحث → الحقوق المطلوبة مجموعة جزئية من الممنوحة
                assert_eq!(
                    found.rights & required, required,
                    "Lookup success implies rights containment"
                );
            }
        }
    }

    /// [3] استحالة تصعيد الصلاحيات (No Privilege Escalation):
    /// derive لا يمكن أن يُعطي حقوقاً غير موجودة في الأصل
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_no_privilege_escalation() {
        let original_rights: u8 = kani::any();
        let new_rights: u8 = kani::any();
        kani::assume(original_rights <= CAP_ALL);
        kani::assume(new_rights <= CAP_ALL);

        let cap = Capability::new(CapType::ShmHandle, 1, original_rights);
        match cap.derive(new_rights) {
            Ok(derived) => {
                // كل بت في الناتج يجب أن يكون موجوداً في الأصل
                assert_eq!(
                    derived.rights & !original_rights, 0,
                    "Derived rights must not exceed original rights"
                );
            }
            Err(CapError::EscalationAttempt) => {
                // الرفض يعني new_rights يحتوي بتاً غير موجود في original
                assert_ne!(new_rights & !original_rights, 0);
            }
            Err(_) => {}
        }
    }

    /// [4] عزل الأهداف (Target Isolation):
    /// صلاحية ممنوحة لهدف A لا تمنح وصولاً لهدف B
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_target_isolation() {
        let mut cs = CSpace::empty();
        let target_a: u64 = kani::any();
        let target_b: u64 = kani::any();
        kani::assume(target_a != target_b);
        kani::assume(target_a < 256 && target_b < 256);

        let cap_a = Capability::new(CapType::Irq, target_a, CAP_READ);
        if cs.grant(cap_a).is_ok() {
            // البحث عن B يجب أن يفشل
            let result_b = cs.lookup_target(CapType::Irq, target_b, CAP_READ);
            assert!(
                result_b.is_err(),
                "Capability for target A must not grant access to target B"
            );
        }
    }

    /// [5] أمان سعة الجدول (CSpace Capacity Safety):
    /// المؤشرات لا تتجاوز CSPACE_SIZE مهما كان العدد المُضاف
    #[kani::proof]
    #[kani::unwind(4)]
    pub fn proof_cspace_capacity_safety() {
        let mut cs = CSpace::empty();
        let count: usize = kani::any();
        kani::assume(count <= 6); // حد Kani المعقول

        let mut added = 0usize;
        for i in 0..count {
            let cap = Capability::new(CapType::Irq, i as u64, CAP_READ);
            if cs.grant(cap).is_ok() { added += 1; }
        }

        // عدد الخانات المستخدمة ≤ CSPACE_SIZE دائماً
        assert!(
            cs.used_count() <= CSPACE_SIZE,
            "CSpace used count must never exceed CSPACE_SIZE"
        );
        // عدد الإضافات ≤ CSPACE_SIZE
        assert!(added <= CSPACE_SIZE);
        // الخانات الشاغرة = الكلي - المستخدمة
        assert_eq!(cs.free_count(), CSPACE_SIZE - cs.used_count());
    }
}
