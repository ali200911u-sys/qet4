// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
// kernel/mm/fb.rs
//
// كود الـ Framebuffer المنفصل عن منطق الـ PMM
// مستخرج من mm/mod.rs لتقليص مسؤوليات ذلك الملف

use crate::serial_log;
use crate::hal::boot::FramebufferBootInfo;

/// معلومات الـ Framebuffer الجاهزة للاستخدام بعد التهيئة
#[derive(Clone, Copy)]
pub struct FramebufferInfo {
    pub phys_addr:  u64,
    pub virt_addr:  u64,
    pub pitch:      u32,
    pub width:      u32,
    pub height:     u32,
    pub bpp:        u8,
    pub r_pos:      u8,
    pub g_pos:      u8,
    pub b_pos:      u8,
    pub bytes_pp:   u8,
}

impl FramebufferInfo {
    pub fn bytes_pp(&self) -> u8    { self.bytes_pp }
    pub fn r_byte(&self)   -> usize { (self.r_pos / 8) as usize }
    pub fn g_byte(&self)   -> usize { (self.g_pos / 8) as usize }
    pub fn b_byte(&self)   -> usize { (self.b_pos / 8) as usize }
}

/// الـ FB info الجاهزة (مملوءة بعد apply_framebuffer_map)
static mut FB_INFO: Option<FramebufferInfo> = None;

/// ربط الـ Framebuffer الفيزيائي بعنوان افتراضي ثابت في فضاء الكرنل
pub unsafe fn apply_framebuffer_map(fb: &FramebufferBootInfo) {
    use crate::mm::vmm::{map_page_in, current_root, PTE_WRITABLE, FB_VIRT_BASE, PTE_PCD, PTE_WC};

    if fb.bpp < 15 {
        serial_log!("[mm] FB map skipped: bpp={} (need RGB)\n", fb.bpp);
        return;
    }

    let phys     = fb.phys_base;
    let pitch    = fb.pitch;
    let width    = fb.width;
    let height   = fb.height;
    let bpp      = fb.bpp;
    let r_pos    = fb.r_pos;
    let g_pos    = fb.g_pos;
    let b_pos    = fb.b_pos;

    let bytes_pp    = ((bpp as u32 + 7) / 8) as u8;
    let total_bytes = pitch as u64 * height as u64;
    let pages       = ((total_bytes + 0xFFF) / 0x1000) as usize;
    let phys_base   = phys & !0xFFF;
    let virt_base   = FB_VIRT_BASE;
    let cr3         = current_root();
    let flags       = PTE_WRITABLE | PTE_WC; // Phase 37: WC بدلاً من PCD فقط

    let mut mapped = 0usize;
    for i in 0..pages {
        let p = phys_base + (i * 0x1000) as u64;
        let v = virt_base + (i * 0x1000) as u64;
        match map_page_in(cr3, v, p, flags) {
            Ok(())  => mapped += 1,
            Err(e)  => {
                serial_log!("[mm] FB map error page {} : {}\n", i, e);
                break;
            }
        }
    }

    let virt_addr = virt_base + (phys & 0xFFF);
    serial_log!(
        "[mm] FB: phys={:#010x} → virt={:#010x} pages={} bpp={} {}x{}\n",
        phys, virt_addr, mapped, bpp, width, height
    );

    FB_INFO = Some(FramebufferInfo {
        phys_addr: phys,
        virt_addr,
        pitch,
        width,
        height,
        bpp,
        r_pos,
        g_pos,
        b_pos,
        bytes_pp,
    });
}

/// الحصول على معلومات الـ Framebuffer (None إذا لم يُهيَّأ بعد)
pub fn get_framebuffer() -> Option<FramebufferInfo> {
    unsafe { FB_INFO }
}
