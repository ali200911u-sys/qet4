// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// bootloader/src/gop.rs
//
// استخراج Framebuffer عبر UEFI Graphics Output Protocol (GOP)
// يجب استدعاؤه قبل ExitBootServices — بعدها يظل الـ Framebuffer pointer صالحاً
//
// التحقق الدفاعي: يستخدم bootloader_core للتحقق من الـ Framebuffer قبل إرجاعه

use crate::uefi_types::*;
use crate::boot_info::FramebufferBootInfo;
use bootloader_core::validate_framebuffer;

// ── GUID لـ Graphics Output Protocol ─────────────────────────────────────
// {9042A9DE-23DC-4A38-96FB-7ADED080516A}
const EFI_GRAPHICS_OUTPUT_PROTOCOL_GUID: EfiGuid = EfiGuid {
    data1: 0x9042_A9DE,
    data2: 0x23DC,
    data3: 0x4A38,
    data4: [0x96, 0xFB, 0x7A, 0xDE, 0xD0, 0x80, 0x51, 0x6A],
};

// ── Req #52: قراءة الدقة الأصلية من EDID ─────────────────────────────────

/// قراءة الدقة الأصلية للشاشة من بيانات EDID (Preferred Detailed Timing)
///
/// EDID Spec §3.10: أول Detailed Timing Descriptor يبدأ عند offset 54 (0x36).
/// الدقة (H×V) مُشفَّرة في 10 bytes.
///
/// # Safety
/// يتطلب `edid_ptr` صالحاً وحجم ≥ 128 bytes
pub unsafe fn parse_edid_native_resolution(edid_ptr: *const u8, size: u32) -> Option<(u32, u32)> {
    if edid_ptr.is_null() || size < 128 { return None; }
    let edid = core::slice::from_raw_parts(edid_ptr, 128.min(size as usize));

    // فحص EDID Magic Header: {0x00,0xFF,0xFF,0xFF,0xFF,0xFF,0xFF,0x00}
    let magic = [0x00u8, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];
    if edid[0..8] != magic { return None; }

    // أول Detailed Timing Descriptor عند offset 54
    // H Active: bits [7:0] = byte 56, bits [11:8] = byte 58[7:4]
    // V Active: bits [7:0] = byte 59, bits [11:8] = byte 61[7:4]
    let h_active = (edid[56] as u32) | (((edid[58] as u32 >> 4) & 0xF) << 8);
    let v_active = (edid[59] as u32) | (((edid[61] as u32 >> 4) & 0xF) << 8);

    if h_active == 0 || v_active == 0 { return None; }
    Some((h_active, v_active))
}

/// استعلام EDID عبر EFI_EDID_ACTIVE_PROTOCOL لاكتشاف الدقة الأصلية
///
/// # Safety
/// يصل لـ UEFI Boot Services — يجب الاستدعاء قبل ExitBootServices
unsafe fn query_edid_resolution(boot_sv: *mut EfiBootServices) -> Option<(u32, u32)> {
    let mut edid_ptr: *mut EfiEdidProtocol = core::ptr::null_mut();
    let s = ((*boot_sv).locate_protocol)(
        &EFI_EDID_ACTIVE_PROTOCOL_GUID,
        core::ptr::null_mut(),
        &mut edid_ptr as *mut _ as *mut *mut core::ffi::c_void,
    );
    if s != 0 || edid_ptr.is_null() { return None; }
    let edid = &*edid_ptr;
    parse_edid_native_resolution(edid.edid, edid.size_of_edid)
}

// ── Pixel Format enum ─────────────────────────────────────────────────────
// مطابق لـ UEFI spec EFI_GRAPHICS_PIXEL_FORMAT
const PIXEL_RED_GREEN_BLUE_RESERVED: u32 = 0;  // R@0, G@8, B@16
const PIXEL_BLUE_GREEN_RED_RESERVED: u32 = 1;  // B@0, G@8, R@16

// ── هياكل GOP ────────────────────────────────────────────────────────────

#[repr(C)]
struct EfiGraphicsOutputModeInfo {
    version:               u32,
    horizontal_resolution: u32,
    vertical_resolution:   u32,
    pixel_format:          u32,
    pixel_information:     [u32; 4],  // PixelBitmask (نتجاهله للـ RGB/BGR)
    pixels_per_scan_line:  u32,       // stride بالـ pixels
}

#[repr(C)]
struct EfiGraphicsOutputProtocolMode {
    max_mode:       u32,
    mode:           u32,
    info:           *const EfiGraphicsOutputModeInfo,
    size_of_info:   u64,
    frame_buffer_base: u64,         // ← العنوان الفيزيائي للـ Framebuffer
    frame_buffer_size: u64,
}

#[repr(C)]
struct EfiGraphicsOutputProtocol {
    // دالة query_mode: تُرجع معلومات mode معيّن
    query_mode: unsafe extern "efiapi" fn(
        this:      *mut EfiGraphicsOutputProtocol,
        mode_num:  u32,
        info_size: *mut u64,
        info:      *mut *const EfiGraphicsOutputModeInfo,
    ) -> u64,

    // دالة set_mode: تُفعّل mode معيّن
    set_mode: unsafe extern "efiapi" fn(
        this:     *mut EfiGraphicsOutputProtocol,
        mode_num: u32,
    ) -> u64,

