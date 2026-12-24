// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.


/// # Req #39: Per-CPU Local Frame Caches & Fine-Grained PMM Locking
///
/// كاش صفحات محلي لكل نواة معالج — 64 إطار مسبق التخصيص.
/// تخصيص O(1) بدون قفل مشترك في 99% من الحالات.
/// إعادة تعبئة بالجملة (32 إطاراً) عند نفاد الكاش.
///
/// المرجع: Solaris Per-CPU Magazine Cache & Linux percpu_pageset.

// ── ثوابت ───────────────────────────────────────────────────────────────────

/// حجم الكاش المحلي لكل نواة
pub const CPU_CACHE_SIZE: usize = 64;

/// حجم دفعة إعادة التعبئة من PMM العام
pub const REFILL_BATCH: usize = 32;

/// أقصى عدد أنوية مدعومة (يطابق MAX_CPUS)
const MAX_CPUS: usize = 8;

// ── هيكل الكاش المحلي ───────────────────────────────────────────────────────

/// كاش الصفحات المحلي لنواة معالج واحدة
#[repr(C, align(64))]
pub struct CpuFrameCache {
    /// الإطارات الفيزيائية المحجوزة مسبقاً
    pub frames: [u64; CPU_CACHE_SIZE],
    /// عدد الإطارات الحرة المتوفرة في الكاش
    pub count: usize,
    /// إحصائيات: عدد الإصابات (hit)
    pub hits: u64,
    /// إحصائيات: عدد إعادات التعبئة (refill)
    pub refills: u64,
}

impl CpuFrameCache {
    pub const fn new() -> Self {
        CpuFrameCache {
            frames: [0u64; CPU_CACHE_SIZE],
            count: 0,
            hits: 0,
            refills: 0,
        }
    }
}

/// مصفوفة الكاشات — نسخة واحدة لكل نواة معالج
// SAFETY: كل نواة تصل فقط لخانتها الخاصة (مفهرسة بـ cpu_id)
// لا يوجد تبادل بين الأنوية على نفس الكاش المحلي
static CPU_FRAME_CACHES: crate::sync::SyncCell<[CpuFrameCache; MAX_CPUS]> =
    crate::sync::SyncCell::new([
        CpuFrameCache::new(), CpuFrameCache::new(), CpuFrameCache::new(), CpuFrameCache::new(),
        CpuFrameCache::new(), CpuFrameCache::new(), CpuFrameCache::new(), CpuFrameCache::new(),
    ]);

// ── التهيئة ───────────────────────────────────────────────────────────────────

/// تهيئة كاشات الإطارات المحلية (تُستدعى مرة واحدة عند الإقلاع)
pub fn init_cpu_frame_caches() {
    // الكاشات مهيأة بالفعل بقيم صفرية (count=0)
    // ستُملأ تلقائياً عند أول طلب تخصيص
    serial_log!("[cpu_frame_cache] Per-CPU frame caches ready ({} CPUs × {} slots)\n",
                MAX_CPUS, CPU_CACHE_SIZE);
}

// ── تخصيص سريع بلا قفل ───────────────────────────────────────────────────────

/// تخصيص إطار فيزيائي من الكاش المحلي (O(1) بلا قفل في الحالة العادية)
///
/// 1. إذا كان الكاش المحلي غير فارغ → سحب فوري بدون أي قفل (< 5 دورات)
/// 2. إذا كان الكاش فارغاً → إعادة تعبئة من PMM العام (32 إطار) ثم سحب
///
/// # Safety
/// - يُستدعى من سياق NMI-safe (IF=0 أو مع SCHED_LOCK)
pub fn alloc_frame_fast() -> Option<u64> {
    let cpu_id = crate::arch::current_logical_cpu_id() as usize;
    let cpu_id = cpu_id.min(MAX_CPUS - 1);

    unsafe {
        let cache = &mut (*CPU_FRAME_CACHES.get())[cpu_id];

        if cache.count > 0 {
            // ✅ إصابة: سحب فوري من الكاش المحلي (لا قفل، لا تعطيل مقاطعات إضافي)
            cache.count -= 1;
            cache.hits += 1;
            let frame = cache.frames[cache.count];
            crate::mm::frame_meta::set_frame_allocated(frame);
            return Some(frame);
        }

        // ❌ فاتورة: الكاش فارغ — نسحب 32 إطاراً من Buddy العام
        cache.refills += 1;
        refill_cpu_frame_cache(cache, REFILL_BATCH);

        if cache.count > 0 {
            cache.count -= 1;
            let frame = cache.frames[cache.count];
            crate::mm::frame_meta::set_frame_allocated(frame);
            Some(frame)
        } else {
            // PMM فارغ تماماً
            None
        }
    }
}

/// تحرير إطار إلى الكاش المحلي
///
/// إذا كان الكاش ممتلئاً، يُرجع الإطار مباشرة لـ Buddy العام.
pub fn free_frame_fast(paddr: u64) {
    let cpu_id = crate::arch::current_logical_cpu_id() as usize;
    let cpu_id = cpu_id.min(MAX_CPUS - 1);

    unsafe {
        let cache = &mut (*CPU_FRAME_CACHES.get())[cpu_id];
        if cache.frames[..cache.count].contains(&paddr) {
            serial_log!("[cpu_frame_cache] BUG: duplicate free @ {:#x}\n", paddr);
            return;
        }

        if cache.count < CPU_CACHE_SIZE {
            // هناك مجال في الكاش
            cache.frames[cache.count] = paddr;
            cache.count += 1;
        } else {
            // [1] الكاش ممتلئ — أرجع الإطار مباشرة للـ Buddy لكسر حلقة التكرار
            crate::mm::buddy::buddy_free_order_raw(paddr, 0);
        }
    }
}

// ── إعادة التعبئة الجماعية ────────────────────────────────────────────────────

unsafe fn refill_cpu_frame_cache(cache: &mut CpuFrameCache, batch: usize) {
    let mut filled = 0usize;

    for _ in 0..batch {
        if cache.count >= CPU_CACHE_SIZE { break; }
        if let Some(frame) = crate::mm::buddy::buddy_alloc_page_raw() {
            cache.frames[cache.count] = frame;
            cache.count += 1;
            filled += 1;
        } else {
            break; // PMM فارغ
        }
    }

    if filled == 0 {
        serial_log!("[cpu_frame_cache] WARN: PMM exhausted during refill\n");
    }
}

/// مجموع الإطارات المحتجزة مؤقتاً في كاشات الأنوية (تُحسب مع حرية الذاكرة)
#[cfg(feature = "abi-test-input")]
pub fn total_cached_frames() -> u64 {
    let mut sum = 0u64;
    for cpu_id in 0..MAX_CPUS {
        let cache = unsafe { &(*CPU_FRAME_CACHES.get())[cpu_id] };
        sum += cache.count as u64;
    }
    sum
}

