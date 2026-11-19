// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! Bitmap Font Renderer — PSF1 8×16 (Terminus16)
//! يُدمج الخط مباشرةً في الكرنل عبر include_bytes!
//! لا heap، لا allocations — كل شيء بقيم ثابتة

use crate::mm::FramebufferInfo;

// PSF1 header: 4 bytes [magic0, magic1, mode, char_size]
// glyph data يبدأ من byte 4
const FONT_DATA: &[u8] = include_bytes!("font_data.psf");
pub const CHAR_W: usize = 8;
pub const CHAR_H: usize = 16;
const HEADER:     usize = 4;  // PSF1 header size

// ───────────────────────────────────────────────────────────────────────
// Primitive: رسم حرف واحد
// ───────────────────────────────────────────────────────────────────────

/// رسم حرف ASCII واحد عند إحداثيات بكسل (x, y)
/// fg / bg = (R, G, B)
pub unsafe fn draw_char(
    fb:  &FramebufferInfo,
    x:   usize,
    y:   usize,
    c:   u8,
    fg:  (u8, u8, u8),
    bg:  (u8, u8, u8),
) {
    if x + CHAR_W > fb.width  as usize { return; }
    if y + CHAR_H > fb.height as usize { return; }

    let glyph = HEADER + (c as usize) * CHAR_H;
    if glyph + CHAR_H > FONT_DATA.len() { return; }

    let bpp   = fb.bytes_pp as usize;
    let pitch = fb.pitch    as usize;
    let base  = fb.virt_addr as *mut u8;
    let r_byte = (fb.r_pos / 8) as usize;
    let g_byte = (fb.g_pos / 8) as usize;
    let b_byte = (fb.b_pos / 8) as usize;

    for row in 0..CHAR_H {
        let bits = FONT_DATA[glyph + row];
        for col in 0..CHAR_W {
            let (pr, pg, pb) = if (bits >> (7 - col)) & 1 != 0 { fg } else { bg };
            let ptr = base.add((y + row) * pitch + (x + col) * bpp);
            for i in 0..bpp           { ptr.add(i).write_volatile(0); }
            if r_byte < bpp { ptr.add(r_byte).write_volatile(pr); }
            if g_byte < bpp { ptr.add(g_byte).write_volatile(pg); }
            if b_byte < bpp { ptr.add(b_byte).write_volatile(pb); }
        }
    }
}

// ───────────────────────────────────────────────────────────────────────
// FbConsole — terminal بسيط فوق الـ Framebuffer
// ───────────────────────────────────────────────────────────────────────

/// Terminal state: يتتبع موقع المؤشر وأبعاد الـ FB بالحروف
pub struct FbConsole {
    pub fb:      FramebufferInfo,
    pub col:     usize,  // عمود الحرف الحالي (بالحروف)
    pub row:     usize,  // صف الحرف الحالي (بالحروف)
    pub fg:      (u8, u8, u8),
    pub bg:      (u8, u8, u8),
    pub cols:    usize,  // عدد الأعمدة
    pub rows:    usize,  // عدد الصفوف
}

impl FbConsole {
    pub fn new(fb: FramebufferInfo) -> Self {
        let cols = fb.width  as usize / CHAR_W;
        let rows = fb.height as usize / CHAR_H;
        FbConsole {
            fb, col: 0, row: 0,
            fg: (0xFF, 0xFF, 0xFF), // أبيض
            bg: (0x00, 0x00, 0x00), // أسود
            cols, rows,
        }
    }

    /// مسح الشاشة بلون الخلفية
    pub unsafe fn clear(&mut self) {
        let bpp   = self.fb.bytes_pp as usize;
        let pitch = self.fb.pitch    as usize;
        let h     = self.fb.height   as usize;
        let w     = self.fb.width    as usize;
        let base  = self.fb.virt_addr as *mut u8;
        let r_byte = (self.fb.r_pos / 8) as usize;
        let g_byte = (self.fb.g_pos / 8) as usize;
        let b_byte = (self.fb.b_pos / 8) as usize;
        let (br, bg, bb) = self.bg;

        for row in 0..h {
            for col in 0..w {
                let ptr = base.add(row * pitch + col * bpp);
                for i in 0..bpp { ptr.add(i).write_volatile(0); }
                if r_byte < bpp { ptr.add(r_byte).write_volatile(br); }
                if g_byte < bpp { ptr.add(g_byte).write_volatile(bg); }
                if b_byte < bpp { ptr.add(b_byte).write_volatile(bb); }
            }
        }
        self.col = 0;
        self.row = 0;
    }

    /// طباعة حرف مع معالجة \n
    pub unsafe fn put_char(&mut self, c: u8) {
        if c == b'\n' {
            self.col = 0;
            self.row += 1;
            if self.row >= self.rows { self.scroll(); }
            return;
        }
        if c == b'\r' { self.col = 0; return; }

        draw_char(
            &self.fb,
            self.col * CHAR_W,
            self.row * CHAR_H,
            c,
            self.fg,
            self.bg,
        );
        self.col += 1;
        if self.col >= self.cols {
            self.col = 0;
            self.row += 1;
            if self.row >= self.rows { self.scroll(); }
        }
    }

    /// طباعة سلسلة نصية
    pub unsafe fn print(&mut self, s: &str) {
        for b in s.bytes() { self.put_char(b); }
    }

    /// Scroll بسيط: ينسخ كل صف للأعلى بمقدار صف واحد
    unsafe fn scroll(&mut self) {
        let bpp   = self.fb.bytes_pp as usize;
        let pitch = self.fb.pitch    as usize;
        let base  = self.fb.virt_addr as *mut u8;
        let row_bytes = CHAR_H * pitch;
        let total_rows = self.rows;

        // انسخ صف[1..N] إلى صف[0..N-1]
        for r in 0..(total_rows - 1) {
            let src = base.add((r + 1) * row_bytes);
            let dst = base.add(r * row_bytes);
            core::ptr::copy(src, dst, row_bytes);
        }

        // امسح آخر صف
        let last = base.add((total_rows - 1) * row_bytes);
        let (br, bg, bb) = self.bg;
        let r_byte = (self.fb.r_pos / 8) as usize;
        let g_byte = (self.fb.g_pos / 8) as usize;
        let b_byte = (self.fb.b_pos / 8) as usize;
        for row in 0..CHAR_H {
            for col in 0..(self.fb.width as usize) {
                let ptr = last.add(row * pitch + col * bpp);
                for i in 0..bpp { ptr.add(i).write_volatile(0); }
                if r_byte < bpp { ptr.add(r_byte).write_volatile(br); }
                if g_byte < bpp { ptr.add(g_byte).write_volatile(bg); }
                if b_byte < bpp { ptr.add(b_byte).write_volatile(bb); }
            }
        }

        self.row = total_rows - 1;
    }
}
