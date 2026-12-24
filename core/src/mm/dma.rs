// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.


/// # Req #29: User-Space Kernel-Bypass DMA — Page Pinning
///
/// يوفر آلية لتثبيت صفحات ذاكرة المستخدم في الذاكرة الفيزيائية
/// لمنع إعادة استخدامها أثناء عمليات DMA النواة.
/// المرجع: Linux get_user_pages() & io_uring Fixed Buffers.

use core::sync::atomic::{AtomicU64, Ordering};

// ── ثوابت ───────────────────────────────────────────────────────────────────

/// الحد الأقصى للصفحات المثبتة في وقت واحد
pub const MAX_PINNED_PAGES: usize = 1024;

// ── هيكل سجل التثبيت ────────────────────────────────────────────────────────

#[derive(Copy, Clone)]
struct PinnedPage {
    phys_addr:  u64,
    owner_slot: usize,
    pinned:     bool,
}

impl PinnedPage {
    const fn empty() -> Self {
        PinnedPage { phys_addr: 0, owner_slot: usize::MAX, pinned: false }
    }
}

// ── جدول الصفحات المثبتة ─────────────────────────────────────────────────────

static PIN_TABLE: crate::sync::SpinlockIrq<[PinnedPage; MAX_PINNED_PAGES]> =
    crate::sync::SpinlockIrq::new([PinnedPage::empty(); MAX_PINNED_PAGES]);
static PIN_COUNT: AtomicU64 = AtomicU64::new(0);

// ── واجهة تثبيت الصفحات ──────────────────────────────────────────────────────

/// تثبيت مدى من الصفحات الفيزيائية في الذاكرة
pub fn pin_user_physical_pages(paddr: u64, count: usize) -> Result<(), &'static str> {
    if paddr & 0xFFF != 0 {
        return Err("pin: address not page-aligned");
    }
    if count == 0 {
        return Ok(());
    }
    if count > MAX_PINNED_PAGES {
        return Err("pin: count exceeds table capacity");
    }

    let total_bytes = (count as u64).checked_mul(4096).ok_or("pin: size overflow")?;
    let end_paddr = paddr.checked_add(total_bytes).ok_or("pin: address overflow")?;
    if paddr < qet4_abi::layout::KERNEL_AREA_END || crate::platform::is_protected_mmio(paddr, end_paddr) {
        return Err("pin: kernel or protected physical range rejected");
    }
    for i in 0..count {
        let page_paddr = paddr + (i as u64) * 4096;
        if !crate::mm::frame_meta::is_frame_allocated(page_paddr) {
            return Err("pin: frame is not dynamically allocated user RAM");
        }
    }

    let owner_slot = crate::sched::current_slot();
    {
        let mut table = PIN_TABLE.lock();
        let cur = PIN_COUNT.load(Ordering::Relaxed) as usize;
        if cur + count > MAX_PINNED_PAGES {
            serial_log!("[dma] pin_pages: table full (count={}, max={})\n", cur + count, MAX_PINNED_PAGES);
            return Err("pin: too many pinned pages");
        }
        let free_slots = table.iter().filter(|e| !e.pinned).count();
        if free_slots < count {
            return Err("pin: insufficient free pin slots");
        }
        let mut registered = 0usize;
        for slot in table.iter_mut() {
            if !slot.pinned {
                slot.phys_addr  = paddr + (registered as u64) * 4096;
                slot.owner_slot = owner_slot;
                slot.pinned     = true;
                registered += 1;
                if registered == count {
                    break;
                }
            }
        }
        PIN_COUNT.fetch_add(registered as u64, Ordering::Relaxed);
    }

    // [4] توحيد مع frame_meta: وسم كل صفحة مثبتة بـ FRAME_FLAG_PINNED في البيانات الوصفية
    for i in 0..count {
        let page_paddr = paddr + (i as u64) * 4096;
        crate::mm::frame_meta::frame_get_typed(page_paddr, crate::mm::frame_meta::FRAME_FLAG_PINNED);
    }

    serial_log!("[dma] pinned {} pages @ paddr={:#x} (slot={})\n", count, paddr, owner_slot);
    Ok(())
}

/// فك تثبيت مدى من الصفحات الفيزيائية بدون تحريرها (يتم فك التثبيت للخانات المسجلة فقط)
pub fn unpin_user_physical_pages(paddr: u64, count: usize) {
    if count == 0 { return; }

    let base_aligned = paddr & !0xFFF;
    let end_aligned = base_aligned.saturating_add((count as u64).saturating_mul(4096));
    let mut total_freed = 0usize;

    loop {
        let mut batch = [0u64; 64];
        let mut n = 0usize;
        {
            let mut table = PIN_TABLE.lock();
            for entry in table.iter_mut() {
                if entry.pinned && entry.phys_addr >= base_aligned && entry.phys_addr < end_aligned {
                    batch[n] = entry.phys_addr;
                    n += 1;
                    *entry = PinnedPage::empty();
                    if n == batch.len() {
                        break;
                    }
                }
            }
            if n > 0 {
                PIN_COUNT.fetch_sub(n as u64, Ordering::Relaxed);
            }
        }
        if n == 0 {
            break;
        }
        total_freed += n;
        for &phys in &batch[..n] {
            crate::platform::iommu_unmap_dma(phys, 1);
            crate::mm::frame_meta::frame_unpin(phys);
        }
    }

    if total_freed > 0 {
        serial_log!("[dma] unpinned {} pages @ paddr={:#x}\n", total_freed, base_aligned);
    }
}

/// تنظيف كل صفحات DMA المثبتة المملوكة لمهمة عند موتها (قبل free_all_vmas)
pub fn unpin_task_pages(task_slot: usize) {
    let mut total_freed = 0usize;
    loop {
        let mut batch = [0u64; 64];
        let mut n = 0usize;
        {
            let mut table = PIN_TABLE.lock();
            for entry in table.iter_mut() {
                if entry.pinned && entry.owner_slot == task_slot {
                    batch[n] = entry.phys_addr;
                    n += 1;
                    *entry = PinnedPage::empty();
                    if n == batch.len() {
                        break;
                    }
                }
            }
            if n > 0 {
                PIN_COUNT.fetch_sub(n as u64, Ordering::Relaxed);
            }
        }
        if n == 0 {
            break;
        }
        total_freed += n;
        for &phys in &batch[..n] {
            crate::platform::iommu_unmap_dma(phys, 1);
            crate::mm::frame_meta::frame_unpin(phys);
        }
    }

    if total_freed > 0 {
        serial_log!("[dma] reap unpinned {} pages for slot={}\n", total_freed, task_slot);
    }
}

