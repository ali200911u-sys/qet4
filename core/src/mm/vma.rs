// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! VMA — إدارة مناطق الذاكرة الافتراضية لتطبيقات المستخدم (`Vec<VmaRegion>`)
//!
//! يدعم فضاء مستخدم كامل حتى `128 GB` (`USER_SPACE_END`) مع:
//! - الدمج ثلاثي الاتجاه (`vma_insert`)
//! - التفكيك والقص الكامل (`vma_remove`)
//! - تعديل الصلاحيات وتجزئة المناطق (`vma_protect` لنداء `SYS_MPROTECT`)
//! - البحث عن عنوان حر بدون مصفوفات مكدس كبيرة (`O(1)` stack)

extern crate alloc;
use alloc::vec::Vec;

use crate::mm::layout::{
    USER_HEAP_BASE, USER_STACK_BASE, USER_EXT_BASE, USER_SPACE_END, is_valid_user_vma_range,
};
use crate::mm::PAGE_SIZE;

/// أعلام حماية الصفحة (PROT_*)
pub const PROT_READ:  u8 = 0b001;
pub const PROT_WRITE: u8 = 0b010;
pub const PROT_EXEC:  u8 = 0b100;
/// قناع أذونات الوصول الفعلي
pub const PROT_ACCESS_MASK: u8 = PROT_READ | PROT_WRITE | PROT_EXEC;

/// راية DMA-Pinned — تمنع `sys_munmap` من تحرير إطارات DMA النشطة
pub const PROT_DMA_PINNED: u8 = 0b1000;
/// منطقة إطارات initramfs مملوكة للبوتلودر (لا تُحرَّر عبر PMM عند الخروج)
pub const PROT_INITRD:     u8 = 0b1_0000;
/// حجز كسول (Demand Paging) — تُخصص الإطارات عند أول لمسة
pub const PROT_LAZY:       u8 = 0b10_0000;
/// منطقة ذاكرة مشتركة (SHM) — تُدار عبر `SYS_SHM_UNMAP` و`reap_aspace_shm` فقط
pub const PROT_SHM:        u8 = 0b100_0000;
/// منطقة مربوطة صراحة بإطارات `Untyped` (`SYS_ASPACE_MAP`) — لا تُحرّر عبر `Buddy`
pub const PROT_UNTYPED:    u8 = 0b1000_0000;

/// أقنعة الحماية التي تمنع الدمج أو الحذف عبر `sys_munmap`
const PROT_SPECIAL_MASK: u8 = PROT_DMA_PINNED | PROT_INITRD | PROT_SHM | PROT_UNTYPED;

/// الحد الأقصى لمناطق VMA لكل مجموعة عناوين عملية
pub const MAX_VMAS: usize = 1024;

/// منطقة ذاكرة افتراضية واحدة لعملية مستخدم
#[derive(Clone, Copy)]
pub struct VmaRegion {
    pub virt_start: u64,
    pub page_count: usize,
    pub prot:       u8,
}

impl VmaRegion {
    #[inline]
    pub fn end(&self) -> u64 {
        self.virt_start + (self.page_count * PAGE_SIZE) as u64
    }
}

/// جدول مناطق VMA الديناميكي الخاص بمجموعة عناوين واحدة
pub struct VmaTable(pub Vec<VmaRegion>);

