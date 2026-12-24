// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.


/// # Req #38: Physical Frame Metadata Array & Atomic Refcounting (FrameMeta)
///
/// مصفوفة موازية للـ Bitmap — كل إطار فيزيائي له كائن `FrameMeta` بحجم 8 بايت.
/// يحل السبب الجذري لثغرات Double-Free وUse-After-Free (#210, #186).
///
/// المرجع: Linux `struct page` و seL4 Physical Frame Capability Objects.

use core::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, AtomicUsize, Ordering};

// ── أعلام حالة الإطار ───────────────────────────────────────────────────────

pub const FRAME_FLAG_PINNED:  u32 = 1 << 4; // DMA-Pinned — لا يُحرَّر حتى تُرفع الدبوس
pub const FRAME_FLAG_ALLOC:   u32 = 1 << 5; // الإطار مُسلَّم لمستفيد (يمنع Double-Free في Buddy/Cache)
pub const FRAME_FLAG_UNTYPED: u32 = 1 << 6; // مملوك لمجمع Untyped — معزول نهائياً عن Buddy/dealloc_frame

/// حجم الصفحة الأساسية
const PAGE_SIZE: u64 = 4096;

/// أقصى عدد إطارات يمكن تتبعها = 512GB / 4KB
const MAX_TRACKED_FRAMES: usize = 134_217_728; // 512GB

// ── هيكل بيانات الإطار ───────────────────────────────────────────────────────

/// بيانات وصف الإطار الفيزيائي — 8 بايت بالضبط (ذرياً)
#[repr(C)]
pub struct FrameMeta {
    /// عداد الإسناد الذري — 0 يعني الإطار حر
    pub refcount: AtomicU32,
    /// وسوم الحالة الذرية (FRAME_FLAG_*)
    pub flags: AtomicU32,
}

// ── المصفوفة العالمية ─────────────────────────────────────────────────────────

static FRAME_META_ARRAY: AtomicPtr<FrameMeta> = AtomicPtr::new(core::ptr::null_mut());
static FRAME_META_COUNT: AtomicUsize = AtomicUsize::new(0);
static FRAME_META_READY: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);
static FRAME_META_PHYS_START: AtomicU64 = AtomicU64::new(0);
static FRAME_META_PHYS_END:   AtomicU64 = AtomicU64::new(0);

#[inline]
pub fn meta_phys_range() -> (u64, u64) {
    (
        FRAME_META_PHYS_START.load(Ordering::Acquire),
        FRAME_META_PHYS_END.load(Ordering::Acquire),
    )
}

// ── تهيئة المصفوفة ────────────────────────────────────────────────────────────

pub unsafe fn init_frame_meta(total_frames: usize) {
    let count = total_frames.min(MAX_TRACKED_FRAMES);
    let bytes_needed = count * core::mem::size_of::<FrameMeta>();
    let pages = (bytes_needed + 4095) / 4096;
    if let Some(paddr) = crate::mm::alloc_contiguous(pages) {
        let ptr = crate::mm::phys_to_virt_ptr(paddr) as *mut FrameMeta;
        core::ptr::write_bytes(ptr as *mut u8, 0, pages * 4096);
        FRAME_META_ARRAY.store(ptr, Ordering::Release);
        FRAME_META_COUNT.store(count, Ordering::Release);
        FRAME_META_PHYS_START.store(paddr, Ordering::Release);
        FRAME_META_PHYS_END.store(paddr.saturating_add((pages as u64) * 4096), Ordering::Release);
        FRAME_META_READY.store(true, Ordering::Release);
        serial_log!("[frame_meta] init: tracking {} frames ({} KB metadata)\n",
                    count, bytes_needed / 1024);
    } else {
        serial_log!("[frame_meta] WARN: could not allocate metadata array ({} pages), running without\n",
                    pages);
    }
}

// ── الوصول الآمن للمصفوفة ────────────────────────────────────────────────────

#[inline]
pub fn get_frame_meta(paddr: u64) -> Option<&'static FrameMeta> {
    if !FRAME_META_READY.load(Ordering::Acquire) { return None; }
    let frame_idx = (paddr / PAGE_SIZE) as usize;
    if frame_idx >= FRAME_META_COUNT.load(Ordering::Acquire) { return None; }
    let arr = FRAME_META_ARRAY.load(Ordering::Acquire);
    if arr.is_null() { return None; }
    Some(unsafe { &*arr.add(frame_idx) })
}

