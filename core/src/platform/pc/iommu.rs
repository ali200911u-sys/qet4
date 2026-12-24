// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! Intel VT-d / ACPI DMAR Hardware DMA Remapping (IOMMU) Engine.
//!
//! يهيئ وحدات إعادة توجيه الذاكرة المباشرة (DRHD) عند وجود جدول ACPI `DMAR`:
//!   - يحمي نطاقات مسجلات DRHD في `is_protected_mmio` ضد وصول Ring 3.
//!   - ينشئ Root Table وجداول Context وجدول Second-Level 4-Level SLPT لعزل حيز DMA.
//!   - يدعم ربط عناوين البافر المُثبَّت (`iommu_map_dma` / `iommu_unmap_dma`) وإلغاء IOTLB.

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use super::acpi::{self, DmarInfo, MAX_DMAR_DRHDS};
use crate::mm;
use crate::sync::SpinlockIrq;

const VTD_CAP_OFFSET:    usize = 0x08;
const VTD_ECAP_OFFSET:   usize = 0x10;
const VTD_GCMD_OFFSET:   usize = 0x18;
const VTD_GSTS_OFFSET:   usize = 0x1C;
const VTD_RTADDR_OFFSET: usize = 0x20;
const VTD_CCMD_OFFSET:   usize = 0x28;

const VTD_GCMD_TE:   u32 = 1 << 31;
const VTD_GCMD_SRTP: u32 = 1 << 30;
const VTD_GSTS_TES:  u32 = 1 << 31;
const VTD_GSTS_RTPS: u32 = 1 << 30;

const VTD_CCMD_ICC:         u64 = 1 << 63;
const VTD_CCMD_CIRG_GLOBAL: u64 = 1 << 61;
const VTD_IOTLB_IVT:        u64 = 1 << 63;
const VTD_IOTLB_IIRG_GLOBAL: u64 = 1 << 60;

const SLPT_READ:  u64 = 1 << 0;
const SLPT_WRITE: u64 = 1 << 1;
const SLPT_ADDR_MASK: u64 = 0x000F_FFFF_FFFF_F000;

const MAX_TRACKED_BUSES: usize = 16;

#[derive(Clone, Copy)]
struct DrhdRuntime {
    reg_base:  u64,
    iotlb_off: usize,
    active:    bool,
}

impl DrhdRuntime {
    const fn empty() -> Self {
        Self {
            reg_base: 0,
            iotlb_off: 0,
            active: false,
        }
    }
}

struct IommuState {
    initialized:    bool,
    translation_on: bool,
    root_table:     u64,
    context_tables: [u64; MAX_TRACKED_BUSES],
    slpt_root:      u64,
    use_3level:     bool,
    drhd_count:     usize,
    drhds:          [DrhdRuntime; MAX_DMAR_DRHDS],
}

impl IommuState {
    const fn empty() -> Self {
        Self {
            initialized: false,
            translation_on: false,
            root_table: 0,
            context_tables: [0; MAX_TRACKED_BUSES],
            slpt_root: 0,
            use_3level: false,
            drhd_count: 0,
            drhds: [DrhdRuntime::empty(); MAX_DMAR_DRHDS],
        }
    }
}

static IOMMU_STATE: SpinlockIrq<IommuState> = SpinlockIrq::new(IommuState::empty());
static IOMMU_ACTIVE: AtomicBool = AtomicBool::new(false);
static DRHD_BASES: [AtomicU64; MAX_DMAR_DRHDS] = [
    AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0),
];

#[inline]
unsafe fn mmio_read32(base_phys: u64, off: usize) -> u32 {
    let ptr = mm::phys_to_virt_ptr(base_phys + off as u64) as *const u32;
    ptr.read_volatile()
}

#[inline]
unsafe fn mmio_write32(base_phys: u64, off: usize, val: u32) {
    let ptr = mm::phys_to_virt_ptr(base_phys + off as u64) as *mut u32;
    ptr.write_volatile(val);
}

#[inline]
unsafe fn mmio_read64(base_phys: u64, off: usize) -> u64 {
    let ptr = mm::phys_to_virt_ptr(base_phys + off as u64) as *const u64;
    ptr.read_volatile()
}

#[inline]
unsafe fn mmio_write64(base_phys: u64, off: usize, val: u64) {
    let ptr = mm::phys_to_virt_ptr(base_phys + off as u64) as *mut u64;
    ptr.write_volatile(val);
}

#[inline]
unsafe fn zero_frame(phys: u64) {
    core::ptr::write_bytes(mm::phys_to_virt_ptr(phys), 0, 4096);
}

