// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// cap/src/types.rs
//
// CapType / Rights / Capability — أنواع وحقوق القدرات
// =====================================================
// seL4-style Capability System: كل صلاحية = (النوع + الهدف + الحقوق)

// ── أقنعة الحقوق (8-bit bitmask) ────────────────────────────────────

/// حق القراءة / الاستماع للمقاطعات
pub const CAP_READ:  u8 = 1 << 0;
/// حق الكتابة / الإرسال / الإطلاق
pub const CAP_WRITE: u8 = 1 << 1;
/// حق تفويض نسخة من الصلاحية لعملية أخرى
pub const CAP_GRANT: u8 = 1 << 2;

/// القراءة + الكتابة معاً (اختصار للاستخدام الشائع)
pub const CAP_RW:    u8 = CAP_READ | CAP_WRITE;
/// جميع الحقوق
pub const CAP_ALL:   u8 = CAP_READ | CAP_WRITE | CAP_GRANT;

// ── أنواع القدرات الست ───────────────────────────────────────────────

/// نوع الصلاحية — يحدد ما تمنحه لحاملها
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapType {
    /// إطلاق عمليات جديدة (تُعطى لـ init فقط في البداية)
    Spawn,
    /// الاستماع لمقاطعة عتادية محددة (لوحة مفاتيح / قرص)
    Irq,
    /// الوصول لمنافذ I/O أو مخازن الرسوميات (Display / Serial)
    Io,
    /// ملكية أو وصول لمنطقة ذاكرة مشتركة (Zero-Copy IPC)
    ShmHandle,
    /// إرسال رسائل IPC لخدمة محددة (صمام CVE-N5)
    Endpoint,
    /// حجز طوابير DMA وتعيين صفحات MMIO للعتاد (NVMe / GPU)
    DeviceMap,
}

// ── بنية القدرة الفردية ──────────────────────────────────────────────

/// صلاحية فردية = (نوع + هدف + حقوق)
///
/// الهدف يعتمد على النوع:
/// - `Irq`       → رقم المقاطعة (0-255)
/// - `Endpoint`  → PID / slot العملية الهدف
/// - `ShmHandle` → معرف منطقة الذاكرة المشتركة
/// - `DeviceMap` → عنوان MMIO الفيزيائي
/// - `Spawn`/`Io`→ غير مستخدم (يمكن تعيينه 0)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capability {
    pub cap_type: CapType,
    pub target:   u64,
    pub rights:   u8,
}

impl Capability {
    pub const fn new(cap_type: CapType, target: u64, rights: u8) -> Self {
        Capability { cap_type, target, rights }
    }

    /// هل تحتوي الصلاحية على الحقوق المطلوبة؟
    #[inline]
    pub fn has_rights(self, required: u8) -> bool {
        (self.rights & required) == required
    }

    /// اشتقاق صلاحية بحقوق جزئية (Right Attenuation)
    ///
    /// يُرجع نسخة مقيّدة — **لا يمكن إضافة حقوق غير موجودة أصلاً**
    pub fn derive(self, new_rights: u8) -> Result<Capability, crate::error::CapError> {
        // الاشتقاق لا يمكن أن يُعطي حقوقاً أعلى من الأصل
        if new_rights & !self.rights != 0 {
            return Err(crate::error::CapError::EscalationAttempt);
        }
        Ok(Capability {
            cap_type: self.cap_type,
            target:   self.target,
            rights:   new_rights,
        })
    }

    /// P173-fix: اشتقاق بـ Right Attenuation + Target Attenuation
    ///
    /// إذا كان المانح يملك Wildcard (target=u64::MAX)، تُقيَّد الصلاحية المشتقة
    /// بالهدف المحدد صراحةً (explicit_target) لمنع تسريب Wildcard للعملية المستلمة.
    /// إذا كان المانح لا يملك Wildcard، تبقى القيمة كما هي (target غير قابل للتوسعة).
    pub fn derive_with_target(self, new_rights: u8, explicit_target: u64) -> Result<Capability, crate::error::CapError> {
        // Right Attenuation: لا تصعيد في الحقوق
        if new_rights & !self.rights != 0 {
            return Err(crate::error::CapError::EscalationAttempt);
        }
        // Target Attenuation: إذا كان المانح Wildcard، قيّد الهدف صراحةً
        // لا يجوز تمرير u64::MAX للعملية المستلمة عبر التفويض
        let derived_target = if self.target == u64::MAX {
            // Wildcard → قيّد بالهدف المطلوب صراحةً
            explicit_target
        } else {
            // غير Wildcard → استخدم نفس الهدف الأصلي (لا توسعة)
            self.target
        };
        Ok(Capability {
            cap_type: self.cap_type,
            target:   derived_target,
            rights:   new_rights,
        })
    }
}
