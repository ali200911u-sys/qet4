// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// console/src/font.rs
//
// محلل الخط النقطي PSF1 — 8×16 (Terminus Font by Dimitar Zhekov — SIL OFL 1.1)
// ============================================
// الخط مضمّن في الحزمة مباشرة عبر include_bytes!
// لا heap، لا allocations — كل شيء ثابت في وقت التحويل

use crate::error::ConsoleError;

// ── ثوابت PSF1 ───────────────────────────────────────────────────────
pub const CHAR_W:       usize = 8;   // عرض الحرف بالبكسل (ثابت في PSF1)
pub const CHAR_H:       usize = 16;  // ارتفاع الحرف بالبكسل (bytes per glyph)
const PSF1_MAGIC0:      u8    = 0x36;
const PSF1_MAGIC1:      u8    = 0x04;
const PSF1_HEADER_SIZE: usize = 4;   // [magic0, magic1, mode, char_size]
#[allow(dead_code)]
const FONT_GLYPHS:      usize = 256; // PSF1 يدعم 256 حرف

/// بيانات ملف الخط النقطي مضمّنة مباشرة
static FONT_DATA: &[u8] = include_bytes!("font_data.psf");

// صمام الأمان الثابت في وقت التحويل
const _FONT_MIN_SIZE_CHECK: () = {
    let expected = PSF1_HEADER_SIZE + FONT_GLYPHS * CHAR_H;
    if FONT_DATA.len() < expected {
        panic!("font_data.psf is too small for a valid PSF1 font");
    }
};

/// التحقق من صحة ترويسة الخط
///
/// # Errors
/// يُعيد `ConsoleError::InvalidFontMagic` إذا كان الرقم السحري خاطئاً
pub fn validate_header() -> Result<(), ConsoleError> {
    if FONT_DATA.len() < PSF1_HEADER_SIZE {
        return Err(ConsoleError::InvalidFontMagic);
    }
    if FONT_DATA[0] != PSF1_MAGIC0 || FONT_DATA[1] != PSF1_MAGIC1 {
        return Err(ConsoleError::InvalidFontMagic);
    }
    Ok(())
}

/// استخراج بايتات رسم الحرف (8 بتات × 16 صف)
///
/// كل بايت يُمثّل صفاً أفقياً — البت الأعلى (bit7) هو العمود الأيسر.
///
/// # Errors
/// يُعيد `ConsoleError::CharOutOfRange` إذا كان `c >= 256`
pub fn glyph(c: u8) -> Result<&'static [u8], ConsoleError> {
    let offset = PSF1_HEADER_SIZE + (c as usize) * CHAR_H;
    if offset + CHAR_H > FONT_DATA.len() {
        return Err(ConsoleError::CharOutOfRange);
    }
    Ok(&FONT_DATA[offset..offset + CHAR_H])
}

/// هل البت المقابل للعمود `col` في الصف `row` مضاء؟
///
/// `col` في نطاق `[0, CHAR_W)` — col=0 هو البت الأعلى (bit7)
#[inline]
pub fn is_pixel_set(glyph_row: u8, col: usize) -> bool {
    col < CHAR_W && (glyph_row >> (7 - col)) & 1 != 0
}

// ── إثباتات Kani ─────────────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;

    /// إثبات 1: صحة الرقم السحري — يرفض الخط التالف بدون هلع
    #[kani::proof]
    fn proof_font_magic_validation() {
        // الخط المضمّن يجب أن يجتاز الفحص دائماً
        let result = validate_header();
        assert!(result.is_ok(), "الخط المضمّن يجب أن يحتوي على رقم سحري صحيح");
    }

    /// إثبات 2: سلامة حدود استخراج الحروف
    /// لأي حرف c في [0,255] إزاحة bيتاته دائماً داخل مصفوفة الخط
    #[kani::proof]
    fn proof_glyph_bounds_safety() {
        let c: u8 = kani::any();
        let result = glyph(c);
        // يجب دائماً أن ينجح (c دائماً في [0,255] و FONT_GLYPHS=256)
        assert!(result.is_ok(),
            "كل قيم u8 [0..255] يجب أن تُعيد glyph صالح");
        let g = result.unwrap();
        assert_eq!(g.len(), CHAR_H,
            "glyph يجب أن يكون بطول CHAR_H بالضبط");
    }
}