unsafe fn alloc_zero_table() -> Option<u64> {
    let f = mm::alloc_frame()?;
    zero_frame(f);
    Some(f)
}

pub fn has_iommu() -> bool {
    IOMMU_ACTIVE.load(Ordering::Acquire)
}

pub fn is_iommu_reg_mmio(start: u64, end: u64) -> bool {
    for b in DRHD_BASES.iter() {
        let base = b.load(Ordering::Acquire);
        if base != 0 {
            let reg_end = base.saturating_add(0x4000);
            if start < reg_end && end > base {
                return true;
            }
        }
    }
    false
}

unsafe fn wait_gsts(reg_base: u64, mask: u32, expect_set: bool) -> bool {
    for _ in 0..100_000u32 {
        let st = mmio_read32(reg_base, VTD_GSTS_OFFSET);
        let is_set = (st & mask) == mask;
        if is_set == expect_set {
            return true;
        }
        crate::arch::spin_hint();
    }
    false
}

unsafe fn invalidate_drhd(unit: &DrhdRuntime) {
    if !unit.active || unit.reg_base == 0 {
        return;
    }
    mmio_write64(unit.reg_base, VTD_CCMD_OFFSET, VTD_CCMD_ICC | VTD_CCMD_CIRG_GLOBAL);
    for _ in 0..100_000u32 {
        if (mmio_read64(unit.reg_base, VTD_CCMD_OFFSET) & VTD_CCMD_ICC) == 0 {
            break;
        }
        crate::arch::spin_hint();
    }
    let iotlb_reg = unit.iotlb_off + 0x08;
    mmio_write64(unit.reg_base, iotlb_reg, VTD_IOTLB_IVT | VTD_IOTLB_IIRG_GLOBAL);
    for _ in 0..100_000u32 {
        if (mmio_read64(unit.reg_base, iotlb_reg) & VTD_IOTLB_IVT) == 0 {
            break;
        }
        crate::arch::spin_hint();
    }
}

unsafe fn slpt_map_4kb(slpt_root: u64, use_3level: bool, iova: u64, phys: u64) -> Result<(), ()> {
    let mut table = slpt_root;
    let start_level = if use_3level { 3 } else { 4 };
    for level in (2..=start_level).rev() {
        let shift = 12 + (level - 1) * 9;
        let idx = ((iova >> shift) & 0x1FF) as usize;
        let entry_ptr = (mm::phys_to_virt_ptr(table) as *mut u64).add(idx);
        let entry = entry_ptr.read_volatile();
        let next = if (entry & (SLPT_READ | SLPT_WRITE)) != 0 {
            entry & SLPT_ADDR_MASK
        } else {
            let new_tbl = alloc_zero_table().ok_or(())?;
            entry_ptr.write_volatile((new_tbl & SLPT_ADDR_MASK) | SLPT_READ | SLPT_WRITE);
            new_tbl
        };
        table = next;
    }
    let pt_idx = ((iova >> 12) & 0x1FF) as usize;
    let leaf_ptr = (mm::phys_to_virt_ptr(table) as *mut u64).add(pt_idx);
    leaf_ptr.write_volatile((phys & SLPT_ADDR_MASK) | SLPT_READ | SLPT_WRITE);
    Ok(())
}

unsafe fn slpt_unmap_4kb(slpt_root: u64, use_3level: bool, iova: u64) {
    let mut table = slpt_root;
    let start_level = if use_3level { 3 } else { 4 };
    for level in (2..=start_level).rev() {
        let shift = 12 + (level - 1) * 9;
        let idx = ((iova >> shift) & 0x1FF) as usize;
        let entry = (mm::phys_to_virt_ptr(table) as *const u64)
            .add(idx)
            .read_volatile();
        if (entry & (SLPT_READ | SLPT_WRITE)) == 0 {
            return;
        }
        table = entry & SLPT_ADDR_MASK;
    }
    let pt_idx = ((iova >> 12) & 0x1FF) as usize;
    let leaf_ptr = (mm::phys_to_virt_ptr(table) as *mut u64).add(pt_idx);
    leaf_ptr.write_volatile(0);
}

