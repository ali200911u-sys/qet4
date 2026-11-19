// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// cap/src/cspace.rs
//
// CSpace — جدول قدرات العملية
// ============================
// مصفوفة ثابتة 64 خانة ≈ 640 بايت/عملية — بدون heap، بدون alloc

use crate::error::CapError;
use crate::types::{Capability, CapType};

/// حجم جدول القدرات لكل عملية
pub const CSPACE_SIZE: usize = 64;

/// جدول قدرات عملية واحدة
///
/// `repr(C)` لضمان توافق ABI مع النواة إذا مُرِّر عبر FFI
#[repr(C)]
pub struct CSpace {
    slots: [Option<Capability>; CSPACE_SIZE],
    used:  usize,
}

impl CSpace {
    // ── البناء ────────────────────────────────────────────────────────

    /// جدول فارغ — جميع الخانات None
    pub const fn empty() -> Self {
        const NONE: Option<Capability> = None;
        CSpace {
            slots: [NONE; CSPACE_SIZE],
            used:  0,
        }
    }

    // ── المنح ─────────────────────────────────────────────────────────

    /// منح صلاحية — يضعها في أول خانة شاغرة
    ///
    /// # الأخطاء
    /// - `CSpaceFull` إذا كانت الـ 64 خانة ممتلئة
    pub fn grant(&mut self, cap: Capability) -> Result<usize, CapError> {
        for (i, slot) in self.slots.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(cap);
                self.used += 1;
                return Ok(i);
            }
        }
        Err(CapError::CSpaceFull)
    }

    // ── البحث العام ───────────────────────────────────────────────────

    /// البحث عن صلاحية بالنوع والحقوق — بدون قيد على الهدف
    ///
    /// يُرجع `Ok(&Capability)` إذا وُجدت صلاحية مناسبة
    pub fn lookup(&self, cap_type: CapType, required: u8)
        -> Result<&Capability, CapError>
    {
        for slot in self.slots.iter().flatten() {
            if slot.cap_type == cap_type && slot.has_rights(required) {
                return Ok(slot);
            }
        }
        Err(CapError::NotFound)
    }

    // ── البحث الدقيق بالهدف ───────────────────────────────────────────

    /// البحث عن صلاحية بالنوع + الهدف + الحقوق
    ///
    /// يمنع استخدام مفتاح IRQ 1 للوصول لـ IRQ 12
    pub fn lookup_target(
        &self,
        cap_type: CapType,
        target:   u64,
        required: u8,
    ) -> Result<&Capability, CapError> {
        for slot in self.slots.iter().flatten() {
            if slot.cap_type != cap_type { continue; }
            // P155-fix: دعم Wildcard — cap.target == u64::MAX يطابق أي target مطلوب.
            // يُتيح منح صلاحية DeviceMap لأجهزة عناوينها تُكتشف في وقت التشغيل (مثل PCI BARs).
            // يُستخدم حصراً للصلاحيات الممنوحة من النواة (kernel_grant_cap) لا من المستخدم.
            let target_match = slot.target == u64::MAX || slot.target == target;
            if !target_match {
                // النوع متطابق لكن الهدف لا — تمييز دقيق للخطأ
                continue;
            }
            if !slot.has_rights(required) {
                return Err(CapError::InsufficientRights);
            }
            return Ok(slot);
        }
        Err(CapError::NotFound)
    }

    // ── السحب ─────────────────────────────────────────────────────────

    /// إلغاء صلاحية بالنوع + الهدف وتفريغ خانتها فوراً
    ///
    /// يُرجع `Ok(())` إذا وُجدت وأُزيلت
    pub fn revoke(&mut self, cap_type: CapType, target: u64)
        -> Result<(), CapError>
    {
        for slot in self.slots.iter_mut() {
            if let Some(c) = slot {
                if c.cap_type == cap_type && c.target == target {
                    *slot = None;
                    self.used = self.used.saturating_sub(1);
                    return Ok(());
                }
            }
        }
        Err(CapError::NotFound)
    }

    // ── الاشتقاق (Right Attenuation) ─────────────────────────────────

    /// اشتقاق نسخة مقيّدة من صلاحية موجودة في الجدول
    ///
    /// - `new_rights` يجب أن يكون مجموعة جزئية من حقوق الأصل
    /// - لا يمكن إضافة حقوق غير موجودة في الأصل (No Escalation)
    pub fn derive(
        &self,
        cap_type:   CapType,
        target:     u64,
        new_rights: u8,
    ) -> Result<Capability, CapError> {
        let original = self.lookup_target(cap_type, target, 0)?;
        // تقليص الحقوق — لا توسيع
        original.derive(new_rights)
    }

    // ── إحصاء ─────────────────────────────────────────────────────────

    /// عدد الخانات المستخدمة
    pub fn used_count(&self) -> usize { self.used }

    /// عدد الخانات الشاغرة
    pub fn free_count(&self) -> usize { CSPACE_SIZE - self.used }

    /// هل الجدول فارغ تماماً؟
    pub fn is_empty(&self) -> bool { self.used == 0 }

    /// هل الجدول ممتلئ؟
    pub fn is_full(&self) -> bool { self.used >= CSPACE_SIZE }

    /// الوصول للمصفوفة الخام — للإثباتات والاختبارات
    pub fn slots(&self) -> &[Option<Capability>; CSPACE_SIZE] { &self.slots }
}