    // دالة blt: رسم مستطيلات — لا نحتاجها
    blt: *const core::ffi::c_void,

    // حالة الـ mode الحالي
    mode: *const EfiGraphicsOutputProtocolMode,
}

// ── الدالة الرئيسية ───────────────────────────────────────────────────────

/// جلب معلومات الـ Framebuffer عبر GOP
///
/// Req #52: يستعلم عن EDID أولاً للحصول على الدقة الأصلية للشاشة.
/// إذا لم تُوجد EDID أو لم يُطابق mode، يُفضّل 1024×768، وإلا أكبر دقة متاحة.
/// يُرجع None إذا لم يُعثر على GOP.
///
/// # Safety
/// يصل لـ UEFI Boot Services — يجب الاستدعاء قبل ExitBootServices
pub unsafe fn locate_framebuffer(
    boot_sv: *mut EfiBootServices,
) -> Option<FramebufferBootInfo> {
    // [1] البحث عن GOP protocol عبر LocateProtocol
    let mut gop_ptr: *mut EfiGraphicsOutputProtocol = core::ptr::null_mut();
    let status = ((*boot_sv).locate_protocol)(
        &EFI_GRAPHICS_OUTPUT_PROTOCOL_GUID,
        core::ptr::null_mut(),
        &mut gop_ptr as *mut _ as *mut *mut core::ffi::c_void,
    );

    if status != 0 || gop_ptr.is_null() {
        return None;
    }

    let gop = &mut *gop_ptr;
    let mode_ptr  = (*gop_ptr).mode;
    let mode_info  = &*mode_ptr;

    let max_modes = mode_info.max_mode;
    if max_modes == 0 {
        return None;
    }

    // [Req #52] استعلام EDID للحصول على الدقة الأصلية للشاشة
    let edid_resolution = query_edid_resolution(boot_sv);

    // [2] اختيار أفضل mode
    // الأولوية: (1) EDID native resolution → (2) 1024×768 → (3) أكبر مساحة
    let mut chosen_mode: u32    = mode_info.mode; // الـ mode الحالي افتراضاً
    let mut best_area:   u64    = 0;
    let mut found_preferred: bool = false;

    for m in 0..max_modes {
        let mut info_size: u64 = 0;
        let mut info_ptr: *const EfiGraphicsOutputModeInfo = core::ptr::null();

        let s = (gop.query_mode)(gop_ptr, m, &mut info_size, &mut info_ptr);
        if s != 0 || info_ptr.is_null() { continue; }

        let info = &*info_ptr;
        let w = info.horizontal_resolution as u64;
        let h = info.vertical_resolution   as u64;
        let area = w * h;

        // [Req #52] الأفضلية الأولى: EDID native resolution
        if let Some((ew, eh)) = edid_resolution {
            if w == ew as u64 && h == eh as u64 && !found_preferred {
                chosen_mode    = m;
                found_preferred = true;
            }
        }

        // الأفضلية الثانية: 1024×768 (ثابت مع QEMU OVMF)
        if !found_preferred && w == 1024 && h == 768 {
            chosen_mode    = m;
            found_preferred = true;
        }

        // إذا لم نجد الـ preferred بعد: نختار أكبر مساحة
        if !found_preferred && area > best_area {
            best_area   = area;
            chosen_mode = m;
        }
    }

    // [3] تفعيل الـ mode المختار (إذا كان مختلفاً عن الحالي)
    if chosen_mode != mode_info.mode {
        let s = (gop.set_mode)(gop_ptr, chosen_mode);
        if s != 0 {
            // فشل تغيير الـ mode — نستمر بالـ mode الحالي
        }
    }

    // [4] قراءة معلومات الـ mode الحالي (بعد set_mode)
    let current_mode = &*(*gop_ptr).mode;
    let current_info = &*current_mode.info;

    let width   = current_info.horizontal_resolution;
    let height  = current_info.vertical_resolution;
    let stride  = current_info.pixels_per_scan_line;

    let bpp   = 32u8;

    // [جديد] checked_mul لتجنب overflow في stride * 4
    // stride هو u32 — قيم كبيرة جداً ممكنة نظرياً
    let pitch = match stride.checked_mul(4) {
        Some(p) => p,
        None    => return None,  // overflow = headless mode آمن
    };

    // [5] تحديد ترتيب قنوات اللون
    let (r_pos, g_pos, b_pos) = match current_info.pixel_format {
        PIXEL_RED_GREEN_BLUE_RESERVED => (0u8, 8u8, 16u8),
        PIXEL_BLUE_GREEN_RED_RESERVED => (16u8, 8u8, 0u8),
        _ => (16u8, 8u8, 0u8),
    };

    let phys_base = current_mode.frame_buffer_base;

    // [جديد] التحقق من الـ Framebuffer عبر bootloader_core
    // يتحقق: عدم التداخل مع الكرنل، المحاذاة 4096، الأبعاد غير صفرية
    if validate_framebuffer(phys_base, pitch, width, height).is_err() {
        // الـ Framebuffer غير صالح — نتحول لـ Headless mode بأمان
        return None;
    }

    Some(FramebufferBootInfo {
        phys_base,
        pitch,
        width,
        height,
        bpp,
        r_pos,
        g_pos,
        b_pos,
    })
}
