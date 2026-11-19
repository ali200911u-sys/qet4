// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// console/src/error.rs
//
// أخطاء حزمة qet4_console

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsoleError {
    /// ترويسة ملف الخط غير صالحة (رقم سحري خاطئ)
    InvalidFontMagic,
    /// الحرف خارج نطاق الخط المضمن
    CharOutOfRange,
    /// إحداثيات البكسل خارج حدود الشاشة
    PixelOutOfBounds,
    /// عرض أو ارتفاع الـ Framebuffer يساوي صفر
    ZeroFramebufferDimension,
}