unsafe fn ensure_bus_context_table(
    state: &mut IommuState,
    bus: u8,
    pass_through_default: bool,
) -> Option<u64> {
    let b = bus as usize;
    if b >= MAX_TRACKED_BUSES {
        return None;
    }
    if state.context_tables[b] != 0 {
        return Some(state.context_tables[b]);
    }
    let ctx_phys = alloc_zero_table()?;
    let aw_bits: u64 = if state.use_3level { 0b001 } else { 0b010 };
    if pass_through_default {
        let ctx_virt = mm::phys_to_virt_ptr(ctx_phys) as *mut u64;
        for dfn in 0..256usize {
            let lo = (0b10u64 << 2) | 1u64; // Present + Pass-Through (TT=10b)
            let hi = (1u64 << 8) | aw_bits;   // Domain 1 + AW
            ctx_virt.add(dfn * 2).write_volatile(lo);
            ctx_virt.add(dfn * 2 + 1).write_volatile(hi);
        }
    }
    let root_virt = mm::phys_to_virt_ptr(state.root_table) as *mut u64;
    root_virt.add(b * 2).write_volatile((ctx_phys & SLPT_ADDR_MASK) | 1);
    root_virt.add(b * 2 + 1).write_volatile(0);
    state.context_tables[b] = ctx_phys;
    Some(ctx_phys)
}

/// تهيئة محرك VT-d IOMMU استناداً إلى جدول ACPI `DMAR`
///
/// # Safety
/// يقرأ مسجلات MMIO لعتاد DRHD ويخصّص جداول صفحات فيزيائية أثناء مرحلة الإقلاع.
pub unsafe fn init() {
    let dmar: DmarInfo = acpi::get_dmar_info();
    if dmar.count == 0 {
        crate::serial_log!("[iommu] No ACPI DMAR/VT-d found — using physical DMA isolation\n");
        return;
    }

    for i in 0..dmar.count.min(MAX_DMAR_DRHDS) {
        DRHD_BASES[i].store(dmar.drhds[i].reg_base, Ordering::Release);
    }

    let root_table = match alloc_zero_table() {
        Some(f) => f,
        None => {
            crate::serial_log!("[iommu] ERR: no frame for VT-d root table\n");
            return;
        }
    };
    let slpt_root = match alloc_zero_table() {
        Some(f) => f,
        None => {
            mm::dealloc_frame(root_table);
            crate::serial_log!("[iommu] ERR: no frame for VT-d SLPT root\n");
            return;
        }
    };

    let mut state = IOMMU_STATE.lock();
    state.root_table = root_table;
    state.slpt_root = slpt_root;
    state.drhd_count = 0;

    let mut all_48b = true;
    let mut any_39b = true;
    let mut all_pt = true;

    for i in 0..dmar.count.min(MAX_DMAR_DRHDS) {
        let base = dmar.drhds[i].reg_base;
        let seg = dmar.drhds[i].segment;
        let inc_all = dmar.drhds[i].include_all;
        if base == 0 || (base & 0xFFF) != 0 || seg != 0 {
            continue;
        }
        crate::serial_log!(
            "[iommu] DRHD seg={} base={:#x} include_all={}\n",
            seg,
            base,
            inc_all as u8
        );
        let cap = mmio_read64(base, VTD_CAP_OFFSET);
        let ecap = mmio_read64(base, VTD_ECAP_OFFSET);
        let sagaw = (cap >> 8) & 0x1F;
        let sup_48 = (sagaw & (1 << 2)) != 0;
        let sup_39 = (sagaw & (1 << 1)) != 0;
        if !sup_48 { all_48b = false; }
        if !sup_39 { any_39b = false; }
        let sup_pt = (ecap & (1 << 6)) != 0;
        if !sup_pt { all_pt = false; }
        let iotlb_off = (((ecap >> 8) & 0x3FF) as usize) * 16;

        let idx = state.drhd_count;
        state.drhds[idx] = DrhdRuntime {
            reg_base: base,
            iotlb_off,
            active: true,
        };
        state.drhd_count += 1;
    }

    if state.drhd_count == 0 || (!all_48b && !any_39b) {
        crate::serial_log!("[iommu] WARN: DMAR found but DRHD SAGAW unsupported\n");
        return;
    }

    state.use_3level = !all_48b;
    for bus in 0..MAX_TRACKED_BUSES as u8 {
        let _ = ensure_bus_context_table(&mut state, bus, all_pt);
    }

    let mut activated = 0usize;
    for i in 0..state.drhd_count {
        let unit = state.drhds[i];
        mmio_write64(unit.reg_base, VTD_RTADDR_OFFSET, state.root_table);
        let cmd_cur = mmio_read32(unit.reg_base, VTD_GSTS_OFFSET) & (VTD_GSTS_TES | VTD_GSTS_RTPS);
        mmio_write32(unit.reg_base, VTD_GCMD_OFFSET, cmd_cur | VTD_GCMD_SRTP);
        if !wait_gsts(unit.reg_base, VTD_GSTS_RTPS, true) {
            continue;
        }
        invalidate_drhd(&unit);
        if all_pt {
            mmio_write32(unit.reg_base, VTD_GCMD_OFFSET, VTD_GCMD_TE);
            let _ = wait_gsts(unit.reg_base, VTD_GSTS_TES, true);
        }
        activated += 1;
    }

    if activated > 0 {
        state.initialized = true;
        state.translation_on = all_pt;
        IOMMU_ACTIVE.store(true, Ordering::Release);
        crate::serial_log!(
            "[iommu] VT-d active: {} DRHD(s), {}-level SLPT, haw={}, pt={}\n",
            activated,
            if state.use_3level { 3 } else { 4 },
            dmar.host_addr_width,
            all_pt
        );
    }
}

