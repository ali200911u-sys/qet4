// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// console/src/terminal.rs
//
// الطرفية النصية فوق ذاكرة الإطار الرسومي
// ==========================================
// تتبع المؤشر + التفاف السطور + التمرير التلقائي + رسم الحروف

use crate::draw::{Color, draw_pixel, fill_rect};
use crate::font::{glyph, is_pixel_set, CHAR_W, CHAR_H};
use crate::framebuffer::FbInfo;
use crate::error::ConsoleError;

/// حالة الطرفية النصية
///
/// ## الضمانات:
/// - `col < cols` دائماً
/// - `row < rows` دائماً
/// - التمرير يحدث تلقائياً عند امتلاء الشاشة
pub struct Terminal {
    pub fb:   FbInfo,
    /// العمود الحالي (بالحروف)
    pub col:  usize,
    /// الصف الحالي (بالحروف)
    pub row:  usize,
    /// عدد الأعمدة الكلي
    pub cols: usize,
    /// عدد الصفوف الكلي
    pub rows: usize,
    /// لون المقدمة (النص)
    pub fg:   Color,
    /// لون الخلفية
    pub bg:   Color,
}

impl Terminal {
    /// إنشاء طرفية جديدة
    ///
    /// # Errors
    /// يُعيد `ConsoleError::ZeroFramebufferDimension` إذا كان الـ FB غير صالح
    pub fn new(fb: FbInfo, fg: Color, bg: Color) -> Result<Self, ConsoleError> {
        if fb.width == 0 || fb.height == 0 {
            return Err(ConsoleError::ZeroFramebufferDimension);
        }
        let cols = fb.width  as usize / CHAR_W;
        let rows = fb.height as usize / CHAR_H;
        if cols == 0 || rows == 0 {
            return Err(ConsoleError::ZeroFramebufferDimension);
        }
        Ok(Terminal { fb, col: 0, row: 0, cols, rows, fg, bg })
    }

    /// مسح الشاشة وإعادة المؤشر للبداية
    ///
    /// # Safety
    /// `fb.base` يجب أن يُشير لذاكرة قابلة للكتابة.
    pub unsafe fn clear(&mut self) {
        crate::draw::clear_screen(&self.fb, self.bg);
        self.col = 0;
        self.row = 0;
    }

    /// طباعة بايت واحد مع معالجة الرموز الخاصة
    ///
    /// # Safety
    /// نفس اشتراطات `clear`.
    pub unsafe fn put_byte(&mut self, b: u8) {
        match b {
            b'\n' => {
                self.col = 0;
                self.advance_row();
            }
            b'\r' => {
                self.col = 0;
            }
            _ => {
                self.draw_char_at(b, self.col, self.row);
                self.col += 1;
                if self.col >= self.cols {
                    self.col = 0;
                    self.advance_row();
                }
            }
        }
    }

    /// طباعة سلسلة نصية
    ///
    /// # Safety
    /// نفس اشتراطات `clear`.
    pub unsafe fn print(&mut self, s: &str) {
        for b in s.bytes() {
            self.put_byte(b);
        }
    }

    /// إحداثيات البكسل للحرف في موضع (col, row)
    #[inline]
    pub fn char_pixel_pos(&self, col: usize, row: usize) -> (usize, usize) {
        (col * CHAR_W, row * CHAR_H)
    }

    // ── خاص ──────────────────────────────────────────────────────────

    /// رسم حرف عند موضع بالحروف (col_ch, row_ch)
    unsafe fn draw_char_at(&mut self, c: u8, col_ch: usize, row_ch: usize) {
        let (px, py) = self.char_pixel_pos(col_ch, row_ch);

        // إذا كان الحرف خارج الخط، ارسم مستطيل خلفية
        let Ok(glyph_data) = glyph(c) else {
            let _ = fill_rect(&self.fb, px, py, CHAR_W, CHAR_H, self.bg);
            return;
        };

        for row in 0..CHAR_H {
            let bits = glyph_data[row];
            for col in 0..CHAR_W {
                let color = if is_pixel_set(bits, col) { self.fg } else { self.bg };
                let _ = draw_pixel(&self.fb, px + col, py + row, color);
            }
        }
    }

    /// الانتقال للصف التالي مع التمرير إذا لزم
    unsafe fn advance_row(&mut self) {
        if self.row + 1 < self.rows {
            self.row += 1;
        } else {
            self.scroll_up();
            // row يظل في آخر صف
        }
    }

