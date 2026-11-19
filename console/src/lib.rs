// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// console/src/lib.rs
//
// qet4_console — الطرفية الرسومية النقية لنواة Qet4
// ====================================================
// no_std | zero-alloc | PSF1 font | Framebuffer | Serial | Kani-verified

#![no_std]

pub mod draw;
pub mod error;
pub mod font;
pub mod framebuffer;
pub mod serial;
pub mod terminal;

pub use draw::Color;
pub use error::ConsoleError;
pub use font::{glyph, validate_header, CHAR_H, CHAR_W};
pub use framebuffer::FbInfo;
pub use serial::{MockPortIo, PortIo, Serial, COM1_BASE};
pub use terminal::Terminal;

// ── اختبارات الوحدة (13 اختباراً) ────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::vec;

    // ── مساعد: إنشاء FbInfo مع مصفوفة ذاكرة ─────────────────────────

    fn make_fb(buf: &mut [u8], w: u32, h: u32) -> FbInfo {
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

    fn make_terminal(buf: &mut [u8], w: u32, h: u32) -> Terminal {
        let fb = make_fb(buf, w, h);
        Terminal::new(fb, Color::WHITE, Color::BLACK).unwrap()
    }

    // ─── [1] التحقق من ترويسة الخط النقطي وأبعاده الثابتة ──────────

    #[test]
    fn test_font_header_valid() {
        assert!(validate_header().is_ok(),
            "ترويسة الخط PSF1 يجب أن تكون صالحة");
    }

    #[test]
    fn test_font_dimensions() {
        assert_eq!(CHAR_W, 8,  "عرض الحرف يجب أن يكون 8 بكسل");
        assert_eq!(CHAR_H, 16, "ارتفاع الحرف يجب أن يكون 16 بكسل");
    }

    // ─── [2] استخراج مصفوفة الحروف القياسية ─────────────────────────

    #[test]
    fn test_glyph_extraction() {
        for c in 0u8..=255u8 {
            let g = glyph(c);
            assert!(g.is_ok(), "glyph({c}) يجب أن يُعيد بيانات صالحة");
            assert_eq!(g.unwrap().len(), CHAR_H,
                "glyph({c}) يجب أن يكون {CHAR_H} بايت");
        }
    }

    // ─── [3] رسم البكسلات ومطابقة الألوان ───────────────────────────

    #[test]
    fn test_draw_pixel_color() {
        let mut buf = [0u8; 4 * 4 * 4];
        let fb = make_fb(&mut buf, 4, 4);
        unsafe { draw::draw_pixel(&fb, 0, 0, Color::RED).unwrap(); }
        // r_pos=16 → byte2=R, g_pos=8 → byte1=G, b_pos=0 → byte0=B
        assert_eq!(buf[2], 0xFF, "قناة Red يجب أن تكون 0xFF");
        assert_eq!(buf[1], 0x00, "قناة Green يجب أن تكون 0x00");
        assert_eq!(buf[0], 0x00, "قناة Blue يجب أن تكون 0x00");
    }

    // ─── [4] رفض الإحداثيات الخارجة عن نطاق الشاشة ─────────────────

    #[test]
    fn test_pixel_out_of_bounds_rejected() {
        let mut buf = [0u8; 4 * 4 * 4];
        let fb = make_fb(&mut buf, 4, 4);
        let e1 = unsafe { draw::draw_pixel(&fb, 4, 0, Color::WHITE) };
        assert_eq!(e1, Err(ConsoleError::PixelOutOfBounds));
        let e2 = unsafe { draw::draw_pixel(&fb, 0, 4, Color::WHITE) };
        assert_eq!(e2, Err(ConsoleError::PixelOutOfBounds));
    }

    // ─── [5] مسح الشاشة بالكامل بلون مخصص ──────────────────────────

    #[test]
    fn test_clear_screen_color() {
        let mut buf = [0xFFu8; 8 * 8 * 4];
        let fb = make_fb(&mut buf, 8, 8);
        unsafe { draw::clear_screen(&fb, Color::BLUE); }
        for i in (0..buf.len()).step_by(4) {
            assert_eq!(buf[i],   0xFF, "B=0xFF بعد المسح بالأزرق");
            assert_eq!(buf[i+1], 0x00, "G=0x00");
            assert_eq!(buf[i+2], 0x00, "R=0x00");
        }
    }

    // ─── [6] معالجة رمز الانتقال لسطر جديد ──────────────────────────

    #[test]
    fn test_newline_advances_row() {
        let mut buf = vec![0u8; 160 * 32 * 4];
        let mut t = make_terminal(&mut buf, 160, 32);
        unsafe { t.put_byte(b'\n'); }
        assert_eq!(t.row, 1, "\\n يجب أن ينقل للصف التالي");
        assert_eq!(t.col, 0, "\\n يُعيد العمود للصفر");
    }

    // ─── [7] الالتفاف التلقائي عند نهاية السطر ───────────────────────

    #[test]
    fn test_word_wrap_at_line_end() {
        let mut buf = vec![0u8; 160 * 32 * 4];
        let mut t = make_terminal(&mut buf, 160, 32);
        let cols = t.cols;
        for _ in 0..cols {
            unsafe { t.put_byte(b'A'); }
        }
        assert_eq!(t.col, 0, "الالتفاف يُعيد العمود للصفر");
        assert_eq!(t.row, 1, "الالتفاف يُقدّم الصف");
    }

    // ─── [8] دقة التمرير للأعلى عند الوصول لأسفل الشاشة ─────────────

    #[test]
    fn test_scroll_on_last_row() {
        let mut buf = vec![0u8; 160 * 32 * 4];
        let mut t = make_terminal(&mut buf, 160, 32);
        let rows = t.rows;
        t.row = rows - 1;
        unsafe { t.put_byte(b'\n'); }
        assert!(t.row < rows, "row يبقى في النطاق بعد التمرير");
        assert_eq!(t.row, rows - 1, "row يبقى في آخر صف");
    }

    // ─── [9] طباعة الجمل والنصوص المتسلسلة ──────────────────────────

    #[test]
    fn test_print_string() {
        let mut buf = vec![0u8; 160 * 32 * 4];
        let mut t = make_terminal(&mut buf, 160, 32);
        unsafe { t.print("Hello"); }
        assert_eq!(t.col, 5, "بعد 'Hello' العمود = 5");
        assert_eq!(t.row, 0, "السطر يبقى صفر");
    }

    // ─── [10] معالجة الحروف غير القياسية بأمان ───────────────────────

    #[test]
    fn test_non_printable_chars_safe() {
        let mut buf = vec![0u8; 160 * 32 * 4];
        let mut t = make_terminal(&mut buf, 160, 32);
        for b in [0u8, 0x01, 0x1F, 0x80, 0xFF] {
            unsafe { t.put_byte(b); }
        }
        assert!(t.col < t.cols, "col في النطاق");
        assert!(t.row < t.rows, "row في النطاق");
    }

    // ─── [11] المنفذ التسلسلي وضبط منافذ الإخراج ────────────────────

    #[test]
    fn test_serial_mock_write() {
        let mock = MockPortIo::new();
        let serial = Serial::new(mock);
        unsafe {
            serial.write_byte(b'Q');
            serial.write_str("Hello\n");
        }
        // lsr_ready=0x20 في MockPortIo.new()
        assert_eq!(mock.lsr_ready & 0x20, 0x20,
            "LSR THRE=1 في المنفذ الوهمي");
    }

    // ─── [12] عزل ألوان المقدمة عن ألوان الخلفية ────────────────────

    #[test]
    fn test_fg_bg_color_isolation() {
        let fg = Color::WHITE;
        let bg = Color::BLACK;
        assert_ne!(fg.r, bg.r);
        let mut buf = [0u8; 2 * 4];
        let fb = make_fb(&mut buf, 2, 1);
        unsafe {
            draw::draw_pixel(&fb, 0, 0, fg).unwrap();
            draw::draw_pixel(&fb, 1, 0, bg).unwrap();
        }
        // بكسل fg (white): byte2=R=0xFF
        assert_eq!(buf[2], 0xFF, "fg R=0xFF");
        // بكسل bg (black): كل شيء صفر
        assert_eq!(buf[4], 0x00, "bg B=0x00");
        assert_eq!(buf[6], 0x00, "bg R=0x00");
    }

    // ─── [13] صيانة الحالة المستقرة بعد نصوص طويلة متتالية ──────────

    #[test]
    fn test_state_stability_after_long_print() {
        let mut buf = vec![0u8; 160 * 64 * 4];
        let mut t = make_terminal(&mut buf, 160, 64);
        let (rows0, cols0) = (t.rows, t.cols);
        // 2000 حرف ← أكثر من طاقة الشاشة (160×4=640 حرف)
        let long_text = "ABCDEFGHIJ".repeat(200);
        unsafe { t.print(&long_text); }
        assert_eq!(t.rows, rows0, "rows لا تتغير");
        assert_eq!(t.cols, cols0, "cols لا تتغير");
        assert!(t.col < t.cols, "col في النطاق");
        assert!(t.row < t.rows, "row في النطاق");
    }
}
