// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #7 — Untyped Memory Capability & Dynamic Quota
///
/// ## المبدأ (seL4 Untyped Memory Model)
/// الذاكرة الفيزيائية تُمنح كقدرات `CapType::Untyped` للعمليات المصرّح لها.
/// كل عملية تدفع من حصتها الخاصة لإنشاء جداول الصفحات والمكدسات.
/// فشل التخصيص لا يؤثر على العمليات الأخرى أو استقرار النواة.
///
/// ## `SYS_UNTYPED_RETYPE(untyped_cap_idx, obj_type, count)` → phys_base | u64::MAX
/// يقتطع كتلة من قدرة الذاكرة غير المصنفة ويعيد عنوانها الفيزيائي.

use core::sync::atomic::{AtomicU64, Ordering};
use crate::sched;
use crate::cap::{CapType, CAP_WRITE};
use crate::sync::SpinlockIrq;

// ── UntypedCap — قدرة الذاكرة غير المصنفة ───────────────────────────────────

/// قدرة ذاكرة غير مصنفة — كتلة فيزيائية بحجم بقوة اثنين
#[derive(Clone, Copy, Default)]
pub struct UntypedCap {
    /// العنوان الفيزيائي لبداية الكتلة
    pub paddr:     u64,
    /// حجم الكتلة = 2^size_bits بايت
    pub size_bits: u8,
    /// إزاحة التخصيص الحالية (Watermark) — تتقدم للأمام فقط
    pub watermark: u32,
    /// هل هذه الخانة مُفعّلة؟
    pub valid:     bool,
}

impl UntypedCap {
    pub const fn new(paddr: u64, size_bits: u8) -> Self {
        UntypedCap { paddr, size_bits, watermark: 0, valid: true }
    }

    /// اقتطاع كتلة بحجم `obj_size` ومحاذاة `obj_align` من هذه القدرة.
    ///
    /// # الأمان
    /// لا يُعيد الذاكرة أبداً — Watermark يتقدم للأمام فقط.
    /// إعادة التخصيص تتطلب Revoke من الأب (CDT).
    pub fn retype(&mut self, obj_size: usize, obj_align: usize) -> Option<u64> {
        if obj_size == 0 || obj_align == 0 { return None; }
        let total = 1u64 << self.size_bits;
        let wm = self.watermark as u64;
        // محاذاة
        let aligned_wm = (wm + (obj_align as u64 - 1)) & !(obj_align as u64 - 1);
        let new_wm = aligned_wm + obj_size as u64;
        if new_wm > total { return None; } // نفدت الحصة
        self.watermark = new_wm as u32;
        Some(self.paddr + aligned_wm)
    }
}

// ── مجمع Untyped عالمي للتهيئة المبكرة ─────────────────────────────────────

/// الحد الأقصى لعدد قدرات Untyped العالمية (كتل الذاكرة الفيزيائية المُخصّصة)
pub const MAX_UNTYPED_CAPS: usize = 32;

/// مجمع قدرات Untyped العالمية — يُملأ عند الإقلاع من E820 / MEMMAP
/// [5] مُغلَّف بـ SpinlockIrq لحماية الوصول المتزامن من سباقات البيانات
static UNTYPED_POOL: SpinlockIrq<[UntypedCap; MAX_UNTYPED_CAPS]> =
    SpinlockIrq::new([const { UntypedCap { paddr: 0, size_bits: 0, watermark: 0, valid: false } }; MAX_UNTYPED_CAPS]);

/// عدد قدرات Untyped المُسجّلة
pub static UNTYPED_COUNT: AtomicU64 = AtomicU64::new(0);

