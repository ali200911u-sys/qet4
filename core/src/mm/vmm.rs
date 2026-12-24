// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! مدير الذاكرة الافتراضية (Virtual Memory Manager) — طبقة السياسة المستقلة عن المعمارية.
//!
//! جميع تفاصيل مستويات جداول الصفحات (PML4/TTBR/Sv39/Sv48) وترميز البتات معزولة بالكامل
//! خلف العقد الواحد `crate::arch` (`core/src/arch/<cpu>/mmu.rs`).

use crate::arch as mmu;

/// أعلام إدخال جدول الصفحات — مُعاد تصديرها من arch
#[cfg(target_arch = "x86_64")]
pub use mmu::PTE_PRESENT;
pub use mmu::{
    PTE_WRITABLE, PTE_USER, PTE_PCD, PTE_NO_EXEC,
    PTE_WC, PTE_SHM, PTE_COW, PAGE_SIZE,
};

pub use super::layout::FB_VIRT_BASE;
pub use super::layout::USER_SPACE_END;

/// قراءة عنوان جذر جدول الصفحات الحالي
pub fn current_root() -> u64 {
    unsafe { mmu::user_root() }
}

/// قراءة PTE لعنوان افتراضي في جدول صفحات محدد
pub unsafe fn get_mapped_pte(root_phys: u64, virt: u64) -> Option<u64> {
    mmu::get_mapped_pte(root_phys, virt)
}

/// قراءة العنوان الفيزيائي المرسوم في جدول صفحات محدد (يدعم صفحات 1GB/2MB/4KB)
pub unsafe fn get_mapped_phys(root_phys: u64, virt: u64) -> Option<u64> {
    mmu::get_mapped_phys(root_phys, virt)
}

/// تحويل عنوان افتراضي لصفحة 4KB إلى فيزيائي عبر جذر محدد
pub unsafe fn virt_to_phys(root_phys: u64, virt: u64) -> Option<u64> {
    mmu::virt_to_phys(root_phys, virt)
}

/// ربط صفحة 4KB في فضاء العنونة الحالي
pub unsafe fn map_page(virt: u64, phys: u64, flags: u64) -> Result<(), &'static str> {
    mmu::map_page_in(current_root(), virt, phys, flags)
}

/// إزالة ربط صفحة 4KB من فضاء العنونة الحالي + إبطال TLB المحلي
pub unsafe fn unmap_page(virt: u64) {
    mmu::unmap_page_in(current_root(), virt, false);
}

/// ربط صفحة 4KB في جدول صفحات محدد
pub unsafe fn map_page_in(root_phys: u64, virt: u64, phys: u64, flags: u64) -> Result<(), &'static str> {
    mmu::map_page_in(root_phys, virt, phys, flags)
}

/// إزالة ربط صفحة 4KB من جدول محدد + TLB Shootdown للأنوية الأخرى
pub unsafe fn unmap_page_in(root_phys: u64, virt: u64) {
    mmu::unmap_page_in(root_phys, virt, true);
}

/// تحديث أعلام صلاحيات صفحة موجودة في جدول محدد (يدمج/يرفع الأعلام)
pub unsafe fn update_page_flags_in(root_phys: u64, virt: u64, new_flags: u64) {
    mmu::update_page_flags_in(root_phys, virt, new_flags);
}

/// ضبط صلاحيات صفحة مستخدم بالكامل (لنداء `SYS_MPROTECT` بما في ذلك `PROT_NONE`/`RO`/`RX`)
pub unsafe fn set_page_flags_in(root_phys: u64, virt: u64, leaf_flags: u64) {
    mmu::set_page_flags_in(root_phys, virt, leaf_flags);
}

/// التحقق الصارم من صلاحية مؤشر بافر المستخدم عبر فحص جميع الصفحات في النطاق
/// (يدعم الإيقاظ الكسول لصفحات `PROT_LAZY` عند تمريرها لنداءات النظام)
pub fn validate_user_buffer(ptr: u64, len: usize, writable: bool) -> bool {
    if len == 0 { return true; }
    let end = match ptr.checked_add(len as u64) {
        None => return false,
        Some(e) => e,
    };
    if ptr < super::layout::USER_CODE_BASE || end > USER_SPACE_END {
        return false;
    }

    let root = current_root();
    let mut page = ptr & !0xFFF;
    while page < end {
        // SAFETY: Querying current task's active page table root for page presence & permissions.
        let pte_opt = unsafe { get_mapped_pte(root, page) };
        let pte = match pte_opt {
            Some(p) => p,
            None => {
                if !handle_demand_mmap_fault(root, page, writable) {
                    return false;
                }
                // SAFETY: Re-querying newly faulted-in demand page in current root.
                match unsafe { get_mapped_pte(root, page) } {
                    Some(p) => p,
                    None    => return false,
                }
            }
        };
        if pte & PTE_USER == 0 { return false; }
        if writable && !mmu::pte_is_writable(pte) { return false; }
        page += 0x1000;
    }
    true
}

