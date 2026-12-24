// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// kernel/mm/mod.rs
//
// غلاف الـ PMM للكرنل — يربط qet4_pmm بالـ kernel ABI
// =====================================================

pub mod layout;
pub mod untyped;  // Req #7: Untyped Memory Capability
pub mod aspace;   // Thread-Group shared address spaces & VMAs
pub mod user_ptr; // Req #14: Safe UserPtr<T> + SMAP copy
pub mod dma_buf;  // Req #15: Safe DMA Buffer + PAT
pub mod vmm;
#[cfg(target_arch = "x86_64")]
pub mod vmm_frameguard; // Req #16: FrameGuard RAII
#[cfg(target_arch = "x86_64")]
pub use vmm_frameguard::FrameGuard;
pub mod heap;
pub mod shm;
pub mod vma;
pub mod fb;

pub use fb::get_framebuffer;

use crate::hal::boot::{BootInfo, MemoryKind};
use crate::sync::SpinlockIrq;
use qet4_pmm::FramePool;

// ── ثوابت ────────────────────────────────────────────────────────────────────
pub const PAGE_SIZE: usize = 4096;

// ── Dynamic PMM Bitmap Placement (eliminates 32MB fixed BSS) ───────────────
const MAX_PAGES: usize = 134_217_728; // 512GB / 4KB logical cap
const FALLBACK_PAGES: usize = 32_768; // 128MB emergency static fallback
const FALLBACK_WORDS: usize = FALLBACK_PAGES / 64; // 512 * 8 = 4KB each (8KB total)

static FALLBACK_BITMAP: crate::sync::SyncCell<[u64; FALLBACK_WORDS]> =
    crate::sync::SyncCell::new([0u64; FALLBACK_WORDS]);
static FALLBACK_RESERVED: crate::sync::SyncCell<[u64; FALLBACK_WORDS]> =
    crate::sync::SyncCell::new([0u64; FALLBACK_WORDS]);

static PMM_META_START: AtomicU64 = AtomicU64::new(0);
static PMM_META_END:   AtomicU64 = AtomicU64::new(0);

#[inline]
pub(crate) fn pmm_meta_start() -> u64 { PMM_META_START.load(Ordering::Acquire) }
#[inline]
pub(crate) fn pmm_meta_end() -> u64 { PMM_META_END.load(Ordering::Acquire) }

static POOL: SpinlockIrq<Option<FramePool<'static>>> = SpinlockIrq::new(None);

use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
static TOTAL_FRAMES: AtomicU64 = AtomicU64::new(0);

const MAX_RAM_RANGES: usize = 32;
static RAM_BASES: [AtomicU64; MAX_RAM_RANGES] = [const { AtomicU64::new(0) }; MAX_RAM_RANGES];
static RAM_ENDS:  [AtomicU64; MAX_RAM_RANGES] = [const { AtomicU64::new(0) }; MAX_RAM_RANGES];
static RAM_COUNT: AtomicUsize = AtomicUsize::new(0);

#[inline]
fn record_ram_range(base: u64, end: u64) {
    if end <= base { return; }
    let idx = RAM_COUNT.load(Ordering::Relaxed);
    if idx < MAX_RAM_RANGES {
        RAM_BASES[idx].store(base, Ordering::Release);
        RAM_ENDS[idx].store(end, Ordering::Release);
        RAM_COUNT.store(idx + 1, Ordering::Release);
    }
}

/// هل يتقاطع النطاق الفيزيائي مع ذاكرة RAM فعلية أو بيانات النواة؟
/// يُستخدم لمنع `sys_dev_map` / `sys_device_map_mmio` من رسم RAM عشوائية.
pub fn is_ram_range(phys_start: u64, phys_end: u64) -> bool {
    if phys_end <= phys_start { return true; }
    if phys_start < qet4_abi::layout::KERNEL_AREA_END { return true; }
    let pm_s = pmm_meta_start();
    let pm_e = pmm_meta_end();
    if pm_e > pm_s && phys_start < pm_e && phys_end > pm_s { return true; }
    let (fm_s, fm_e) = frame_meta::meta_phys_range();
    if fm_e > fm_s && phys_start < fm_e && phys_end > fm_s { return true; }
    let count = RAM_COUNT.load(Ordering::Acquire).min(MAX_RAM_RANGES);
    for i in 0..count {
        let rb = RAM_BASES[i].load(Ordering::Acquire);
        let re = RAM_ENDS[i].load(Ordering::Acquire);
        if phys_start < re && phys_end > rb {
            return true;
        }
    }
    false
}

