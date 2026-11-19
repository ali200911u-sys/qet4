// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Syscall — Graphics syscalls
///
/// SYS_GET_FB_INFO: يُعيد معلومات FB كاملة شاملاً phys_addr و total_size
/// Phase 36 (Zero-Copy): display_server يستخدم phys_addr مع sys_dev_map
/// للكتابة المباشرة في ذاكرة الشاشة بدون نداءات نظام أثناء الرسم.

use crate::mm::vmm;

/// SYS_GET_FB_INFO — يُعيد 6 × u32 في مصفوفة المستخدم
///
/// الحقول:
///   [0] width     [1] height    [2] pitch
///   [3] fmt (bytes_pp|r_pos<<8|g_pos<<16|b_pos<<24)
///   [4] phys_addr_lo (32 bit سفلي)  ← Phase 36 جديد
///   [5] phys_addr_hi (32 bit علوي)  ← Phase 36 جديد
///
/// P117-fix: يتطلب CapType::DeviceMap + CAP_READ لكشف phys_addr.
/// العمليات بدون الصلاحية تحصل على أبعاد الشاشة فقط مع تصفير [4..5].
/// يمنع أي عملية غير مميزة من معرفة العنوان الفيزيائي لـ VRAM/PCIe BAR
/// (يُعطّل KASLR bypass وهجمات Rowhammer/DMA الموجّهة).
///
/// يُعيد: total_bytes | u64::MAX عند فشل
pub fn sys_get_fb_info(ptr: u64) -> u64 {
    if !vmm::validate_user_buffer(ptr, 24, true) { return u64::MAX; } // 6 × u32

    // P117-fix: فحص CapType::DeviceMap لتحديد مستوى المعلومات المُعادة
    let slot = crate::sched::current_slot();
    let has_devmap = unsafe {
        crate::sched::check_cap(slot, crate::cap::CapType::DeviceMap, crate::cap::CAP_READ)
    };

    if let Some(fb) = crate::mm::get_framebuffer() {
        let out = ptr as *mut u32;
        unsafe {
            out.add(0).write_volatile(fb.width);
            out.add(1).write_volatile(fb.height);
            out.add(2).write_volatile(fb.pitch);
            let fmt = (fb.bytes_pp as u32)
                    | ((fb.r_pos as u32) << 8)
                    | ((fb.g_pos as u32) << 16)
                    | ((fb.b_pos as u32) << 24);
            out.add(3).write_volatile(fmt);
            // Phase 36: phys_addr للكتابة المباشرة عبر sys_dev_map
            // P117-fix: فقط أصحاب DeviceMap يحصلون على العنوان الفيزيائي الحقيقي
            if has_devmap {
                out.add(4).write_volatile(fb.phys_addr as u32);
                out.add(5).write_volatile((fb.phys_addr >> 32) as u32);
            } else {
                out.add(4).write_volatile(0); // تصفير — لا كشف للعنوان الفيزيائي
                out.add(5).write_volatile(0);
            }
        }
        fb.pitch as u64 * fb.height as u64
    } else {
        u64::MAX
    }
}

/// SYS_DRAW_FB — محتفظ به للتوافق (deprecated بعد Phase 36)
/// P23-fix: استُبدل فحص DISPLAY_SERVER_PID بفحص CapType::DeviceMap
/// النواة لا تعرف هوية خدمة العرض — تعتمد على الـ Capability فقط
pub fn sys_draw_fb(src_ptr: u64, dst_off: usize, len: usize) -> u64 {
    // يتطلب DeviceMap cap (يملكها display_server المُرخّص من services.rs)
    let slot = crate::sched::current_slot();
    let allowed = unsafe {
        crate::sched::check_cap(slot, crate::cap::CapType::DeviceMap, crate::cap::CAP_WRITE)
    };
    if !allowed { return u64::MAX - 1; }
    if len == 0 { return 0; }
    if !crate::mm::vmm::validate_user_buffer(src_ptr, len, false) { return u64::MAX; }
    if let Some(fb) = crate::mm::get_framebuffer() {
        let total = fb.pitch as usize * fb.height as usize;
        if dst_off.saturating_add(len) > total { return u64::MAX - 1; }
        let dst = (fb.virt_addr + dst_off as u64) as *mut u8;
        unsafe {
            let src = src_ptr as *const u8;
            for i in 0..len { dst.add(i).write_volatile(src.add(i).read()); }
        }
        0
    } else { u64::MAX - 2 }
}

/// SYS_DRAW_CHAR_FB — محذوف (P14: كود Ring 0 لا يرسم أحرفاً)
/// مكانه display_server في Ring 3 يرسم مباشرة عبر sys_dev_map
#[allow(unused_variables)]
pub fn sys_draw_char_fb(_arg1: u64, _arg2: u64, _arg3: u64) -> u64 {
    u64::MAX // ENOSYS — منقولة لـ display_server
}

/// SYS_FILL_FB_RECT — محذوف (P14: كود Ring 0 لا يملأ مستطيلات)
/// مكانه display_server في Ring 3 يتعامل مع Framebuffer مباشرة
#[allow(unused_variables)]
pub fn sys_fill_fb_rect(_arg1: u64, _arg2: u64, _arg3: u64) -> u64 {
    u64::MAX // ENOSYS — منقولة لـ display_server
}
