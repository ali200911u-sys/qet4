// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// console/src/draw.rs
//
// محرك رسم البكسلات في ذاكرة الإطار الرسومي
// ============================================
// صفر تخصيص ديناميكي | صمام أمان حتمي لمنع الكتابة خارج الحدود

use crate::framebuffer::FbInfo;
use crate::error::ConsoleError;

/// لون RGB (أحمر، أخضر، أزرق)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Color {
    pub const BLACK:   Color = Color { r: 0,    g: 0,    b: 0    };
    pub const WHITE:   Color = Color { r: 0xFF, g: 0xFF, b: 0xFF };
    pub const RED:     Color = Color { r: 0xFF, g: 0,    b: 0    };
    pub const GREEN:   Color = Color { r: 0,    g: 0xFF, b: 0    };
    pub const BLUE:    Color = Color { r: 0,    g: 0,    b: 0xFF };
    pub const CYAN:    Color = Color { r: 0,    g: 0xFF, b: 0xFF };
    pub const YELLOW:  Color = Color { r: 0xFF, g: 0xFF, b: 0    };

    pub const fn new(r: u8, g: u8, b: u8) -> Self { Color { r, g, b } }
}

/// رسم بكسل واحد عند إحداثيات (x, y)
///
/// # Safety
/// المستدعي يضمن أن `fb.base` يُشير لذاكرة قابلة للكتابة بحجم كافٍ.
///
/// # Errors
/// يُعيد `ConsoleError::PixelOutOfBounds` إذا كانت الإحداثيات خارج الشاشة.
#[inline]
pub unsafe fn draw_pixel(
    fb:    &FbInfo,
    x:     usize,
    y:     usize,
    color: Color,
) -> Result<(), ConsoleError> {
    // صمام الأمان الحتمي — يُمنع رياضياً أي كتابة خارج الحدود
    if x >= fb.width as usize || y >= fb.height as usize {
        return Err(ConsoleError::PixelOutOfBounds);
    }

    let bpp    = fb.bytes_pp();
    let pitch  = fb.pitch as usize;
    let base   = fb.base as *mut u8;
    let offset = y * pitch + x * bpp;

    let ptr = base.add(offset);

    // صفّر كلمة البكسل أولاً
    for i in 0..bpp {
        ptr.add(i).write_volatile(0);
    }

    // اكتب قيم القنوات
    let r_byte = fb.r_byte();
    let g_byte = fb.g_byte();
    let b_byte = fb.b_byte();

    if r_byte < bpp { ptr.add(r_byte).write_volatile(color.r); }
    if g_byte < bpp { ptr.add(g_byte).write_volatile(color.g); }
    if b_byte < bpp { ptr.add(b_byte).write_volatile(color.b); }

    Ok(())
}

/// مسح الشاشة بالكامل بلون محدد
///
/// # Safety
/// نفس اشتراطات `draw_pixel`.
pub unsafe fn clear_screen(fb: &FbInfo, color: Color) {
    let bpp    = fb.bytes_pp();
    let pitch  = fb.pitch as usize;
    let base   = fb.base as *mut u8;
    let r_byte = fb.r_byte();
    let g_byte = fb.g_byte();
    let b_byte = fb.b_byte();

    for y in 0..fb.height as usize {
        for x in 0..fb.width as usize {
            let ptr = base.add(y * pitch + x * bpp);
            for i in 0..bpp { ptr.add(i).write_volatile(0); }
            if r_byte < bpp { ptr.add(r_byte).write_volatile(color.r); }
            if g_byte < bpp { ptr.add(g_byte).write_volatile(color.g); }
            if b_byte < bpp { ptr.add(b_byte).write_volatile(color.b); }
        }
    }
}

/// رسم مستطيل ممتلئ
///
/// # Safety
/// نفس اشتراطات `draw_pixel`. يتجاهل البكسلات خارج الحدود بصمت.
pub unsafe fn fill_rect(
    fb:    &FbInfo,
    x:     usize,
    y:     usize,
    w:     usize,
    h:     usize,
    color: Color,
) {
    for row in y..(y + h) {
        for col in x..(x + w) {
            let _ = draw_pixel(fb, col, row, color);
        }
    }
}

// ── إثباتات Kani ─────────────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;
    use crate::framebuffer::FbInfo;

    fn make_test_fb(buf: &mut [u8], w: u32, h: u32) -> FbInfo {
        FbInfo {
            base:   buf.as_mut_ptr() as u64,
            pitch:  w * 4,
            width:  w,
            height: h,
            bpp:    32,
            r_pos:  16,
            g_pos:  8,
            b_pos:  0,
        }
    }

    /// إثبات 3: أمان بكسلات الشاشة
    /// أي إحداثيات (x,y) خارج حدود الشاشة تُعيد PixelOutOfBounds
    #[kani::proof]
    fn proof_pixel_bounds_safety() {
        let x: usize = kani::any();
        let y: usize = kani::any();
        const W: u32 = 4;
        const H: u32 = 4;
        let mut buf = [0u8; (W * H * 4) as usize];
        let fb = make_test_fb(&mut buf, W, H);

        let result = unsafe { draw_pixel(&fb, x, y, Color::WHITE) };

        if x >= W as usize || y >= H as usize {
            assert!(matches!(result, Err(ConsoleError::PixelOutOfBounds)),
                "الإحداثيات الخارجة يجب أن تُعيد PixelOutOfBounds");
        } else {
            assert!(result.is_ok(),
                "الإحداثيات الداخلة يجب أن تنجح");
        }
    }
}

