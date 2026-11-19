// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
//! sys_mmap / sys_munmap — ذاكرة ديناميكية لتطبيقات المستخدم (⑮)
//!
//! SYS_MMAP   = 26: sys_mmap(addr_hint, size, prot_flags) → virt_addr | u64::MAX
//! SYS_MUNMAP = 27: sys_munmap(addr, size)                → 0          | u64::MAX

use crate::mm::{
    self,
    layout::{USER_HEAP_BASE, USER_STACK_BASE},
    vmm::{self, map_page_in, PTE_USER, PTE_WRITABLE, PTE_NO_EXEC},
    PAGE_SIZE, alloc_frame, dealloc_frame,
};
use crate::mm::vma::{
    VmaRegion, MAX_VMAS,
    PROT_EXEC, PROT_WRITE,
    check_hint, find_free_virt, vma_insert, vma_remove,
};

// ── sys_mmap ─────────────────────────────────────────────────────────────────

/// حجز منطقة ذاكرة ديناميكية لعملية المستخدم.
///
/// # الأمان
/// - size == 0          → EINVAL (u64::MAX)
/// - addr_hint != 0     → يجب أن يقع [addr, addr+size) في [USER_HEAP_BASE, USER_STACK_BASE)
/// - Rollback إلزامي   → عند OOM يُحرر الإطارات المُحجوزة جزئياً
/// الحد الأقصى لعدد الصفحات في تخصيص واحد عبر sys_mmap (256 × 4KB = 1MB)
/// الطلبات التي تتجاوز هذا الحد تُرفض صراحةً بـ EINVAL بدلاً من البتر الصامت
const MAX_MMAP_PAGES: usize = 256;

pub fn sys_mmap(addr_hint: u64, size: u64, prot: u64) -> u64 {
    if size == 0 { return u64::MAX; }

    // ① محاذاة الحجم لأعلى مضاعف PAGE_SIZE
    let pages = ((size + PAGE_SIZE as u64 - 1) / PAGE_SIZE as u64) as usize;
    let prot = prot as u8;

    // ② تحديد pte_flags من PROT bits
    let mut pte_flags = PTE_USER | PTE_NO_EXEC; // افتراضي: قراءة + NX
    if prot & PROT_WRITE != 0 { pte_flags |= PTE_WRITABLE; }
    if prot & PROT_EXEC  != 0 { pte_flags &= !PTE_NO_EXEC; } // EXEC → ارفع NX

    unsafe {
        let slot  = crate::sched::current_slot();
        let tasks = crate::sched::tasks_ptr();
        let task  = match &mut (*tasks)[slot] {
            Some(t) => t,
            None    => return u64::MAX,
        };

        // ③ تحديد العنوان الافتراضي
        let virt_base = if addr_hint != 0 {
            let hint = addr_hint & !0xFFF;
            if !check_hint(&task.vma, hint, pages) { return u64::MAX; } // EINVAL/EADDRINUSE
            hint
        } else {
            match find_free_virt(&task.vma, pages) {
                Some(v) => v,
                None    => return u64::MAX, // ENOMEM
            }
        };

        // ④ فحص نهائي للحدود
        // P111-fix: checked_add لمنع Integer Overflow — مهاجم يمرر virt_base قريباً من u64::MAX
        // يلتف الجمع العادي إلى قيمة صغيرة تتجاوز الفحص وتسمح بالكتابة في PML4[511] (kernel space)
        let virt_end = match virt_base.checked_add((pages * PAGE_SIZE) as u64) {
            Some(e) => e,
            None    => return u64::MAX, // overflow → رفض فوري
        };
        if virt_base < USER_HEAP_BASE || virt_end > USER_STACK_BASE { return u64::MAX; }

        // ⑤ حجز الإطارات مع Rollback
        // رفض صريح إذا تجاوز الحجم الحد الأقصى — بدلاً من البتر الصامت الذي يُعيد نجاحاً كاذباً
        if pages > MAX_MMAP_PAGES { return u64::MAX; } // EINVAL
        let cr3 = task.aspace_root;
        let mut allocated = [0u64; MAX_MMAP_PAGES];

        for i in 0..pages {
            let frame = match alloc_frame() {
                Some(f) => f,
                None => {
                    // فك ربط الصفحات المُربطة بالفعل (0..i) قبل تحرير إطاراتها
                    for j in 0..i {
                        vmm::unmap_page_in(cr3, virt_base + (j * PAGE_SIZE) as u64);
                        dealloc_frame(allocated[j]);
                    }
                    return u64::MAX; // OOM
                }
            };
            // P63-fix: تصفير الإطار الفيزيائي فور تخصيصه قبل تسليمه للمستخدم.
            // يمنع تسريب بيانات العمليات السابقة (passwords, keys, IPC messages)
            // عبر صفحات مُعاد استخدامها. الإطار identity-mapped → عنوانه الفيزيائي = الافتراضي.
            core::ptr::write_bytes(frame as *mut u8, 0, PAGE_SIZE);
            allocated[i] = frame;
            let v = virt_base + (i * PAGE_SIZE) as u64;
            if map_page_in(cr3, v, frame, pte_flags).is_err() {
                // فك ربط الصفحات المُربطة بالفعل (0..i) قبل تحرير الإطارات
                for j in 0..i {
                    vmm::unmap_page_in(cr3, virt_base + (j * PAGE_SIZE) as u64);
                }
                // تحرير جميع الإطارات المُخصصة (0..=i شامل إطار الصفحة الحالية غير المُربطة)
                for j in 0..=i { dealloc_frame(allocated[j]); }
                return u64::MAX;
            }
        }

        // ⑥ تسجيل الـ VMA
        let region = VmaRegion { virt_start: virt_base, page_count: pages, prot };
        if !vma_insert(&mut task.vma, region) {
            // vma[] ممتلئة — Rollback: فك ربط جميع الصفحات من CR3 قبل تحرير إطاراتها
            for j in 0..pages {
                vmm::unmap_page_in(cr3, virt_base + (j * PAGE_SIZE) as u64);
                dealloc_frame(allocated[j]);
            }
            return u64::MAX;
        }

        virt_base
    }
}

