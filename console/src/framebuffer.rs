// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// console/src/framebuffer.rs
//
// معلومات ذاكرة الإطار الرسومي — بنية مستقلة عن qet4_abi
// تُملأ من BootInfo عند التهيئة في النواة

/// معلومات الـ Framebuffer الممررة من البوتلودر
///
/// مثيلة مستقلة (لا تعتمد على qet4_abi) لتبقى الحزمة
/// خالية من التبعيات الخارجية ويمكن اختبارها على المضيف.
#[derive(Debug, Clone, Copy)]
pub struct FbInfo {
    /// عنوان الـ Framebuffer في الذاكرة (virtual أو physical حسب السياق)
    pub base:   u64,
    /// عدد البايتات لكل صف (stride)
    pub pitch:  u32,
    /// عرض الشاشة بالبكسل
    pub width:  u32,
    /// ارتفاع الشاشة بالبكسل
    pub height: u32,
    /// عدد البتات لكل بكسل (32 مع UEFI GOP)
    pub bpp:    u8,
    /// موضع قناة Red بالبتات (0, 8, 16, 24)
    pub r_pos:  u8,
    /// موضع قناة Green بالبتات
    pub g_pos:  u8,
    /// موضع قناة Blue بالبتات
    pub b_pos:  u8,
}

impl FbInfo {
    /// عدد البايتات لكل بكسل
    #[inline]
    pub fn bytes_pp(&self) -> usize {
        (self.bpp as usize).div_ceil(8)
    }

    /// إزاحة بايت قناة Red داخل كلمة البكسل
    #[inline]
    pub fn r_byte(&self) -> usize { (self.r_pos / 8) as usize }

    /// إزاحة بايت قناة Green
    #[inline]
    pub fn g_byte(&self) -> usize { (self.g_pos / 8) as usize }

    /// إزاحة بايت قناة Blue
    #[inline]
    pub fn b_byte(&self) -> usize { (self.b_pos / 8) as usize }

    /// صمام الأمان: هل الأبعاد صالحة؟
    #[inline]
    pub fn is_valid(&self) -> bool {
        self.width > 0 && self.height > 0 && self.bpp >= 24 && self.pitch >= self.width * (self.bytes_pp() as u32)
    }
}

