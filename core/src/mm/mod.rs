// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
// kernel/mm/mod.rs
//
// غلاف الـ PMM للكرنل — يربط qet4_pmm بالـ kernel ABI
// =====================================================

use crate::serial_log;
pub mod layout;
pub mod vmm;
pub mod heap;
pub mod shm;
pub mod vma;
pub mod fb;

pub use fb::{FramebufferInfo, get_framebuffer};

use crate::hal::boot::{BootInfo, MemoryKind};
use crate::sync::SpinlockIrq;
use qet4_pmm::FramePool;

// ── ثوابت ────────────────────────────────────────────────────────────────────
pub const PAGE_SIZE: usize = 4096;

// ── حجم الـ Bitmap: 1M صفحة = 4GB ───────────────────────────────────────────
// 1_048_576 ÷ 64 = 16_384 كلمة u64 = 128KB لكل شريحة
const MAX_PAGES:   usize = 1_048_576;
const BITMAP_WORDS: usize = MAX_PAGES / 64;

static mut BITMAP:   [u64; BITMAP_WORDS] = [0u64; BITMAP_WORDS];
static mut RESERVED: [u64; BITMAP_WORDS] = [0u64; BITMAP_WORDS];

// ── SpinlockIrq يُغلّف FramePool — P16-fix: بديل spin::Mutex الذي لا يعطّل المقاطعات ──
// spin::Mutex يُسبب Deadlock عند تخصيص صفحات داخل page_fault_handler (مقاطعة على نفس النواة)
// SpinlockIrq يحفظ RFLAGS ويُنفّذ cli قبل القفل → آمن من الاستدعاء داخل IRQ handlers
static POOL: SpinlockIrq<Option<FramePool<'static>>> = SpinlockIrq::new(None);

use core::sync::atomic::{AtomicU64, Ordering};
static TOTAL_FRAMES: AtomicU64 = AtomicU64::new(0);

// ── تهيئة الـ PMM ─────────────────────────────────────────────────────────────

pub unsafe fn init(boot: &BootInfo) {
    use qet4_abi::layout::{LEGACY_AREA_END, KERNEL_AREA_END};
    let bios_end:   u64 = LEGACY_AREA_END;  // 1MB من ABI
    let kernel_end: u64 = KERNEL_AREA_END;  // 32MB من ABI

    // بناء قناع reserved في RESERVED
    let mark_res = |start: u64, end: u64| {
        let sf = (start / 4096) as usize;
        let ef = (end   / 4096) as usize;
        for frame in sf..ef.min(MAX_PAGES) {
            RESERVED[frame / 64] |= 1u64 << (frame % 64);
        }
    };
    mark_res(0, bios_end);
    mark_res(bios_end, kernel_end);

    let mut pool = FramePool::new(&mut BITMAP[..], &RESERVED[..]);

    for region in boot.regions() {
        // kind() دالة مفحوصة — تُرجع None لقيم firmware مجهولة
        if region.kind() == Some(MemoryKind::Free) {
            let end = match region.base.checked_add(region.length) {
                Some(e) => e,
                None    => {
                    serial_log!("[mm] PMM: overflow in region base={:#x} len={:#x}, skipped\n",
                        region.base, region.length);
                    continue;
                }
            };
            pool.mark_range_free(region.base, end);
        }
        // AcpiReclaimable محجوزة مبدئياً — تُحرَّر بعد قراءة ACPI
    }

    let total = pool.total_frames();
    let free  = pool.free_frames();
    // عدد الإطارات الفعلية المكتشفة من BootInfo (وليس MAX_PAGES = 4GB)
    let detected_total = {
        let mut t = 0usize;
        for region in boot.regions() {
            t += (region.length / 4096) as usize;
        }
        t.min(MAX_PAGES)
    };
    TOTAL_FRAMES.store(detected_total as u64, Ordering::Relaxed);

    serial_log!(
        "[mm] PMM: {}MB free / {}MB total ({} pages)\n",
        free  * 4096 / (1024 * 1024),
        detected_total * 4096 / (1024 * 1024),
        free
    );

    *POOL.lock() = Some(pool);

    // تهيئة الـ Framebuffer — framebuffer() دالة آمنة تفحص fb_present
    if let Some(fbi) = boot.framebuffer() {
        fb::apply_framebuffer_map(fbi);
    } else {
        use crate::arch::current::serial::Serial;
        Serial::write_bytes(b"[mm] FB: no framebuffer info\n");
    }
}

// ── الـ API العام ─────────────────────────────────────────────────────────────

/// الحد الأقصى للعنوان الفيزيائي الذي تغطيه Identity Map للنواة (2GB)
/// P99-fix: نرفض أي إطار ≥ هذا الحد لأن النواة لا تملك ترجمة افتراضية له.
/// الكتابة المباشرة عبر `phys as *mut u8` تسبب #PF في Ring 0 إذا phys ≥ 2GB.
const IDENTITY_MAP_LIMIT: u64 = 0x8000_0000; // 2GB

pub fn alloc_frame() -> Option<u64> {
    // P130-fix: استخدام alloc_below(IDENTITY_MAP_LIMIT) بدلاً من alloc()+dealloc() اللذين
    // يُسببان Livelock على أجهزة ≥ 4GB — المخصص كان يُعيد نفس الإطار ≥ 2GB دائماً.
    // alloc_below تتخطى الإطارات ≥ limit مباشرة بدون إعادتها للمجمع.
    POOL.lock().as_mut()?.alloc_below(IDENTITY_MAP_LIMIT).ok()
}

pub unsafe fn dealloc_frame(addr: u64) {
    use qet4_pmm::PmmError;
    if let Some(pool) = POOL.lock().as_mut() {
        match pool.dealloc(addr) {
            Ok(()) => {}
            // أخطاء حقيقية في الكرنل — يجب التحقيق فيها
            Err(PmmError::DoubleFree) => {
                serial_log!("[mm] BUG: dealloc_frame double-free @ {:#x}\n", addr);
            }
            Err(PmmError::PageReserved) => {
                serial_log!("[mm] BUG: dealloc_frame attempt on reserved page @ {:#x}\n", addr);
            }
            // أخطاء أخرى (UnalignedAddress, OutOfRange): لا بأس بتجاهلها هنا
            Err(_) => {}
        }
    }
}

pub fn alloc_contiguous(page_count: usize) -> Option<u64> {
    // P131-fix: فرض حد IDENTITY_MAP_LIMIT على التخصيص المتصل — قبل هذا الإصلاح كانت الدالة
    // تُعيد إطارات ≥ 2GB يكتب عليها كود dma.rs مباشرة → Ring 0 #PF فوري.
    POOL.lock().as_mut()?.alloc_contiguous_below(page_count, IDENTITY_MAP_LIMIT).ok()
}

pub unsafe fn dealloc_contiguous(phys_addr: u64, page_count: usize) {
    for i in 0..page_count {
        dealloc_frame(phys_addr + (i * 4096) as u64);
    }
}

pub fn free_frames()  -> u64 {
    POOL.lock().as_ref().map(|p| p.free_frames() as u64).unwrap_or(0)
}

pub fn total_frames() -> u64 { TOTAL_FRAMES.load(Ordering::Relaxed) }

pub fn free_mb() -> u64 { free_frames() * 4096 / (1024 * 1024) }

pub fn release_acpi_memory(phys_start: u64, phys_end: u64) {
    if let Some(pool) = POOL.lock().as_mut() {
        pool.mark_range_free(phys_start, phys_end);
    }
}