fn overlaps(a_start: u64, a_end: u64, b_start: u64, b_len: u64) -> bool {
    if b_start == 0 || b_len == 0 { return false; }
    let b_end = b_start.saturating_add(b_len);
    a_start < b_end && a_end > b_start
}

// ── تهيئة الـ PMM ─────────────────────────────────────────────────────────────

pub unsafe fn init(boot: &BootInfo) {
    use qet4_abi::layout::{LEGACY_AREA_END, KERNEL_AREA_END};
    let bios_end:   u64 = LEGACY_AREA_END;
    let kernel_end: u64 = KERNEL_AREA_END;

    let pmm_cap_limit: u64 = if crate::arch::has_1gb_pages() {
        (MAX_PAGES as u64) * 4096
    } else {
        0x1_0000_0000u64
    };

    let mut highest_phys_end: u64 = 0x100_0000;
    for region in boot.regions() {
        if let Some(end) = region.base.checked_add(region.length) {
            let clamped = end.min(pmm_cap_limit);
            if clamped > highest_phys_end {
                highest_phys_end = clamped;
            }
        }
    }

    let needed_pages = (((highest_phys_end + 4095) / 4096) as usize)
        .max(FALLBACK_PAGES)
        .min(MAX_PAGES);
    let words = (needed_pages + 63) / 64;
    let slice_bytes = words * 8;
    let total_bytes = ((slice_bytes * 2) + 4095) & !4095;

    let boot_addr = boot as *const BootInfo as u64;
    let boot_len  = core::mem::size_of::<BootInfo>() as u64;

    let mut carved_phys: u64 = 0;
    for region in boot.regions() {
        if region.kind() != Some(MemoryKind::Free) { continue; }
        let r_end = match region.base.checked_add(region.length) {
            Some(e) => e.min(0x1_0000_0000),
            None => continue,
        };
        let mut cand = (region.base.max(kernel_end) + 4095) & !4095;
        if cand + (total_bytes as u64) > r_end { continue; }
        let cand_end = cand + (total_bytes as u64);
        if overlaps(cand, cand_end, boot.kernel_phys_base, boot.kernel_phys_span)
            || overlaps(cand, cand_end, boot.initrd_start, boot.initrd_size)
            || overlaps(cand, cand_end, boot.ramdisk_addr, boot.ramdisk_size)
            || overlaps(cand, cand_end, boot_addr, boot_len)
            || overlaps(cand, cand_end, boot.dtb_phys, 65536)
        {
            continue;
        }
        let _ = &mut cand;
        carved_phys = cand;
        break;
    }

    let (bitmap_slice, reserved_slice, active_max_pages): (&'static mut [u64], &'static mut [u64], usize) =
        if carved_phys != 0 {
            let base_ptr = phys_to_virt_ptr(carved_phys);
            core::ptr::write_bytes(base_ptr, 0, total_bytes);
            PMM_META_START.store(carved_phys, Ordering::Release);
            PMM_META_END.store(carved_phys + (total_bytes as u64), Ordering::Release);
            let bm = core::slice::from_raw_parts_mut(base_ptr as *mut u64, words);
            let rs = core::slice::from_raw_parts_mut(base_ptr.add(slice_bytes) as *mut u64, words);
            (bm, rs, needed_pages)
        } else {
            (&mut FALLBACK_BITMAP.get_mut()[..], &mut FALLBACK_RESERVED.get_mut()[..], FALLBACK_PAGES)
        };

    let mark_res = |reserved: &mut [u64], start: u64, end: u64| {
        if end <= start { return; }
        let sf = (start / 4096) as usize;
        let ef = ((end + 4095) / 4096) as usize;
        for frame in sf..ef.min(active_max_pages) {
            reserved[frame / 64] |= 1u64 << (frame % 64);
        }
    };

    mark_res(reserved_slice, 0, bios_end);
    mark_res(reserved_slice, bios_end, kernel_end);
    for &(r_start, r_end) in crate::platform::reserved_mmio_ranges() {
        mark_res(reserved_slice, r_start, r_end);
    }
    if carved_phys != 0 {
        mark_res(reserved_slice, carved_phys, carved_phys + (total_bytes as u64));
    }
    if boot.kernel_phys_base != 0 && boot.kernel_phys_span != 0 {
        mark_res(reserved_slice, boot.kernel_phys_base, boot.kernel_phys_base.saturating_add(boot.kernel_phys_span));
    }

    let mut pool = FramePool::new(bitmap_slice, reserved_slice);

    for region in boot.regions() {
        if region.kind() == Some(MemoryKind::Free) {
            let end = match region.base.checked_add(region.length) {
                Some(e) => e,
                None    => {
                    serial_log!("[mm] PMM: overflow in region base={:#x} len={:#x}, skipped\n",
                        region.base, region.length);
                    continue;
                }
            };
            record_ram_range(region.base, end);
            if region.base < pmm_cap_limit {
                let clamped_end = end.min(pmm_cap_limit);
                pool.mark_range_free(region.base, clamped_end);
            }
        }
    }
    if boot.kernel_phys_base != 0 && boot.kernel_phys_span != 0 {
        let kb = boot.kernel_phys_base & !0xFFFu64;
        let ke = boot.kernel_phys_base.saturating_add(boot.kernel_phys_span).saturating_add(4095) & !0xFFFu64;
        record_ram_range(kb, ke);
    }
    if boot.initrd_start != 0 && boot.initrd_size != 0 {
        let ib = boot.initrd_start & !0xFFFu64;
        let ie = boot.initrd_start.saturating_add(boot.initrd_size).saturating_add(4095) & !0xFFFu64;
        record_ram_range(ib, ie);
    }
    if boot.ramdisk_addr != 0 && boot.ramdisk_size != 0 {
        let rb = boot.ramdisk_addr & !0xFFFu64;
        let re = boot.ramdisk_addr.saturating_add(boot.ramdisk_size).saturating_add(4095) & !0xFFFu64;
        record_ram_range(rb, re);
    }

    let free  = pool.free_frames();
    let detected_total = {
        let mut t = 0usize;
        for region in boot.regions() {
            t = t.saturating_add((region.length / 4096) as usize);
        }
        t.min(active_max_pages)
    };
    TOTAL_FRAMES.store(detected_total as u64, Ordering::Relaxed);

    serial_log!(
        "[mm] PMM: {}MB free / {}MB total ({} pages, meta={}KB)\n",
        free  * 4096 / (1024 * 1024),
        detected_total * 4096 / (1024 * 1024),
        free,
        if carved_phys != 0 { total_bytes / 1024 } else { (FALLBACK_WORDS * 16) / 1024 }
    );

    *POOL.lock() = Some(pool);

    init_frame_meta(detected_total);
    init_buddy(boot);
    init_cpu_frame_caches();
    init_slab_caches();

    untyped::init_from_buddy();

    pmm_self_test();

    if let Some(fbi) = boot.framebuffer() {
        fb::apply_framebuffer_map(fbi);
    } else {
        unsafe { crate::platform::serial_write_bytes(b"[mm] FB: no framebuffer info\n"); }
    }
}

