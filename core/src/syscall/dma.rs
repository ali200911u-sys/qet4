// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! syscall/dma.rs — SYS_DMA_ALLOC (⑰ NVMe)
//!
//! يُخصص ذاكرة DMA: متصلة فيزيائياً، مرئية للمستخدم والـ hardware.
//!
//! SYS_DMA_ALLOC = 28:
//!   sys_dma_alloc(page_count: u64, out_phys_ptr: u64) → virt_addr | u64::MAX
//!
//! الضمانات:
//!   - out_phys_ptr يقع في [USER_CODE_BASE, USER_SPACE_END) — منع كتابة على النواة
//!   - المستدعي يملك CapType::DeviceMap — أو pid ≤ 8 (خدمات النظام الأولى)
//!   - page_count > 0 وإلا EINVAL، max 64 صفحة
//!   - التخصيص متصل فيزيائياً (PMM::alloc_contiguous)
//!   - الصفحات تُعيَّن كـ (PTE_USER | PTE_WRITABLE | PTE_PCD | PTE_NO_EXEC)

use crate::mm::{self, vmm::{map_page_in, PTE_WRITABLE, PTE_USER, PTE_PCD, PTE_NO_EXEC}, PAGE_SIZE};
use crate::mm::layout::{USER_HEAP_BASE, USER_SPACE_END};
use crate::mm::vma::{VmaRegion, find_free_virt, vma_insert, PROT_READ, PROT_WRITE, PROT_DMA_PINNED};
use crate::sched;
use crate::cap::{CapType, CAP_WRITE};

/// sys_dma_alloc(page_count: u64, out_phys_ptr: u64) → virt_addr | u64::MAX
///
/// `out_phys_ptr` عنوان افتراضي في فضاء المستخدم — النواة تكتب فيه العنوان الفيزيائي.
pub fn sys_dma_alloc(page_count: u64, out_phys_ptr: u64) -> u64 {
    // 1. فحص page_count
    if page_count == 0 || page_count > 64 { return u64::MAX; } // max 256KB

    // 2. P20-fix: فحص out_phys_ptr — محاذاة 8 بايت + صلاحية كتابة عبر جداول الصفحات
    // فحص المحاذاة أولاً (قبل أي وصول للجداول) — مؤشر غير محاذٍ = #AC في Ring 0
    if out_phys_ptr % 8 != 0 { return u64::MAX; } // EINVAL — غير محاذٍ
    // فحص الصفحة والكتابة عبر validate_user_buffer مع writable=true
    if !crate::mm::vmm::validate_user_buffer(out_phys_ptr, core::mem::size_of::<u64>(), true) {
        return u64::MAX; // EFAULT
    }

    let slot = sched::current_slot();

    // 3. P20-fix: فحص صلاحية DeviceMap — الـ Capability الصريح إلزامي، لا استثناءات بـ PID
    // t.pid <= 8 أُزيل لأنه يكسر مبدأ الصلاحيات الأقل (Least Privilege)
    let allowed = unsafe { sched::check_cap(slot, CapType::DeviceMap, CAP_WRITE) };
    if !allowed { return u64::MAX; }

    let pages = page_count as usize;

    // 4. تخصيص ذاكرة فيزيائية متصلة
    let phys_addr = match mm::alloc_contiguous(pages) {
        Some(p) => p,
        None => return u64::MAX,
    };

    // 5. اختيار عنوان افتراضي حر في منطقة DMA (فوق heap بـ 16MB)
    let virt_base = unsafe {
        let tasks = sched::tasks_ptr();
        if let Some(t) = &(*tasks)[slot] {
            // P46-fix: إلغاء Fallback الأعمى — نعتمد على find_free_virt حصراً
            // dma_base الثابت (USER_HEAP_BASE+16MB) كان يُستخدم دون فحص هل محجوز مسبقاً
            // مما يُسبب تصادم العناوين عند حجز DMA ثانٍ وسحق الحجز الأول
            match find_free_virt(&t.vma, pages) {
                Some(v) if v >= USER_HEAP_BASE + 0x0100_0000 => v,
                _ => {
                    // P46-fix: لا عنوان حر → تحرير فيزيائي وإرجاع ENOMEM صريح
                    mm::dealloc_contiguous(phys_addr, pages);
                    return u64::MAX;
                }
            }
        } else {
            mm::dealloc_contiguous(phys_addr, pages);
            return u64::MAX;
        }
    };

    // 6. تعيين الصفحات في جدول صفحات العملية
    let flags = PTE_WRITABLE | PTE_USER | PTE_PCD | PTE_NO_EXEC;
    let cr3 = unsafe {
        let tasks = sched::tasks_ptr();
        if let Some(t) = &(*tasks)[slot] { t.aspace_root } else {
            mm::dealloc_contiguous(phys_addr, pages);
            return u64::MAX;
        }
    };

    unsafe {
        for i in 0..pages {
            let phys = phys_addr + (i * PAGE_SIZE) as u64;
            let virt = virt_base + (i * PAGE_SIZE) as u64;
            if map_page_in(cr3, virt, phys, flags).is_err() {
                // P46-fix: تراجع كامل — فك ربط الصفحات المُربوطة بالفعل (0..i) قبل التحرير الفيزيائي
                // بدون هذا: تبقى الصفحات 0..i-1 مربوطة افتراضياً لصفحات فيزيائية محررة (Dangling Mappings)
                for j in 0..i {
                    let v = virt_base + (j * PAGE_SIZE) as u64;
                    crate::mm::vmm::unmap_page_in(cr3, v);
                }
                mm::dealloc_contiguous(phys_addr, pages);
                return u64::MAX;
            }
        }
    }

    // 7. تسجيل VMA — P46-fix: نفحص نجاح vma_insert ونتراجع إذا فشل
    unsafe {
        let tasks = sched::tasks_ptr();
        if let Some(t) = &mut (*tasks)[slot] {
            let inserted = vma_insert(&mut t.vma, VmaRegion {
                virt_start: virt_base,
                page_count: pages,
                // P149-fix: PROT_DMA_PINNED يمنع sys_munmap من تحرير إطارات DMA النشطة
                // يحمي من Hardware DMA Use-After-Free: متحكم العتاد قد يكتب في إطارات محررة
                prot: PROT_READ | PROT_WRITE | PROT_DMA_PINNED,
            });
            if !inserted {
                // مصفوفة VMA ممتلئة — تراجع كامل: فك الربط الافتراضي + تحرير فيزيائي
                for i in 0..pages {
                    let virt = virt_base + (i * PAGE_SIZE) as u64;
                    crate::mm::vmm::unmap_page_in(t.aspace_root, virt);
                }
                mm::dealloc_contiguous(phys_addr, pages);
                return u64::MAX;
            }
        }
    }

    // 8. كتابة العنوان الفيزيائي في out_phys_ptr
    unsafe {
        core::ptr::write_volatile(out_phys_ptr as *mut u64, phys_addr);
    }

    virt_base
}
