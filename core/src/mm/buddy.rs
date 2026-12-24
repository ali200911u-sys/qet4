// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.


/// # Req #32: High-Speed O(1) Buddy Allocator for Physical Memory
///
/// طبقة Buddy فوق PMM الحالي — تنظم الإطارات في 11 قائمة حرة
/// بأحجام قوى العدد 2 من 4KB (Order 0) حتى 4MB (Order 10).
///
/// التخصيص والتحرير في O(1) مع دمج تلقائي لمنع التجزئة.
/// المرجع: Linux Buddy Allocator (mm/page_alloc.c)

// ── ثوابت ───────────────────────────────────────────────────────────────────

/// أقصى رتبة: Order 10 = 4MB = 1024 صفحة
pub const MAX_ORDER: usize = 11; // Orders 0..=10

/// حجم الصفحة الأساسية
const PAGE_SIZE: u64 = 4096;

// Req #57: حذف IDENTITY_MAP_LIMIT — Buddy يستقبل الآن كامل الذاكرة الفيزيائية

// ── هيكل كتلة حرة ───────────────────────────────────────────────────────────

/// عقدة في القائمة الحرة — تُخزَّن مباشرةً داخل الإطار الفيزيائي
/// Safety: يجب ألا تُكتب هذه الذاكرة حتى تحريرها
#[repr(C)]
pub struct FreeBlock {
    /// المؤشر للكتلة التالية في نفس القائمة (None = آخر عقدة)
    pub next: Option<*mut FreeBlock>,
    /// الرتبة الحالية لهذه الكتلة (للتحقق عند الدمج)
    pub order: usize,
}

// ── مخصص الرفيق ─────────────────────────────────────────────────────────────

/// مخصص Buddy — قوائم حرة لكل رتبة
pub struct BuddyAllocator {
    /// رؤوس القوائم الحرة لكل Order
    pub free_lists: [Option<*mut FreeBlock>; MAX_ORDER],
    /// عدد الصفحات الحرة الكلي
    pub total_free_pages: usize,
}

// Safety: النواة أحادية المدخل إلى هذه البنية (محمية بقفل دوار في alloc/free)
unsafe impl Send for BuddyAllocator {}
unsafe impl Sync for BuddyAllocator {}

impl BuddyAllocator {
    pub const fn new() -> Self {
        BuddyAllocator {
            free_lists: [None; MAX_ORDER],
            total_free_pages: 0,
        }
    }

    /// إضافة نطاق فيزيائي حر للمخصص (يُستدعى أثناء التهيئة)
    pub unsafe fn add_range(&mut self, base: u64, end: u64) {
        let mut addr = (base + PAGE_SIZE - 1) & !(PAGE_SIZE - 1); // محاذاة صاعدة
        let end_aligned = end & !(PAGE_SIZE - 1);

        while addr < end_aligned {
            // Req #57: لا قيد على العنوان — Buddy يقبل كامل الذاكرة الفيزيائية
            // الوصول عبر phys_to_virt(paddr) لا عبر cast مباشر
            let remaining_pages = (end_aligned - addr) / PAGE_SIZE;
            let align_order = if addr == 0 { MAX_ORDER }
                              else { (addr.trailing_zeros() as usize).saturating_sub(12).min(MAX_ORDER - 1) };
            let size_order = {
                let mut o = MAX_ORDER - 1;
                while o > 0 && (1usize << o) > remaining_pages as usize { o -= 1; }
                o
            };
            let order = align_order.min(size_order).min(MAX_ORDER - 1);

            self.push_block(addr, order);
            self.total_free_pages += 1 << order;
            addr += PAGE_SIZE * (1u64 << order);
        }
    }