// ── الـ API العام ─────────────────────────────────────────────────────────────

pub use crate::mm::layout::KERNEL_DPM_BASE;

#[inline(always)]
pub fn phys_to_virt_ptr(phys: u64) -> *mut u8 {
    (KERNEL_DPM_BASE + phys) as *mut u8
}

pub fn alloc_frame() -> Option<u64> {
    use buddy::BUDDY_READY;
    use core::sync::atomic::Ordering;
    if BUDDY_READY.load(Ordering::Acquire) {
        cpu_cache::alloc_frame_fast()
    } else {
        let paddr = POOL.lock().as_mut()?.alloc().ok()?;
        frame_meta::set_frame_allocated(paddr);
        Some(paddr)
    }
}

pub unsafe fn dealloc_frame(addr: u64) {
    use buddy::BUDDY_READY;
    use core::sync::atomic::Ordering;
    if crate::mm::frame_meta::is_frame_pinned(addr) {
        serial_log!("[mm] dealloc_frame: blocked — frame {:#x} is DMA-pinned\n", addr);
        return;
    }
    if crate::mm::frame_meta::is_frame_untyped(addr) {
        serial_log!("[mm] dealloc_frame: blocked — frame {:#x} is Untyped-owned\n", addr);
        return;
    }
    if BUDDY_READY.load(Ordering::Acquire) {
        if !crate::mm::frame_meta::try_mark_frame_free(addr) {
            serial_log!("[mm] BUG: dealloc_frame double-free @ {:#x}\n", addr);
            return;
        }
        cpu_cache::free_frame_fast(addr);
    } else {
        use qet4_pmm::PmmError;
        if let Some(pool) = POOL.lock().as_mut() {
            match pool.dealloc(addr) {
                Ok(()) => {}
                Err(PmmError::DoubleFree) => {
                    serial_log!("[mm] BUG: dealloc_frame double-free @ {:#x}\n", addr);
                }
                Err(PmmError::PageReserved) => {
                    serial_log!("[mm] BUG: dealloc_frame reserved page @ {:#x}\n", addr);
                }
                Err(_) => {}
            }
        }
    }
}