/// ربط جهاز PCI بـ `(bus, dev, func)` بنطاق الترجمة الصارم `Domain 1` (SLPT)
pub fn bind_pci_device(bus: u8, dev: u8, func: u8) -> bool {
    let mut state = IOMMU_STATE.lock();
    if !state.initialized {
        return false;
    }
    let slpt_root = state.slpt_root;
    let use_3level = state.use_3level;
    // SAFETY: `IOMMU_STATE` lock held; `state.root_table` is valid 4KB frame mapped via DPM.
    let ctx_phys = match unsafe { ensure_bus_context_table(&mut state, bus, false) } {
        Some(c) => c,
        None => return false,
    };
    let dfn = (((dev as usize) & 0x1F) << 3) | ((func as usize) & 0x07);
    let aw_bits: u64 = if use_3level { 0b001 } else { 0b010 };
    // TT = 0b00 (Strict Second-Level Translation via Domain 1 SLPT)
    let lo = (slpt_root & SLPT_ADDR_MASK) | 1u64;
    let hi = (1u64 << 8) | aw_bits;
    // SAFETY: `ctx_phys` is exclusively owned 4KB VT-d context table mapped via DPM.
    unsafe {
        let ctx_virt = mm::phys_to_virt_ptr(ctx_phys) as *mut u64;
        ctx_virt.add(dfn * 2).write_volatile(lo);
        ctx_virt.add(dfn * 2 + 1).write_volatile(hi);
        for i in 0..state.drhd_count {
            let u = state.drhds[i];
            invalidate_drhd(&u);
            if !state.translation_on {
                mmio_write32(u.reg_base, VTD_GCMD_OFFSET, VTD_GCMD_TE);
                let _ = wait_gsts(u.reg_base, VTD_GSTS_TES, true);
            }
        }
    }
    state.translation_on = true;
    true
}

/// ربط صفحات DMA في جدول SLPT للـ IOMMU مع مسح IOTLB
pub fn map_dma_pages(phys_base: u64, pages: usize) -> bool {
    if pages == 0 || (phys_base & 0xFFF) != 0 {
        return false;
    }
    let state = IOMMU_STATE.lock();
    if !state.initialized {
        return true;
    }
    for i in 0..pages {
        let addr = phys_base + (i as u64) * 4096;
        // SAFETY: Updating exclusively owned VT-d SLPT nodes/leaves reachable via DPM.
        if unsafe { slpt_map_4kb(state.slpt_root, state.use_3level, addr, addr) }.is_err() {
            for j in 0..i {
                let roll = phys_base + (j as u64) * 4096;
                // SAFETY: Rollback partial SLPT mappings on OOM.
                unsafe { slpt_unmap_4kb(state.slpt_root, state.use_3level, roll); }
            }
            return false;
        }
    }
    for i in 0..state.drhd_count {
        // SAFETY: Invalidating VT-d IOTLB on initialized DRHD register base.
        unsafe { invalidate_drhd(&state.drhds[i]); }
    }
    true
}

/// فك ربط صفحات DMA من جدول SLPT للـ IOMMU عند التحرير
pub fn unmap_dma_pages(phys_base: u64, pages: usize) {
    if pages == 0 || (phys_base & 0xFFF) != 0 {
        return;
    }
    let state = IOMMU_STATE.lock();
    if !state.initialized {
        return;
    }
    for i in 0..pages {
        let addr = phys_base + (i as u64) * 4096;
        // SAFETY: Removing stale DMA mappings from VT-d SLPT prior to freeing frames.
        unsafe { slpt_unmap_4kb(state.slpt_root, state.use_3level, addr); }
    }
    for i in 0..state.drhd_count {
        // SAFETY: Flushing IOTLB after DMA unmap on active DRHD units.
        unsafe { invalidate_drhd(&state.drhds[i]); }
    }
}