    /// إضافة نطاق بعد استثناء شريحة محددة من الإطارات المحجوزة
    unsafe fn add_range_excluding(&mut self, start: u64, end: u64, excludes: &[(u64, u64)]) {
        // نمشي بتكرار بسيط خالٍ من التخصيص عبر تقطيع النطاق عند كل تقاطع
        let mut cursor = start;
        while cursor < end {
            let mut next_block_end = end;
            let mut skipped = false;
            for &(ex_s, ex_e) in excludes {
                if ex_e <= ex_s { continue; }
                if cursor >= ex_s && cursor < ex_e {
                    cursor = (ex_e + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
                    skipped = true;
                    break;
                }
                if ex_s > cursor && ex_s < next_block_end {
                    next_block_end = ex_s & !(PAGE_SIZE - 1);
                }
            }
            if skipped { continue; }
            if next_block_end > cursor {
                self.add_range(cursor, next_block_end);
            }
            cursor = next_block_end;
        }
    }

    /// تخصيص كتلة ذات رتبة `order` — O(log N) أسوأ حالة، O(1) عملياً
    ///
    /// Req #87: القوائم الحرة تحتفظ بمؤشرات DPM (افتراضية).
    /// العنوان الفيزيائي = block_ptr (virt) − KERNEL_DPM_BASE.
    pub unsafe fn alloc_pages_order(&mut self, order: usize) -> Option<u64> {
        if order >= MAX_ORDER { return None; }

        // ابحث عن أدنى رتبة فيها كتلة حرة بدءاً من `order`
        for current_order in order..MAX_ORDER {
            if self.free_lists[current_order].is_some() {
                let block_ptr = self.free_lists[current_order].take().unwrap();
                self.free_lists[current_order] = (*block_ptr).next;

                // Req #87: استخلاص العنوان الفيزيائي من مؤشر DPM
                let paddr = (block_ptr as u64)
                    .wrapping_sub(crate::mm::layout::KERNEL_DPM_BASE);

                // تقسيم الكتل الفائضة حتى الرتبة المطلوبة (Splitting)
                let split_paddr = paddr;
                for split_order in (order..current_order).rev() {
                    // النصف الثاني = الرفيق — أعده للقائمة الأدنى
                    let buddy_paddr = split_paddr + (PAGE_SIZE << split_order);
                    self.push_block(buddy_paddr, split_order);
                }

                self.total_free_pages -= 1 << order;
                return Some(paddr);
            }
        }
        None
    }

    /// تحرير كتلة ودمجها مع رفيقها إن أمكن (Coalescing) — O(log N)
    pub unsafe fn free_pages_order(&mut self, mut paddr: u64, mut order: usize) {
        let orig_pages = 1usize << order;
        // دمج تصاعدي: ابحث عن الرفيق وادمج
        while order < MAX_ORDER - 1 {
            let buddy_paddr = paddr ^ (PAGE_SIZE << order);

            // هل الرفيق حر وبنفس الرتبة؟
            if self.find_and_remove_buddy(buddy_paddr, order).is_some() {
                // دمج: الكتلة الجديدة تبدأ من الأدنى بين الاثنين
                paddr = paddr.min(buddy_paddr);
                order += 1;
                // تابع البحث عن رفيق أعلى
            } else {
                break;
            }
        }

        self.push_block(paddr, order);
        // الرفيق المُدمَج كان محسوباً مسبقاً في total_free_pages؛ نُضيف حجم الكتلة المحررة الآن فقط.
        self.total_free_pages += orig_pages;
    }

    /// إيجاد الرفيق في القائمة وحذفه — O(قائمة صغيرة)
    ///
    /// Req #87: القوائم تحتفظ بمؤشرات DPM — نحوّل buddy_paddr (فيزيائي) إلى DPM للمقارنة
    unsafe fn find_and_remove_buddy(&mut self, buddy_paddr: u64, order: usize) -> Option<*mut FreeBlock> {
        // تحويل العنوان الفيزيائي للرفيق إلى عنوان DPM افتراضي
        let buddy_virt = buddy_paddr.wrapping_add(crate::mm::layout::KERNEL_DPM_BASE);
        let mut current = &mut self.free_lists[order];
        while let Some(ptr) = *current {
            if ptr as u64 == buddy_virt && (*ptr).order == order {
                // وجدناه — أزله من القائمة
                *current = (*ptr).next;
                return Some(ptr);
            }
            current = &mut (*ptr).next;
        }
        None
    }

    /// إضافة كتلة لرأس القائمة
    ///
    /// Req #87: استخدام DPM (phys_to_virt_ptr) بدل `paddr as *mut FreeBlock` المباشر
    /// لمنع #PF عند الوصول لذاكرة فوق 4GB خارج نطاق Identity Map.
    unsafe fn push_block(&mut self, paddr: u64, order: usize) {
        // تحويل فيزيائي → افتراضي عبر HHDM/DPM (آمن لكامل نطاق 512GB)
        let block = crate::mm::phys_to_virt_ptr(paddr) as *mut FreeBlock;
        (*block).next  = self.free_lists[order];
        (*block).order = order;
        self.free_lists[order] = Some(block);
    }

    /// عدد الصفحات الحرة الكلي
    pub fn free_pages(&self) -> usize {
        self.total_free_pages
    }
}

// ── الواجهة العامة ───────────────────────────────────────────────────────────

use crate::sync::SpinlockIrq;

static BUDDY: SpinlockIrq<BuddyAllocator> = SpinlockIrq::new(BuddyAllocator::new());
pub static BUDDY_READY: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);

