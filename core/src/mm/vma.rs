// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! VMA — Virtual Memory Areas لتطبيقات المستخدم (⑮)
//!
//! كل عملية تملك مصفوفة ثابتة [Option<VmaRegion>; 32] — Zero Kernel Heap.
//! الملف يُوفّر: البحث عن عنوان حر، الإدراج، الحذف.

use crate::mm::layout::{USER_HEAP_BASE, USER_STACK_BASE};
use crate::mm::PAGE_SIZE;

/// أعلام حماية الصفحة (PROT_*)
pub const PROT_READ:  u8 = 0b001;
pub const PROT_WRITE: u8 = 0b010;
pub const PROT_EXEC:  u8 = 0b100;
/// P149-fix: راية DMA-Pinned — تمنع sys_munmap من تحرير إطارات DMA النشطة
/// يجب استخدام sys_dma_free (مستقبلاً) لتحريرها بشكل صريح بعد إيقاف العتاد.
/// أي VMA بهذه الراية تُرفض من vma_remove وترجع 0 (EINVAL في munmap).
pub const PROT_DMA_PINNED: u8 = 0b1000;

/// منطقة ذاكرة افتراضية واحدة لعملية مستخدم
#[derive(Clone, Copy)]
pub struct VmaRegion {
    /// عنوان البداية (محاذٍ لـ PAGE_SIZE)
    pub virt_start:  u64,
    /// عدد الصفحات
    pub page_count:  usize,
    /// أعلام الحماية (PROT_*)
    pub prot:        u8,
}

impl VmaRegion {
    #[inline]
    pub fn end(&self) -> u64 {
        self.virt_start + (self.page_count * PAGE_SIZE) as u64
    }
}

/// أقصى عدد VMAs لكل عملية
pub const MAX_VMAS: usize = 32;

/// يبحث عن عنوان افتراضي حر يسع `pages` صفحات.
/// يبدأ من USER_HEAP_BASE ويتخطى VMAs الموجودة.
/// يُعيد None إذا لا مساحة كافية.
pub fn find_free_virt(vmas: &[Option<VmaRegion>; MAX_VMAS], pages: usize) -> Option<u64> {
    let size = (pages * PAGE_SIZE) as u64;
    let mut candidate = USER_HEAP_BASE;

    // نجمع VMAs الموجودة ونرتّبها حسب البداية
    let mut sorted: [Option<(u64, u64)>; MAX_VMAS] = [None; MAX_VMAS];
    let mut count = 0usize;
    for v in vmas.iter() {
        if let Some(r) = v {
            sorted[count] = Some((r.virt_start, r.end()));
            count += 1;
        }
    }
    // ترتيب فقاعي بسيط (32 عنصر فقط)
    for i in 0..count {
        for j in i+1..count {
            if let (Some(a), Some(b)) = (sorted[i], sorted[j]) {
                if a.0 > b.0 { sorted.swap(i, j); }
            }
        }
    }

    // البحث في الفجوات
    for i in 0..count {
        if let Some((start, end)) = sorted[i] {
            if candidate + size <= start {
                return Some(candidate); // فجوة كافية قبل هذه الـ VMA
            }
            if end > candidate { candidate = end; }
        }
    }

    // تحقق من الفجوة بعد آخر VMA
    if candidate + size <= USER_STACK_BASE {
        Some(candidate)
    } else {
        None // لا مساحة
    }
}

/// يتحقق أن [addr, addr+size) داخل [USER_HEAP_BASE, USER_STACK_BASE) ولا يتداخل مع VMA موجودة.
pub fn check_hint(
    vmas: &[Option<VmaRegion>; MAX_VMAS],
    addr: u64,
    pages: usize,
) -> bool {
    // P111-fix: checked_add لمنع Integer Overflow Wrap-around عند العناوين العليا.
    // مهاجم يمرر addr=0xFFFF_FFFF_FFFF_0000 + pages=17 → بدون checked_add يلتف إلى 0x1000
    // ويتجاوز فحوصات الحدود ويصل لـ PML4[511] (kernel higher half).
    let size = (pages * PAGE_SIZE) as u64;
    let end = match addr.checked_add(size) {
        Some(e) => e,
        None    => return false, // overflow → رفض فوري
    };
    if addr < USER_HEAP_BASE || end > USER_STACK_BASE { return false; }
    for v in vmas.iter() {
        if let Some(r) = v {
            // تداخل: not (end <= r.start || addr >= r.end)
            if !(end <= r.virt_start || addr >= r.end()) {
                return false;
            }
        }
    }
    true
}

/// يُدرج VmaRegion في أول slot فارغ.
/// يُعيد false إذا المصفوفة ممتلئة.
pub fn vma_insert(vmas: &mut [Option<VmaRegion>; MAX_VMAS], region: VmaRegion) -> bool {
    for slot in vmas.iter_mut() {
        if slot.is_none() {
            *slot = Some(region);
            return true;
        }
    }
    false
}

/// يُزيل VMA بالعنوان المحدد (Whole أو Tail unmap).
/// يُعيد عدد الصفحات المُحرَّرة أو 0 عند الفشل.
/// P149-fix: رفض إزالة VMAs ذات راية PROT_DMA_PINNED — محمية من sys_munmap العشوائي.
/// يمنع Hardware DMA Use-After-Free: متحكم العتاد قد يكتب في إطارات محررة بالـ PMM.
pub fn vma_remove(
    vmas: &mut [Option<VmaRegion>; MAX_VMAS],
    addr: u64,
    pages: usize,
) -> usize {
    for slot in vmas.iter_mut() {
        if let Some(r) = slot {
            // Whole unmap
            if r.virt_start == addr && r.page_count == pages {
                // P149-fix: منع تحرير DMA-Pinned VMAs عبر sys_munmap العادي
                if r.prot & PROT_DMA_PINNED != 0 { return 0; } // EINVAL — استخدم sys_dma_free
                let freed = r.page_count;
                *slot = None;
                return freed;
            }
            // Tail unmap: نُقصّر الـ VMA من الطرف الأمامي
            if addr == r.virt_start && pages < r.page_count {
                if r.prot & PROT_DMA_PINNED != 0 { return 0; } // EINVAL
                let freed = pages;
                r.virt_start += (pages * PAGE_SIZE) as u64;
                r.page_count -= pages;
                return freed;
            }
        }
    }
    0 // Partial/Split unmap → يُعيد 0 (EINVAL في syscall)
}
