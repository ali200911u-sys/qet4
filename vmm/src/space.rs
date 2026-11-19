// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// vmm/src/space.rs
//
// AddressSpace — فضاء عناوين عملية مستقل
// =========================================
// ينشئ PML4 جديد، يستنسخ خرائط النواة الثابتة،
// ويترك منطقة المستخدم فارغة ومعزولة.

use crate::entry::{PTE_WRITABLE, PTE_USER};
use crate::error::VmmError;
use crate::table::{FrameAllocator, PhysAccess, PAGE_SIZE};

/// إنشاء فضاء عناوين مستخدم جديد (PML4 منفصل)
///
/// يستنسخ من boot_pml4 فقط:
///   PDP[0] (0-1GB)  — identity map + kernel
///   PDP[1] (1-2GB)  — kernel
///   PDP[3] (3-4GB)  — framebuffer و MMIO
///
/// يترك PDP[2] (2-3GB) فارغاً — منطقة كود المستخدم يُبنى لاحقاً
///
/// # Returns
/// العنوان الفيزيائي للـ PML4 الجديد
pub fn create_user_space<A: FrameAllocator, M: PhysAccess>(
    mem:       &mut M,
    alloc:     &mut A,
    boot_pml4: u64,
) -> Result<u64, VmmError> {
    // 1. تخصيص PML4 جديد + تصفير
    let new_pml4 = alloc.alloc_frame().ok_or(VmmError::OutOfFrames)?;
    mem.zero_frame(new_pml4);

    // 2. قراءة PDP الخاص بـ boot من PML4[0]
    let boot_pml4_e0 = mem.read_entry(boot_pml4, 0);
    if !boot_pml4_e0.is_present() {
        return Err(VmmError::NotMapped);
    }
    let boot_pdp_phys = boot_pml4_e0.frame_phys();

    // 3. تخصيص PDP جديد + تصفير
    let new_pdp = alloc.alloc_frame().ok_or(VmmError::OutOfFrames)?;
    mem.zero_frame(new_pdp);

    // 4. استنساخ الإدخالات الثابتة للنواة فقط
    //    PDP[0]: 0x0000_0000 – 0x3FFF_FFFF (identity map)
    //    PDP[1]: 0x4000_0000 – 0x7FFF_FFFF (kernel)
    //    PDP[3]: 0xC000_0000 – 0xFFFF_FFFF (framebuffer, MMIO)
    for slot in [0usize, 1, 3] {
        let e = mem.read_entry(boot_pdp_phys, slot);
        mem.write_entry(new_pdp, slot, e);
    }
    // PDP[2] (0x8000_0000 - 0xBFFF_FFFF) تُترك فارغة → فضاء المستخدم

    // 5. كتابة PDP الجديد في PML4[0] مع علامة USER
    use crate::entry::PageTableEntry;
    mem.write_entry(
        new_pml4,
        0,
        PageTableEntry::new(new_pdp, PTE_WRITABLE | PTE_USER),
    );

    Ok(new_pml4)
}

/// التحقق من بافر مستخدم: ptr+len داخل نطاق المستخدم + الصفحات مربوطة وذات صلاحية صحيحة
///
/// - يُعيد `false` إذا كان الـ ptr أو ptr+len يتجاوزان USER_CANONICAL_MAX
/// - يُعيد `false` إذا كانت أي صفحة غير موجودة أو غير مصرح للمستخدم
/// - بافرات قصيرة (≤ 8 صفحات): يفحص كل صفحة
/// - بافرات كبيرة: يفحص الأولى والأخيرة فقط
pub fn validate_user_buffer<M: PhysAccess>(
    mem:       &M,
    pml4_phys: u64,
    ptr:       u64,
    len:       usize,
    need_write: bool,
) -> bool {
    use crate::addr::validate_user_range;

    if !validate_user_range(ptr, len) { return false; }
    if len == 0 { return true; }

    let end = ptr.saturating_add(len as u64);
    let first_page = ptr & !0xFFF;
    let pages = ((end - first_page) + 0xFFF) >> 12;

    let check_page = |virt: u64| -> bool {
        // translate يُرجع None إذا غير موجودة أو USER bit غير مضبوط
        // نقرأ إدخال PT مباشرة للتحقق من USER flag
        use crate::addr::{pml4_idx, pdp_idx, pd_idx, pt_idx};
        let e4 = mem.read_entry(pml4_phys, pml4_idx(virt));
        if !e4.is_present() || !e4.is_user() { return false; }
        let e3 = mem.read_entry(e4.frame_phys(), pdp_idx(virt));
        if !e3.is_present() || !e3.is_user() { return false; }
        let e2 = mem.read_entry(e3.frame_phys(), pd_idx(virt));
        if !e2.is_present() || !e2.is_user() { return false; }
        let e1 = mem.read_entry(e2.frame_phys(), pt_idx(virt));
        if !e1.is_present() || !e1.is_user() { return false; }
        if need_write && !e1.is_writable()   { return false; }
        true
    };

    if pages <= 8 {
        let mut page = first_page;
        while page < end {
            if !check_page(page) { return false; }
            page += PAGE_SIZE as u64;
        }
    } else {
        if !check_page(first_page)       { return false; }
        if !check_page((end - 1) & !0xFFF) { return false; }
    }
    true
}