/// تهيئة مخصص Buddy من مناطق الذاكرة الحرة في BootInfo
pub fn init_buddy(boot: &crate::hal::boot::BootInfo) {
    use qet4_abi::boot::MemoryKind;
    use qet4_abi::layout::KERNEL_AREA_END;
    let pmm_cap_limit = if crate::arch::has_1gb_pages() {
        u64::MAX
    } else {
        0x1_0000_0000u64
    };
    let meta_s = crate::mm::pmm_meta_start();
    let meta_e = crate::mm::pmm_meta_end();
    let (fm_s, fm_e) = crate::mm::frame_meta::meta_phys_range();
    let boot_s = boot as *const _ as u64;
    let boot_e = boot_s + core::mem::size_of::<crate::hal::boot::BootInfo>() as u64;

    let mut excludes = [(0u64, 0u64); 24];
    let mut n_ex = 0usize;
    let mut push_ex = |s: u64, e: u64| {
        if e > s && n_ex < excludes.len() {
            excludes[n_ex] = (s & !(PAGE_SIZE - 1), (e + PAGE_SIZE - 1) & !(PAGE_SIZE - 1));
            n_ex += 1;
        }
    };
    push_ex(meta_s, meta_e);
    push_ex(fm_s, fm_e);
    if boot.kernel_phys_base != 0 && boot.kernel_phys_span != 0 {
        push_ex(boot.kernel_phys_base, boot.kernel_phys_base.saturating_add(boot.kernel_phys_span));
    }
    if boot.initrd_start != 0 && boot.initrd_size != 0 {
        push_ex(boot.initrd_start, boot.initrd_start.saturating_add(boot.initrd_size));
    }
    if boot.ramdisk_addr != 0 && boot.ramdisk_size != 0 {
        push_ex(boot.ramdisk_addr, boot.ramdisk_addr.saturating_add(boot.ramdisk_size));
    }
    push_ex(boot_s, boot_e);
    if boot.dtb_phys != 0 {
        push_ex(boot.dtb_phys, boot.dtb_phys.saturating_add(65536));
    }
    for &(r_s, r_e) in crate::platform::reserved_mmio_ranges() {
        push_ex(r_s, r_e);
    }

    let mut buddy = BUDDY.lock();
    for i in 0..boot.region_count as usize {
        let region = &boot.regions[i];
        if region.kind().unwrap_or(MemoryKind::Reserved) == MemoryKind::Free {
            let base = region.base;
            let end  = region.base.saturating_add(region.length).min(pmm_cap_limit);
            let safe_base = base.max(KERNEL_AREA_END);
            if safe_base >= end { continue; }
            unsafe { buddy.add_range_excluding(safe_base, end, &excludes[..n_ex]); }
        }
    }
    drop(buddy);
    BUDDY_READY.store(true, core::sync::atomic::Ordering::Release);
    crate::serial_log!("[buddy] initialized — {} free pages\n",
        BUDDY.lock().free_pages());
}

#[inline]
fn mark_block_allocated(base: u64, order: usize) {
    let pages = 1usize << order;
    for i in 0..pages {
        crate::mm::frame_meta::set_frame_allocated(base + (i as u64) * PAGE_SIZE);
    }
}

/// تخصيص صفحة خام من Buddy دون وسم (لإعادة تعبئة Per-CPU Cache فقط)
pub fn buddy_alloc_page_raw() -> Option<u64> {
    if !BUDDY_READY.load(core::sync::atomic::Ordering::Acquire) {
        return None;
    }
    unsafe { BUDDY.lock().alloc_pages_order(0) }
}

/// إرجاع كتلة خام إلى Buddy (من كاش Per-CPU بعد مسح وسم التخصيص مسبقاً)
pub unsafe fn buddy_free_order_raw(paddr: u64, order: usize) {
    if !BUDDY_READY.load(core::sync::atomic::Ordering::Acquire) {
        return;
    }
    BUDDY.lock().free_pages_order(paddr, order);
}

/// تخصيص صفحة واحدة (Order 0 = 4KB) عبر Buddy
pub fn buddy_alloc_page() -> Option<u64> {
    buddy_alloc_order(0)
}

/// تخصيص كتلة بالرتبة المطلوبة (Order 0=4KB … Order 10=4MB)
pub fn buddy_alloc_order(order: usize) -> Option<u64> {
    if !BUDDY_READY.load(core::sync::atomic::Ordering::Acquire) {
        return crate::mm::alloc_frame(); // fallback
    }
    let paddr = unsafe { BUDDY.lock().alloc_pages_order(order) }?;
    mark_block_allocated(paddr, order);
    Some(paddr)
}

/// تحرير كتلة عبر Buddy مع حماية Double-Free via FrameMeta
pub fn buddy_free_order(paddr: u64, order: usize) {
    if !BUDDY_READY.load(core::sync::atomic::Ordering::Acquire) {
        unsafe { crate::mm::dealloc_frame(paddr); }
        return;
    }
    if !crate::mm::frame_meta::try_mark_frame_free(paddr) {
        crate::serial_log!("[buddy] BUG: double-free @ {:#x} (order={})\n", paddr, order);
        return;
    }
    let pages = 1usize << order;
    for i in 1..pages {
        let _ = crate::mm::frame_meta::try_mark_frame_free(paddr + (i as u64) * PAGE_SIZE);
    }
    unsafe { BUDDY.lock().free_pages_order(paddr, order); }
}

/// عدد الصفحات الحرة في Buddy
pub fn buddy_free_pages() -> usize {
    BUDDY.lock().free_pages()
}