impl VmaTable {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// يبحث عن عنوان افتراضي حر يسع `pages` صفحات بدءاً من `USER_HEAP_BASE` عبر كامل `128 GB`.
pub fn find_free_virt(vmas: &VmaTable, pages: usize) -> Option<u64> {
    find_free_virt_from(vmas, USER_HEAP_BASE, pages)
}

/// يبحث عن عنوان افتراضي حر يسع `pages` صفحات بدءاً من `min_addr` بتجاوز نافذة المكدسات والفجوة 3..4GB.
pub fn find_free_virt_from(
    vmas: &VmaTable,
    min_addr: u64,
    pages: usize,
) -> Option<u64> {
    if pages == 0 {
        return None;
    }
    let size = (pages as u64).checked_mul(PAGE_SIZE as u64)?;
    let mut candidate = min_addr.max(USER_HEAP_BASE);
    if (candidate & 0xFFF) != 0 {
        candidate = (candidate + 0xFFF) & !0xFFF;
    }

    loop {
        if candidate < USER_STACK_BASE && candidate.saturating_add(size) > USER_STACK_BASE {
            candidate = USER_EXT_BASE;
        } else if candidate >= USER_STACK_BASE && candidate < USER_EXT_BASE {
            candidate = USER_EXT_BASE;
        }

        let cand_end = candidate.checked_add(size)?;
        if cand_end > USER_SPACE_END {
            return None;
        }

        let mut bumped = false;
        for r in vmas.0.iter() {
            if !(cand_end <= r.virt_start || candidate >= r.end()) {
                candidate = r.end();
                bumped = true;
                break;
            }
        }
        if !bumped {
            return Some(candidate);
        }
    }
}

/// يتحقق أن `[addr, addr + pages*4KB)` يقع داخل نطاق VMA قانوني ولا يتداخل مع أي منطقة قائمة.
pub fn check_hint(vmas: &VmaTable, addr: u64, pages: usize) -> bool {
    if pages == 0 {
        return false;
    }
    let size = match (pages as u64).checked_mul(PAGE_SIZE as u64) {
        Some(s) => s,
        None    => return false,
    };
    let end = match addr.checked_add(size) {
        Some(e) => e,
        None    => return false,
    };
    if !is_valid_user_vma_range(addr, end) {
        return false;
    }
    for r in vmas.0.iter() {
        if !(end <= r.virt_start || addr >= r.end()) {
            return false;
        }
    }
    true
}

/// البحث عن VMA تحتوي العنوان الافتراضي `addr`
pub fn vma_find_containing(vmas: &VmaTable, addr: u64) -> Option<VmaRegion> {
    for r in vmas.0.iter() {
        if addr >= r.virt_start && addr < r.end() {
            return Some(*r);
        }
    }
    None
}

/// يُدرج `VmaRegion` مع دمج المناطق المتجاورة ذات نفس الصلاحيات (Coalescing)
pub fn vma_insert(vmas: &mut VmaTable, region: VmaRegion) -> bool {
    if region.page_count == 0 {
        return false;
    }

    if region.prot & PROT_SPECIAL_MASK == 0 {
        let mut merged_idx: Option<usize> = None;
        for (i, r) in vmas.0.iter_mut().enumerate() {
            if r.prot == region.prot {
                if r.end() == region.virt_start {
                    r.page_count += region.page_count;
                    merged_idx = Some(i);
                    break;
                }
                if region.end() == r.virt_start {
                    r.virt_start = region.virt_start;
                    r.page_count += region.page_count;
                    merged_idx = Some(i);
                    break;
                }
            }
        }
        if let Some(idx) = merged_idx {
            let cur = vmas.0[idx];
            let mut absorb_idx: Option<usize> = None;
            for (j, o) in vmas.0.iter().enumerate() {
                if j != idx && o.prot == cur.prot && (cur.end() == o.virt_start || o.end() == cur.virt_start) {
                    absorb_idx = Some(j);
                    break;
                }
            }
            if let Some(j) = absorb_idx {
                let o = vmas.0[j];
                vmas.0[idx].virt_start = cur.virt_start.min(o.virt_start);
                vmas.0[idx].page_count += o.page_count;
                vmas.0.swap_remove(j);
            }
            return true;
        }
    }

    if vmas.0.len() >= MAX_VMAS || vmas.0.try_reserve(1).is_err() {
        return false;
    }
    vmas.0.push(region);
    true
}

/// يُزيل نطاقاً افتراضياً كاملاً أو جزئياً عبر منطقة أو عدة مناطق `VMA` متجاورة أو مجزأة.
/// يرفض (يُعيد `0`) إذا تداخل النطاق مع أي منطقة محمية (`DMA_PINNED`/`INITRD`/`SHM`/`UNTYPED`).
/// يُعيد عدد الصفحات المُحرَّرة أو 0 عند الفشل أو عدم وجود تداخل.
pub fn vma_remove(vmas: &mut VmaTable, addr: u64, pages: usize) -> usize {
    if pages == 0 || (addr & 0xFFF) != 0 {
        return 0;
    }
    let rem_size = match (pages as u64).checked_mul(PAGE_SIZE as u64) {
        Some(s) => s,
        None    => return 0,
    };
    let rem_end = match addr.checked_add(rem_size) {
        Some(e) => e,
        None    => return 0,
    };

    let mut needs_split = false;
    let mut any_overlap = false;
    for r in vmas.0.iter() {
        let r_end = r.end();
        if r.virt_start < rem_end && r_end > addr {
            if r.prot & PROT_SPECIAL_MASK != 0 {
                return 0;
            }
            any_overlap = true;
            if addr > r.virt_start && rem_end < r_end {
                needs_split = true;
            }
        }
    }
    if !any_overlap {
        return 0;
    }
    if needs_split && (vmas.0.len() >= MAX_VMAS || vmas.0.try_reserve(1).is_err()) {
        return 0;
    }

    let mut removed_pages = 0usize;
    let mut i = 0usize;
    while i < vmas.0.len() {
        let r = vmas.0[i];
        let r_end = r.end();
        if r.virt_start >= rem_end || r_end <= addr {
            i += 1;
            continue;
        }

        let ov_start = r.virt_start.max(addr);
        let ov_end = r_end.min(rem_end);
        removed_pages += ((ov_end - ov_start) / PAGE_SIZE as u64) as usize;

        if r.virt_start >= addr && r_end <= rem_end {
            vmas.0.swap_remove(i);
            continue;
        } else if r.virt_start < addr && r_end > rem_end {
            let left_pages = ((addr - r.virt_start) / PAGE_SIZE as u64) as usize;
            let right_pages = ((r_end - rem_end) / PAGE_SIZE as u64) as usize;
            vmas.0[i].page_count = left_pages;
            vmas.0.push(VmaRegion {
                virt_start: rem_end,
                page_count: right_pages,
                prot: r.prot,
            });
        } else if r.virt_start < addr {
            vmas.0[i].page_count = ((addr - r.virt_start) / PAGE_SIZE as u64) as usize;
        } else {
            vmas.0[i].virt_start = rem_end;
            vmas.0[i].page_count = ((r_end - rem_end) / PAGE_SIZE as u64) as usize;
        }
        i += 1;
    }

    removed_pages
}

/// تحديث صلاحيات الوصول (`PROT_NONE`/`R`/`W`/`X`) لنطاق صفحات (يدعم المناطق المجزأة/المتجاورة).
/// يحفظ علامات `PROT_LAZY | PROT_UNTYPED` ويرفض الفجوات ومناطق `INITRD`/`DMA_PINNED`/`SHM`.
pub fn vma_protect(vmas: &mut VmaTable, addr: u64, pages: usize, new_access: u8) -> bool {
    if pages == 0 || (addr & 0xFFF) != 0 {
        return false;
    }
    let size = match (pages as u64).checked_mul(PAGE_SIZE as u64) {
        Some(s) => s,
        None    => return false,
    };
    let end = match addr.checked_add(size) {
        Some(e) => e,
        None    => return false,
    };

    let mut cursor = addr;
    let mut extra_needed = 0usize;
    while cursor < end {
        let mut step_end = None;
        for r in vmas.0.iter() {
            let r_end = r.end();
            if cursor >= r.virt_start && cursor < r_end {
                if r.prot & (PROT_DMA_PINNED | PROT_INITRD | PROT_SHM) != 0 {
                    return false;
                }
                let updated_prot = (new_access & PROT_ACCESS_MASK) | (r.prot & (PROT_LAZY | PROT_UNTYPED));
                if updated_prot != r.prot {
                    extra_needed += usize::from(r.virt_start < addr) + usize::from(r_end > end);
                }
                step_end = Some(r_end);
                break;
            }
        }
        match step_end {
            Some(next) if next > cursor => cursor = next,
            _ => return false,
        }
    }

    if vmas.0.len() + extra_needed > MAX_VMAS || vmas.0.try_reserve(extra_needed).is_err() {
        return false;
    }

    let orig_len = vmas.0.len();
    for i in 0..orig_len {
        let r = vmas.0[i];
        let r_end = r.end();
        if r.virt_start >= end || r_end <= addr {
            continue;
        }
        let updated_prot = (new_access & PROT_ACCESS_MASK) | (r.prot & (PROT_LAZY | PROT_UNTYPED));
        if updated_prot == r.prot {
            continue;
        }

        let ov_start = r.virt_start.max(addr);
        let ov_end = r_end.min(end);
        let ov_pages = ((ov_end - ov_start) / PAGE_SIZE as u64) as usize;
        let left_pages = ((ov_start - r.virt_start) / PAGE_SIZE as u64) as usize;
        let right_pages = ((r_end - ov_end) / PAGE_SIZE as u64) as usize;

        if left_pages == 0 && right_pages == 0 {
            vmas.0[i].prot = updated_prot;
        } else if left_pages == 0 {
            vmas.0[i] = VmaRegion { virt_start: ov_start, page_count: ov_pages, prot: updated_prot };
            vmas.0.push(VmaRegion { virt_start: ov_end, page_count: right_pages, prot: r.prot });
        } else if right_pages == 0 {
            vmas.0[i].page_count = left_pages;
            vmas.0.push(VmaRegion { virt_start: ov_start, page_count: ov_pages, prot: updated_prot });
        } else {
            vmas.0[i].page_count = left_pages;
            vmas.0.push(VmaRegion { virt_start: ov_start, page_count: ov_pages, prot: updated_prot });
            vmas.0.push(VmaRegion { virt_start: ov_end, page_count: right_pages, prot: r.prot });
        }
    }
    true
}

fn vma_remove_flagged(vmas: &mut VmaTable, addr: u64, pages: usize, flag: u8) -> bool {
    if let Some(i) = vmas
        .0
        .iter()
        .position(|r| (r.prot & flag != 0) && r.virt_start == addr && r.page_count == pages)
    {
        vmas.0.swap_remove(i);
        true
    } else {
        false
    }
}

/// إزالة منطقة `PROT_DMA_PINNED` كاملة عند استدعاء `SYS_DMA_FREE`
pub fn vma_remove_dma_pinned(vmas: &mut VmaTable, addr: u64, pages: usize) -> bool {
    vma_remove_flagged(vmas, addr, pages, PROT_DMA_PINNED)
}

/// إزالة منطقة `PROT_SHM` عند استدعاء `SYS_SHM_UNMAP`
pub fn vma_remove_shm(vmas: &mut VmaTable, addr: u64, pages: usize) -> bool {
    vma_remove_flagged(vmas, addr, pages, PROT_SHM)
}

/// إزالة صفحة `PROT_UNTYPED` (منطقة مربوطة عبر `SYS_ASPACE_MAP`) دون تحرير الإطار في PMM
pub fn vma_remove_untyped(vmas: &mut VmaTable, addr: u64, pages: usize) -> bool {
    vma_remove_flagged(vmas, addr, pages, PROT_UNTYPED)
}
