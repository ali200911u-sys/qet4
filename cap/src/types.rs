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
    /// [5] ملكية نطاق ذاكرة فيزيائي غير مصنف (Untyped Memory Region)
    /// تُمنح فقط لعمليات ذات صلاحية إعادة تصنيف الذاكرة (Root Server / Init)
    Untyped,
    /// نقطة نهاية IPC كائنية مستقلة قابلة لتمرير القدرات والوسم المشتق (`SYS_EP_CREATE`/`SYS_IPC_OP`)
    EndpointObj,
}

// ── بنية القدرة الفردية ──────────────────────────────────────────────

/// صلاحية فردية = (نوع + هدف + حقوق)
///
/// الهدف يعتمد على النوع:
/// - `Irq`         → رقم المقاطعة (0-255)
/// - `Endpoint`    → PID / slot العملية الهدف
/// - `EndpointObj` → معرف نقطة نهاية IPC المستقلة
/// - `ShmHandle`   → معرف منطقة الذاكرة المشتركة
/// - `DeviceMap`   → عنوان MMIO الفيزيائي
/// - `Spawn`/`Io`  → غير مستخدم (يمكن تعيينه 0)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capability {
    pub cap_type:    CapType,
    pub target:      u64,
    pub rights:      u8,
    /// Req #4: وسم ثابت يُضبط عند المنح أو الاشتقاق — kernel-only write
    pub badge:       u64,
    /// Req #4: فهرس الصلاحية الأصل في CSpace المانح (CDT)
    pub parent_node: Option<u16>,
}

impl Capability {
    pub const fn new(cap_type: CapType, target: u64, rights: u8) -> Self {
        Capability { cap_type, target, rights, badge: 0, parent_node: None }
    }

    /// Req #4: إنشاء صلاحية بـ badge محدد (kernel-only)
    pub const fn new_badged(cap_type: CapType, target: u64, rights: u8, badge: u64) -> Self {
        Capability { cap_type, target, rights, badge, parent_node: None }
    }

    /// هل تحتوي الصلاحية على الحقوق المطلوبة؟
    #[inline]
    pub fn has_rights(self, required: u8) -> bool {
        (self.rights & required) == required
    }

    /// اشتقاق صلاحية بحقوق جزئية (Right Attenuation)
    pub fn derive(self, new_rights: u8) -> Result<Capability, crate::error::CapError> {
        if new_rights & !self.rights != 0 {
            return Err(crate::error::CapError::EscalationAttempt);
        }
        Ok(Capability {
            cap_type:    self.cap_type,
            target:      self.target,
            rights:      new_rights,
            badge:       self.badge,
            parent_node: None,
        })
    }

    /// اشتقاق صلاحية بحقوق جزئية مع تعيين وسم ثابت (`badge`) إذا كان الأصل بلا وسم (`0`)
    pub fn derive_mint(self, new_rights: u8, new_badge: u64) -> Result<Capability, crate::error::CapError> {
        if new_rights & !self.rights != 0 {
            return Err(crate::error::CapError::EscalationAttempt);
        }
        let badge = if self.badge != 0 { self.badge } else { new_badge };
        Ok(Capability {
            cap_type:    self.cap_type,
            target:      self.target,
            rights:      new_rights,
            badge,
            parent_node: None,
        })
    }

    /// P173-fix: اشتقاق بـ Right Attenuation + Target Attenuation
    pub fn derive_with_target(self, new_rights: u8, explicit_target: u64) -> Result<Capability, crate::error::CapError> {
        if new_rights & !self.rights != 0 {
            return Err(crate::error::CapError::EscalationAttempt);
        }
        let derived_target = if self.target == u64::MAX {
            explicit_target
        } else {
            self.target
        };
        Ok(Capability {
            cap_type:    self.cap_type,
            target:      derived_target,
            rights:      new_rights,
            badge:       self.badge,
            parent_node: None,
        })
    }
}