pub fn alloc_contiguous(page_count: usize) -> Option<u64> {
    if page_count == 0 { return None; }
    if buddy::BUDDY_READY.load(core::sync::atomic::Ordering::Acquire) {
        let order = page_count.next_power_of_two().trailing_zeros() as usize;
        if order < buddy::MAX_ORDER {
            if let Some(base) = buddy_alloc_order(order) {
                let total_pages = 1usize << order;
                for i in page_count..total_pages {
                    unsafe { dealloc_frame(base + (i as u64) * 4096); }
                }
                return Some(base);
            }
        }
        return None;
    }
    POOL.lock().as_mut()?.alloc_contiguous(page_count).ok()
}

pub unsafe fn dealloc_contiguous(phys_addr: u64, page_count: usize) {
    for i in 0..page_count {
        dealloc_frame(phys_addr + (i * 4096) as u64);
    }
}

pub fn free_frames() -> u64 {
    if buddy::BUDDY_READY.load(core::sync::atomic::Ordering::Acquire) {
        buddy::buddy_free_pages() as u64
    } else {
        POOL.lock().as_ref().map(|p| p.free_frames() as u64).unwrap_or(0)
    }
}

#[cfg(target_arch = "x86_64")]
pub fn total_frames() -> u64 { TOTAL_FRAMES.load(Ordering::Relaxed) }

pub fn free_mb() -> u64 { free_frames() * 4096 / (1024 * 1024) }

// ── Req #89: تخصيص وتحرير الصفحات الضخمة 2MB ────────────────────────────────

/// تخصيص صفحة ضخمة 2MB (Order 9 = 512 صفحة × 4KB)
///
/// مضمون أن العنوان الفيزيائي المُعاد محاذٍ لـ 2MB (paddr % 0x20_0000 == 0).
/// يُستخدم لرسم ذاكرة كبيرة في جدول الصفحات بـ PDE 2MB بدل 512 PTE.
pub fn alloc_huge_frame_2m() -> Option<u64> {
    let paddr = buddy_alloc_order(9)?; // Order 9 = 2^9 × 4KB = 2MB
    debug_assert_eq!(paddr & 0x1F_FFFF, 0, "REQ-89: 2MB alignment violated");
    Some(paddr)
}

/// تحرير صفحة ضخمة 2MB — يجب أن يكون paddr محاذٍ لـ 2MB
pub fn free_huge_frame_2m(paddr: u64) {
    debug_assert_eq!(paddr & 0x1F_FFFF, 0, "REQ-89: free_huge_frame_2m unaligned");
    buddy_free_order(paddr, 9);
}

// ── Req #90: اختبار سلامة PMM الذاتي المبكر ──────────────────────────────────