/// حجز وربط صفحة كسولة (`PROT_LAZY`) عند أول وصول من فضاء المستخدم أو syscall
pub fn handle_demand_mmap_fault(root_phys: u64, fault_virt: u64, need_write: bool) -> bool {
    use crate::mm::vma::{PROT_EXEC, PROT_WRITE};

    let page_virt = fault_virt & !0xFFFu64;
    if !super::layout::is_valid_user_vma_range(page_virt, page_virt + PAGE_SIZE as u64) {
        return false;
    }
    let prot = match crate::sched::resolve_lazy_vma(root_phys, page_virt, need_write) {
        Some(p) => p,
        None    => return false,
    };

    // لا تستبدل صفحة مرسومة مسبقاً (حماية W^X)
    // SAFETY: Querying `root_phys` to confirm demand-fault address is currently unmapped.
    if unsafe { get_mapped_pte(root_phys, page_virt) }.is_some() {
        return false;
    }

    let phys = match super::alloc_frame() {
        Some(f) => f,
        None    => return false,
    };
    // SAFETY: `phys` is a freshly allocated exclusive 4KB physical frame reachable via DPM.
    unsafe { core::ptr::write_bytes(super::phys_to_virt_ptr(phys), 0, PAGE_SIZE); }

    let mut flags = PTE_USER;
    if prot & PROT_WRITE != 0 {
        flags |= PTE_WRITABLE;
    }
    if prot & PROT_EXEC == 0 {
        flags |= PTE_NO_EXEC;
    }

    // SAFETY: Mapping zeroed demand frame into validated `PROT_LAZY` VMA in `root_phys`.
    if unsafe { map_page_in(root_phys, page_virt, phys, flags) }.is_err() {
        // SAFETY: Mapping failed; `phys` was exclusively allocated and has no active PTEs.
        unsafe { super::dealloc_frame(phys); }
        return false;
    }
    // SAFETY: Flushes local TLB entry for newly populated demand page.
    unsafe { mmu::flush(page_virt); }
    true
}

/// إنشاء فضاء عناوين مستقل لعملية جديدة مع نافذة النواة المشتركة
pub unsafe fn create_user_address_space() -> Result<u64, &'static str> {
    mmu::allocate_user_root_shell(current_root())
}

/// تحرير فضاء عناوين مستخدم بالكامل مع حماية نطاقات النواة و MMIO و SHM و CoW
pub unsafe fn free_user_address_space(root_phys: u64) {
    mmu::free_user_root_shell(root_phys);
}

/// REQ-94: معالج Copy-on-Write — يُستدعى من page fault handler عند كتابة على صفحة CoW
pub unsafe fn handle_cow_fault(root_phys: u64, fault_virt: u64) -> bool {
    let pte = match get_mapped_pte(root_phys, fault_virt) {
        Some(p) => p,
        None    => return false,
    };

    if !mmu::pte_present(pte) { return false; }
    if pte & PTE_COW == 0     { return false; }

    let old_phys = mmu::pte_addr(pte);
    let refcount = super::frame_refcount(old_phys);

    if refcount <= 1 {
        let new_pte = mmu::pte_make_writable_flags(pte);
        mmu::update_pte_in(root_phys, fault_virt, new_pte);
        mmu::flush(fault_virt);
        crate::serial_log!("[cow] single-owner fast path virt={:#x} phys={:#x}\n",
            fault_virt, old_phys);
        return true;
    }

    let new_phys = match super::alloc_frame() {
        Some(p) => p,
        None    => {
            crate::serial_log!("[cow] OOM during CoW copy virt={:#x}\n", fault_virt);
            return false;
        }
    };

    let src = super::phys_to_virt_ptr(old_phys) as *const u8;
    let dst = super::phys_to_virt_ptr(new_phys) as *mut u8;
    core::ptr::copy_nonoverlapping(src, dst, 4096);

    super::frame_put(old_phys);

    let new_flags = mmu::pte_extract_flags(mmu::pte_make_writable_flags(pte));
    mmu::update_pte_in(root_phys, fault_virt, 0);
    let _ = map_page_in(root_phys, fault_virt & !0xFFF, new_phys, new_flags);

    mmu::flush(fault_virt);
    crate::serial_log!("[cow] copy: virt={:#x} old={:#x} → new={:#x}\n",
        fault_virt, old_phys, new_phys);

    true
}