    /// تمرير الشاشة للأعلى بمقدار سطر واحد
    ///
    /// ## الضمان الرياضي:
    /// نسخ بايتات من نطاق [src_start, src_end) إلى [dst_start, dst_end)
    /// كلاهما داخل الذاكرة المخصصة للـ Framebuffer تماماً.
    unsafe fn scroll_up(&mut self) {
        let pitch     = self.fb.pitch as usize;
        let row_bytes = CHAR_H * pitch;
        let base      = self.fb.base as *mut u8;
        let total_fb_bytes = self.fb.height as usize * pitch;

        // انسخ الصفوف من [1..rows) إلى [0..rows-1)
        for r in 0..(self.rows - 1) {
            let src_offset = (r + 1) * row_bytes;
            let dst_offset = r * row_bytes;

            // صمام الأمان: تحقق من الحدود قبل النسخ
            if src_offset + row_bytes > total_fb_bytes { break; }
            if dst_offset + row_bytes > total_fb_bytes { break; }

            let src = base.add(src_offset);
            let dst = base.add(dst_offset);
            core::ptr::copy(src, dst, row_bytes);
        }

        // امسح آخر صف بلون الخلفية
        let last_row_offset = (self.rows - 1) * row_bytes;
        if last_row_offset + row_bytes <= total_fb_bytes {
            let last = base.add(last_row_offset);
            let bpp    = self.fb.bytes_pp();
            let r_byte = self.fb.r_byte();
            let g_byte = self.fb.g_byte();
            let b_byte = self.fb.b_byte();
            let Color { r, g, b } = self.bg;

            for pixel_row in 0..CHAR_H {
                for col in 0..self.fb.width as usize {
                    let ptr = last.add(pixel_row * pitch + col * bpp);
                    for i in 0..bpp { ptr.add(i).write_volatile(0); }
                    if r_byte < bpp { ptr.add(r_byte).write_volatile(r); }
                    if g_byte < bpp { ptr.add(g_byte).write_volatile(g); }
                    if b_byte < bpp { ptr.add(b_byte).write_volatile(b); }
                }
            }
        }
    }
}

// ── إثباتات Kani ─────────────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;
    use crate::framebuffer::FbInfo;

    // شاشة 1×2 حرف (أصغر ما يمكن لاختبار scroll)
    // عرض=8 (=CHAR_W), ارتفاع=32 (=2×CHAR_H)
    const W: u32 = 8;
    const H: u32 = 32;
    const FB_SIZE: usize = (W * H * 4) as usize;

    fn make_small_terminal(buf: &mut [u8; FB_SIZE]) -> Terminal {
        let fb = FbInfo {
            base:   buf.as_mut_ptr() as u64,
            pitch:  W * 4,
            width:  W,
            height: H,
            bpp:    32,
            r_pos:  16, g_pos: 8, b_pos: 0,
        };
        Terminal::new(fb, Color::WHITE, Color::BLACK).unwrap()
    }

    /// إثبات 4: حتمية موضع المؤشر
    /// يُثبت فقط منطق state machine (col/row) بدون loop الرسم الكبيرة
    #[kani::proof]
    fn proof_cursor_position_invariant() {
        let mut buf = [0u8; FB_SIZE];
        let mut term = make_small_terminal(&mut buf);

        // نُثبت السلوك لحالات بسيطة: \n, \r, وحرف عادي
        let byte: u8 = kani::any();
        kani::assume(byte == b'\n' || byte == b'\r' || byte == b'A');

        unsafe { term.put_byte(byte); }

        assert!(term.col < term.cols,
            "col يجب أن يكون أقل من cols دائماً");
        assert!(term.row < term.rows,
            "row يجب أن يكون أقل من rows دائماً");
    }

    /// إثبات 5: أمان عملية التمرير
    #[kani::proof]
    fn proof_scroll_bounds_safety() {
        // نبني Terminal مباشرة بدون unwrap() لتجنب false alarm من Kani
        const PW: u32 = 8;   // CHAR_W → 1 عمود
        const PH: u32 = 32;  // 2×CHAR_H → 2 صفوف
        const BYTES: usize = (PW * PH * 4) as usize;
        let mut buf = [0u8; BYTES];

        let fb = FbInfo {
            base:   buf.as_mut_ptr() as u64,
            pitch:  PW * 4,
            width:  PW,
            height: PH,
            bpp:    32,
            r_pos:  16, g_pos: 8, b_pos: 0,
        };
        let cols = PW as usize / crate::font::CHAR_W; // = 1
        let rows = PH as usize / crate::font::CHAR_H; // = 2

        let mut term = Terminal {
            fb,
            col:  0,
            row:  rows - 1, // آخر صف
            cols,
            rows,
            fg: Color::WHITE,
            bg: Color::BLACK,
        };

        unsafe { term.put_byte(b'\n'); }

        assert!(term.row < term.rows,
            "بعد التمرير، row يبقى في النطاق");
        assert_eq!(term.col, 0, "col = 0 بعد newline");
    }
}