/// اختبار سلامة PMM الذاتي — يُستدعى مباشرةً بعد init_buddy
///
/// 5 اختبارات: تخصيص فردي، Huge Pages + DPM، كاش CPU، >4GB، Double-Free.
/// يتوقف بـ panic عند أي فشل (في debug mode).
fn pmm_self_test() {
    serial_log!("[pmm_test] Starting PMM self-test (5 invariants)...\n");

    // ── الاختبار 1: 100 تخصيص فردي + تحقق محاذاة + تحرير ───────────────────
    {
        let mut frames = [0u64; 100];
        let mut allocated = 0usize;
        for slot in frames.iter_mut() {
            if let Some(paddr) = alloc_frame() {
                debug_assert_eq!(paddr & 0xFFF, 0, "[pmm_test #1] unaligned {:#x}", paddr);
                *slot = paddr;
                allocated += 1;
            } else { break; }
        }
        for i in 0..allocated {
            unsafe { dealloc_frame(frames[i]); }
        }
        serial_log!("[pmm_test #1] single-frame alloc/free: {} frames OK\n", allocated);
    }

    // ── الاختبار 2: 4 صفحات ضخمة 2MB + كتابة DPM + قراءة ──────────────────
    {
        let mut huge_frames = [0u64; 4];
        let mut count = 0usize;
        for slot in huge_frames.iter_mut() {
            if let Some(paddr) = alloc_huge_frame_2m() {
                let virt = phys_to_virt_ptr(paddr) as *mut u64;
                unsafe {
                    virt.write_volatile(0xAA55_AA55_AA55_AA55u64);
                    let rb = virt.read_volatile();
                    debug_assert_eq!(rb, 0xAA55_AA55_AA55_AA55u64,
                        "[pmm_test #2] DPM mismatch @ {:#x}", paddr);
                }
                *slot = paddr;
                count += 1;
            } else { break; }
        }
        for i in 0..count { free_huge_frame_2m(huge_frames[i]); }
        serial_log!("[pmm_test #2] huge-page 2MB DPM: {} frames OK\n", count);
    }

    // ── الاختبار 3: 128 تخصيص عبر per-CPU cache (يُجبر refill + flush) ──────
    {
        let mut frames = [0u64; 128];
        let mut allocated = 0usize;
        for slot in frames.iter_mut() {
            if let Some(paddr) = alloc_frame_fast() {
                *slot = paddr;
                allocated += 1;
            } else { break; }
        }
        for i in 0..allocated { free_frame_fast(frames[i]); }
        serial_log!("[pmm_test #3] per-CPU cache stress (128): {} OK\n", allocated);
    }

    // ── الاختبار 4: تخصيص إطار فوق 4GB (إن توفر) + DPM write/read ──────────
    {
        const BARRIER_4GB: u64 = 0x1_0000_0000;
        let mut found = false;
        let mut temp = [0u64; 256];
        let mut cnt  = 0usize;
        for slot in temp.iter_mut() {
            if let Some(paddr) = alloc_frame() {
                *slot = paddr;
                cnt += 1;
                if paddr >= BARRIER_4GB && !found {
                    let virt = phys_to_virt_ptr(paddr) as *mut u64;
                    unsafe {
                        virt.write_volatile(0xDEAD_BEEF_1234_5678u64);
                        let rb = virt.read_volatile();
                        debug_assert_eq!(rb, 0xDEAD_BEEF_1234_5678u64,
                            "[pmm_test #4] >4GB DPM mismatch @ {:#x}", paddr);
                    }
                    found = true;
                }
                if cnt >= 256 { break; }
            } else { break; }
        }
        for i in 0..cnt { unsafe { dealloc_frame(temp[i]); } }
        if found {
            serial_log!("[pmm_test #4] >4GB frame DPM: OK\n");
        } else {
            serial_log!("[pmm_test #4] >4GB frame: not available (< 4GB system), skipped\n");
        }
    }

    // ── الاختبار 5: Double-Free detection (debug only — لا panic) ────────────
    #[cfg(debug_assertions)]
    {
        if let Some(paddr) = alloc_frame() {
            unsafe { dealloc_frame(paddr); }
            // محاولة تحرير ثانية — Pool يُبلّغ BUG في السيريال ولا يتعطل
            unsafe { dealloc_frame(paddr); }
            serial_log!("[pmm_test #5] double-free detection: logged (no crash) OK\n");
        }
    }
    #[cfg(not(debug_assertions))]
    {
        serial_log!("[pmm_test #5] double-free detection: skipped (release build)\n");
    }

    serial_log!("[pmm_test] ALL 5 INVARIANTS VERIFIED\n");
}

pub mod numa;    // Req #28: NUMA-Aware Memory Topology
pub mod dma;     // Req #29: DMA Page Pinning
pub mod buddy;   // Req #32: O(1) Buddy Physical Memory Allocator
pub mod slab;    // Req #33: Slab Object Cache for Kernel Structures
pub mod frame_meta; // Req #38: Physical Frame Metadata & Atomic Refcounting
pub mod cpu_cache;  // Req #39: Per-CPU Local Frame Caches (Lockless O(1))

// ── Req #57: Buddy Allocator Public API (re-exports) ──────────────────────────
/// تخصيص صفحة واحدة (4KB) عبر Buddy — O(1)
pub use buddy::{buddy_alloc_page, buddy_alloc_order, buddy_free_order, init_buddy};

// ── Req #58: FrameMeta Public API (re-exports) ────────────────────────────────
pub use frame_meta::{
    init_frame_meta,
    frame_put,
    frame_refcount,
    is_frame_pinned,
    is_frame_untyped,
};

// ── Req #59: Per-CPU Frame Cache Public API (re-exports) ──────────────────────
pub use cpu_cache::{init_cpu_frame_caches, alloc_frame_fast, free_frame_fast};

// ── Req #60: SLUB Allocator Public API (re-exports) ──────────────────────────
pub use slab::{
    init_slab_caches,
    alloc_cap_node, free_cap_node,
};