// ── sys_munmap ────────────────────────────────────────────────────────────────

/// تحرير منطقة ذاكرة سبق حجزها بـ sys_mmap.
///
/// يدعم: Whole unmap أو Tail unmap فقط.
/// Partial/Split → يُعيد u64::MAX (EINVAL).
pub fn sys_munmap(addr: u64, size: u64) -> u64 {
    if size == 0 || addr == 0 { return u64::MAX; }

    let addr  = addr & !0xFFF;
    let pages = ((size + PAGE_SIZE as u64 - 1) / PAGE_SIZE as u64) as usize;

    unsafe {
        let slot  = crate::sched::current_slot();
        let tasks = crate::sched::tasks_ptr();
        let task  = match &mut (*tasks)[slot] {
            Some(t) => t,
            None    => return u64::MAX,
        };

        let freed = vma_remove(&mut task.vma, addr, pages);
        if freed == 0 { return u64::MAX; }

        // ③ إصلاح تسريب الذاكرة: virt_to_phys لكل صفحة ثم dealloc_frame
        let cr3 = task.aspace_root;
        for i in 0..pages {
            let virt = addr + (i * PAGE_SIZE) as u64;
            if let Some(phys) = vmm::virt_to_phys(cr3, virt) {
                vmm::unmap_page_in(cr3, virt); // إزالة الربط من جدول الصفحات
                mm::dealloc_frame(phys);        // تحرير الإطار الفيزيائي
            }
        }
    }

    0
}

// ── تحرير VMAs عند موت العملية (يُستدعى من reap_dead_task) ──────────────────

/// يُحرر كل VMAs عملية ميتة — يُستدعى من sched::reap_dead_task
pub unsafe fn free_all_vmas(vmas: &mut [Option<VmaRegion>; MAX_VMAS], cr3: u64) {
    for slot in vmas.iter_mut() {
        if let Some(region) = slot.take() {
            // ③ إصلاح تسريب الذاكرة: تحرير كل إطار فيزيائي
            for i in 0..region.page_count {
                let virt = region.virt_start + (i * PAGE_SIZE) as u64;
                if let Some(phys) = vmm::virt_to_phys(cr3, virt) {
                    vmm::unmap_page_in(cr3, virt);
                    mm::dealloc_frame(phys);
                }
            }
        }
    }
}