#[inline]
pub fn set_frame_allocated(paddr: u64) {
    if let Some(meta) = get_frame_meta(paddr) {
        meta.flags.fetch_or(FRAME_FLAG_ALLOC, Ordering::AcqRel);
    }
}

#[inline]
pub fn set_frame_untyped(paddr: u64) {
    if let Some(meta) = get_frame_meta(paddr) {
        meta.flags.fetch_or(FRAME_FLAG_UNTYPED | FRAME_FLAG_ALLOC, Ordering::AcqRel);
    }
}

#[inline]
pub fn is_frame_untyped(paddr: u64) -> bool {
    get_frame_meta(paddr)
        .map_or(false, |m| (m.flags.load(Ordering::Acquire) & FRAME_FLAG_UNTYPED) != 0)
}

/// يمسح علم التخصيص ذرياً؛ يعيد `true` إذا كان الإطار مخصصاً فعلاً و`false` عند Double-Free
#[inline]
pub fn try_mark_frame_free(paddr: u64) -> bool {
    if !FRAME_META_READY.load(Ordering::Acquire) { return true; }
    match get_frame_meta(paddr) {
        Some(meta) => (meta.flags.fetch_and(!FRAME_FLAG_ALLOC, Ordering::AcqRel) & FRAME_FLAG_ALLOC) != 0,
        None => true,
    }
}

// ── واجهة عداد الإسناد ───────────────────────────────────────────────────────

pub fn frame_get_typed(paddr: u64, flag: u32) {
    if let Some(meta) = get_frame_meta(paddr) {
        meta.refcount.fetch_add(1, Ordering::Relaxed);
        meta.flags.fetch_or(flag, Ordering::AcqRel);
    }
}

pub fn frame_put(paddr: u64) -> bool {
    let meta = match get_frame_meta(paddr) {
        Some(m) => m,
        None => {
            unsafe { crate::mm::dealloc_frame(paddr); }
            return true;
        }
    };

    let old = meta.refcount.fetch_sub(1, Ordering::Release);

    if old == 1 {
        core::sync::atomic::fence(Ordering::Acquire);
        // مسح أعلام الاستخدام مع إبقاء FRAME_FLAG_ALLOC لكي يستهلكها dealloc_frame مرة واحدة
        meta.flags.fetch_and(FRAME_FLAG_ALLOC, Ordering::AcqRel);
        unsafe { crate::mm::dealloc_frame(paddr); }
        return true;
    }

    if old == 0 {
        meta.refcount.store(0, Ordering::Release);
        serial_log!("[frame_meta] BUG: frame_put double-free @ {:#x}\n", paddr);
    }

    false
}

/// فك تثبيت DMA لإطار فيزيائي بدون تحريره (يُترك التحرير لـ dealloc_frame / dealloc_contiguous)
pub fn frame_unpin(paddr: u64) {
    if let Some(meta) = get_frame_meta(paddr) {
        let old = meta
            .refcount
            .try_update(Ordering::AcqRel, Ordering::Relaxed, |c| Some(c.saturating_sub(1)))
            .unwrap_or(0);
        if old <= 1 {
            meta.flags.fetch_and(!FRAME_FLAG_PINNED, Ordering::AcqRel);
        }
    }
}

pub fn frame_refcount(paddr: u64) -> u32 {
    get_frame_meta(paddr)
        .map(|m| m.refcount.load(Ordering::Relaxed))
        .unwrap_or(0)
}

pub fn is_frame_pinned(paddr: u64) -> bool {
    get_frame_meta(paddr)
        .map(|m| m.flags.load(Ordering::Acquire) & FRAME_FLAG_PINNED != 0)
        .unwrap_or(false)
}

pub fn is_frame_allocated(paddr: u64) -> bool {
    get_frame_meta(paddr)
        .map(|m| m.flags.load(Ordering::Acquire) & FRAME_FLAG_ALLOC != 0)
        .unwrap_or(false)
}

