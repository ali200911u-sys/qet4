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
    let has_devmap =
        crate::sched::check_cap(slot, crate::cap::CapType::DeviceMap, crate::cap::CAP_READ);

    if let Some(fb) = crate::mm::get_framebuffer() {
        let fmt = (fb.bytes_pp as u32)
            | ((fb.r_pos as u32) << 8)
            | ((fb.g_pos as u32) << 16)
            | ((fb.b_pos as u32) << 24);
        let (phys_lo, phys_hi) = if has_devmap {
            (fb.phys_addr as u32, (fb.phys_addr >> 32) as u32)
        } else {
            (0, 0) // تصفير — لا كشف للعنوان الفيزيائي
        };
        let info: [u32; 6] = [fb.width, fb.height, fb.pitch, fmt, phys_lo, phys_hi];
        // SAFETY: `vmm::validate_user_buffer` checked 24 writable user bytes at `ptr`.
        unsafe {
            crate::mm::user_ptr::write_user(ptr, info);
        }
        fb.pitch as u64 * fb.height as u64
    } else {
        u64::MAX
    }
}