/// اقتطاع كتل Untyped حصرية من Buddy عند الإقلاع — صفر ملكية مزدوجة مع مخصص النواة
pub fn init_from_buddy() {
    use crate::mm::{buddy, frame_meta, PAGE_SIZE};

    let free_pages = buddy::buddy_free_pages();
    if free_pages < 512 {
        return;
    }

    // تخصيص ~12.5% من صفحات Buddy بحد أقصى 32MB (8192 صفحة) عبر كتل 2^(12+order) محاذاة طبيعياً
    let target_pages = (free_pages / 8).min(8192);
    let mut carved_pages = 0usize;
    let mut order = 10usize; // 4MB أولاً

    while carved_pages < target_pages && order >= 6 {
        if UNTYPED_COUNT.load(Ordering::Relaxed) as usize >= MAX_UNTYPED_CAPS {
            break;
        }
        let block_pages = 1usize << order;
        if carved_pages + block_pages > target_pages {
            order -= 1;
            continue;
        }
        if let Some(paddr) = buddy::buddy_alloc_order(order) {
            for p in 0..block_pages {
                frame_meta::set_frame_untyped(paddr + (p as u64) * PAGE_SIZE as u64);
            }
            let idx = UNTYPED_COUNT.fetch_add(1, Ordering::Relaxed) as usize;
            if idx < MAX_UNTYPED_CAPS {
                let mut pool = UNTYPED_POOL.lock();
                pool[idx] = UntypedCap::new(paddr, (12 + order) as u8);
            }
            carved_pages += block_pages;
        } else {
            order -= 1;
        }
    }

    if carved_pages > 0 {
        crate::serial_log!(
            "[untyped] carved {} pools ({} KB) exclusively from buddy\n",
            UNTYPED_COUNT.load(Ordering::Relaxed),
            carved_pages * 4
        );
    }
}

/// التحقق أن `paddr` هو إطار 4KB مُعاد تصنيفه شرعياً من مجمع Untyped (ضمن `0..watermark`)
pub fn is_retyped_frame(paddr: u64) -> bool {
    if paddr == 0 || (paddr & 0xFFF) != 0 || !crate::mm::frame_meta::is_frame_untyped(paddr) {
        return false;
    }
    let pool = UNTYPED_POOL.lock();
    for cap in pool.iter() {
        if !cap.valid { continue; }
        let wm_end = cap.paddr.saturating_add(cap.watermark as u64);
        if paddr >= cap.paddr && paddr < wm_end {
            return true;
        }
    }
    false
}

// ── SYS_UNTYPED_RETYPE ───────────────────────────────────────────────────────

/// sys_untyped_retype(pool_idx, obj_type, count) → phys_base | u64::MAX
///
/// # المعاملات
/// - `pool_idx`: فهرس قدرة Untyped في مجمع النواة (0..MAX_UNTYPED_CAPS)
/// - `obj_type_raw`: نوع الكائن (0=Frame4K, 1=PageTable, 2=PageDir, 3=PdPt)
/// - `count`: عدد الصفحات المطلوبة (`0` تُعامل كـ `1` للتوافق؛ الحد الأقصى 256 عند `obj_type=0`)
pub fn sys_untyped_retype(pool_idx: u64, obj_type_raw: u64, count: u64) -> u64 {
    let caller_slot = sched::current_slot();
    if !sched::check_cap(caller_slot, CapType::Untyped, CAP_WRITE) {
        return u64::MAX;
    }

    let idx = pool_idx as usize;
    if idx >= MAX_UNTYPED_CAPS { return u64::MAX; }

    let pages = if count == 0 { 1usize } else { count as usize };
    match obj_type_raw {
        0 => if pages > 256 { return u64::MAX; },
        1 | 2 | 3 => if pages != 1 { return u64::MAX; },
        _ => return u64::MAX,
    }
    let obj_size = pages * 4096;

    let mut pool = UNTYPED_POOL.lock();
    if !pool[idx].valid { return u64::MAX; }
    match pool[idx].retype(obj_size, 4096) {
        Some(phys) => {
            drop(pool);
            for i in 0..pages {
                crate::mm::frame_meta::set_frame_untyped(phys + (i as u64) * 4096);
            }
            // SAFETY: `phys..phys+obj_size` is exclusively owned by retyped `UntypedCap` reachable via DPM.
            unsafe { core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(phys), 0, obj_size); }
            phys
        }
        None => u64::MAX,
    }
}

