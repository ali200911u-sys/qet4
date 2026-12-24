// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.


//! # Req #40 & Phase 3: Multi-Arch PCI / PCIe Configuration Space (ECAM MMIO + Legacy PIO Fallback)
//!
//! يدعم:
//!   1. **PCIe ECAM (ACPI MCFG / FDT `pci-host-ecam-generic`)**: قراءة وكتابة 4KB لكل وظيفة دون Port I/O.
//!   2. **Legacy PIO (0xCF8/0xCFC)**: fallback عبر `platform::legacy_pci_read32`/`write32` على PC فقط.
//!   3. **تعداد أجهزة PCI وBARs العام (`BAR0..BAR5`, 32-bit/64-bit)**: لتفويض أي جهاز (NVMe, xHCI, AHCI, NIC).

use core::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use qet4_abi::syscall::{UserPciBarInfo, UserPciDeviceInfo};
use qet4_sync::SpinlockIrq;

static PCI_LOCK: SpinlockIrq<()> = SpinlockIrq::new(());
static PCI_ECAM_BASE: AtomicU64 = AtomicU64::new(0);
static PCI_ECAM_START_BUS: AtomicU8 = AtomicU8::new(0);
static PCI_ECAM_END_BUS: AtomicU8 = AtomicU8::new(0);

pub const MAX_MMIO_BAR_SIZE: usize = 64 * 1024 * 1024;
pub const MAX_PCI_DEVICES: usize = 32;

struct PciRegistry {
    devices: [UserPciDeviceInfo; MAX_PCI_DEVICES],
    count: usize,
}

impl PciRegistry {
    const fn empty() -> Self {
        Self {
            devices: [UserPciDeviceInfo::zeroed(); MAX_PCI_DEVICES],
            count: 0,
        }
    }
}

static PCI_DEVICES: SpinlockIrq<PciRegistry> = SpinlockIrq::new(PciRegistry::empty());

pub fn set_ecam_base(phys_base: u64, start_bus: u8, end_bus: u8) {
    PCI_ECAM_START_BUS.store(start_bus, Ordering::Release);
    PCI_ECAM_END_BUS.store(end_bus, Ordering::Release);
    PCI_ECAM_BASE.store(phys_base, Ordering::Release);
}

#[inline]
pub fn has_ecam() -> bool {
    PCI_ECAM_BASE.load(Ordering::Acquire) != 0
}

#[inline]
pub fn ecam_range() -> (u64, u64) {
    let base = PCI_ECAM_BASE.load(Ordering::Acquire);
    if base == 0 {
        return (0, 0);
    }
    let s = PCI_ECAM_START_BUS.load(Ordering::Acquire) as u64;
    let e = PCI_ECAM_END_BUS.load(Ordering::Acquire) as u64;
    let buses = e.saturating_sub(s).saturating_add(1);
    (base, base.saturating_add(buses << 20))
}

#[inline]
fn ecam_ptr(bus: u8, device: u8, func: u8, offset: u16) -> Option<*mut u32> {
    let ecam = PCI_ECAM_BASE.load(Ordering::Acquire);
    if ecam == 0 || offset >= 4096 {
        return None;
    }
    let s = PCI_ECAM_START_BUS.load(Ordering::Acquire);
    let e = PCI_ECAM_END_BUS.load(Ordering::Acquire);
    if bus < s || bus > e {
        return None;
    }
    let bus_rel = (bus - s) as u64;
    let phys_off = (bus_rel << 20)
        | (((device as u64) & 0x1F) << 15)
        | (((func as u64) & 0x07) << 12)
        | ((offset as u64) & 0xFFC);
    Some(crate::mm::phys_to_virt_ptr(ecam + phys_off) as *mut u32)
}

pub fn pci_config_read32_ext(bus: u8, device: u8, func: u8, offset: u16) -> u32 {
    if let Some(ptr) = ecam_ptr(bus, device, func, offset) {
        // SAFETY: `ecam_ptr` derives a 4-byte-aligned ECAM MMIO address mapped via DPM for `(bus, dev, func, offset & 0xFFC)`.
        return unsafe { ptr.read_volatile() };
    }
    if offset >= 256 || !crate::platform::supports_port_io() {
        return 0xFFFF_FFFF;
    }
    let _guard = PCI_LOCK.lock();
    // SAFETY: Protected by `PCI_LOCK`; port 0xCF8/0xCFC access is guarded after `supports_port_io()` check.
    unsafe { crate::platform::legacy_pci_read32(bus, device, func, offset as u8) }
}

#[inline]
pub fn pci_config_read32(bus: u8, device: u8, func: u8, offset: u8) -> u32 {
    pci_config_read32_ext(bus, device, func, offset as u16)
}

pub fn pci_config_write32(bus: u8, device: u8, func: u8, offset: u16, val: u32) {
    if let Some(ptr) = ecam_ptr(bus, device, func, offset) {
        // SAFETY: `ecam_ptr` derives a valid aligned ECAM MMIO word mapped via DPM.
        unsafe { ptr.write_volatile(val); }
        return;
    }
    if offset >= 256 || !crate::platform::supports_port_io() {
        return;
    }
    let _guard = PCI_LOCK.lock();
    // SAFETY: Protected by `PCI_LOCK`; port 0xCF8/0xCFC write guarded by `supports_port_io()`.
    unsafe { crate::platform::legacy_pci_write32(bus, device, func, offset as u8, val); }
}

pub fn pci_read_vendor_device(bus: u8, device: u8, func: u8) -> (u16, u16) {
    let val = pci_config_read32(bus, device, func, 0x00);
    ((val & 0xFFFF) as u16, ((val >> 16) & 0xFFFF) as u16)
}

fn probe_pci_bars(bus: u8, dev: u8, func: u8, out_bars: &mut [UserPciBarInfo; 6]) -> u8 {
    let orig_cmd = pci_config_read32(bus, dev, func, 0x04);
    // تعطيل IO/MSE مؤقتاً أثناء قياس أحجام BARs لمنع تعارض فك الترميز على الناقل
    pci_config_write32(bus, dev, func, 0x04, orig_cmd & !0x0003);

    let mut count = 0u8;
    let mut i = 0usize;
    while i < 6 {
        let off = 0x10u16 + (i as u16) * 4;
        let orig_lo = pci_config_read32_ext(bus, dev, func, off);
        if orig_lo == 0 || orig_lo == 0xFFFF_FFFF {
            i += 1;
            continue;
        }
        let is_io = (orig_lo & 0x1) != 0;
        let is_64 = !is_io && (((orig_lo >> 1) & 0x3) == 2) && i < 5;

        pci_config_write32(bus, dev, func, off, 0xFFFF_FFFF);
        let mask_lo = pci_config_read32_ext(bus, dev, func, off);
        pci_config_write32(bus, dev, func, off, orig_lo);

        if is_64 {
            let orig_hi = pci_config_read32_ext(bus, dev, func, off + 4);
            pci_config_write32(bus, dev, func, off + 4, 0xFFFF_FFFF);
            let mask_hi = pci_config_read32_ext(bus, dev, func, off + 4);
            pci_config_write32(bus, dev, func, off + 4, orig_hi);

            let base = ((orig_hi as u64) << 32) | ((orig_lo as u64) & !0xFu64);
            let mask = ((mask_hi as u64) << 32) | ((mask_lo as u64) & !0xFu64);
            let size = (!mask).wrapping_add(1);
            if base != 0 && mask != 0 && size != 0 && size <= (1u64 << 32) && (count as usize) < 6 {
                out_bars[count as usize] = UserPciBarInfo {
                    base,
                    size,
                    is_64bit: 1,
                    is_io: 0,
                    _pad: [0; 6],
                };
                count += 1;
            }
            i += 2;
        } else {
            let mask_val = if is_io { (mask_lo & !0x3) as u64 | 0xFFFF_FFFF_0000_0000 } else { (mask_lo & !0xF) as u64 | 0xFFFF_FFFF_0000_0000 };
            let base = if is_io { (orig_lo & !0x3) as u64 } else { (orig_lo & !0xF) as u64 };
            let size = (!mask_val).wrapping_add(1);
            if base != 0 && mask_lo != 0 && size != 0 && size <= (1u64 << 32) && (count as usize) < 6 {
                out_bars[count as usize] = UserPciBarInfo {
                    base,
                    size,
                    is_64bit: 0,
                    is_io: if is_io { 1 } else { 0 },
                    _pad: [0; 6],
                };
                count += 1;
            }
            i += 1;
        }
    }

    pci_config_write32(bus, dev, func, 0x04, orig_cmd);
    count
}

/// مسح ناقل PCI/PCIe وتسجيل كافة الأجهزة والـ BARs المكتشفة مباشرة دون مصفوفات مكدس كبيرة
pub fn scan_pci_bus() {
    let start_bus = if has_ecam() { PCI_ECAM_START_BUS.load(Ordering::Acquire) } else { 0 };
    let max_bus_bound = if has_ecam() {
        PCI_ECAM_END_BUS.load(Ordering::Acquire).min(15)
    } else {
        7
    };
    let has_iommu = crate::platform::has_iommu() as u8;

    PCI_DEVICES.lock().count = 0;

    let mut total = 0usize;
    'scan: for bus in start_bus..=max_bus_bound {
        for dev in 0u8..32 {
            let (v0, _) = pci_read_vendor_device(bus, dev, 0);
            if v0 == 0xFFFF {
                continue;
            }
            let hdr0 = ((pci_config_read32(bus, dev, 0, 0x0C) >> 16) & 0xFF) as u8;
            let max_func = if (hdr0 & 0x80) != 0 { 8u8 } else { 1u8 };

            for func in 0..max_func {
                let (vendor_id, device_id) = pci_read_vendor_device(bus, dev, func);
                if vendor_id == 0xFFFF {
                    continue;
                }
                let hdr_type = ((pci_config_read32(bus, dev, func, 0x0C) >> 16) & 0x7F) as u8;
                let class_rev = pci_config_read32(bus, dev, func, 0x08);
                let class_code = (class_rev >> 24) as u8;
                let subclass   = (class_rev >> 16) as u8;
                let prog_if    = (class_rev >> 8) as u8;
                let irq_reg    = pci_config_read32(bus, dev, func, 0x3C);
                let irq_line   = (irq_reg & 0xFF) as u8;
                let irq_pin    = ((irq_reg >> 8) & 0xFF) as u8;

                let mut bars = [UserPciBarInfo::zeroed(); 6];
                let bar_count = if hdr_type == 0 {
                    probe_pci_bars(bus, dev, func, &mut bars)
                } else {
                    0
                };

                let entry = UserPciDeviceInfo {
                    segment: 0,
                    bus,
                    device: dev,
                    func,
                    class_code,
                    subclass,
                    prog_if,
                    vendor_id,
                    device_id,
                    irq_line,
                    irq_pin,
                    bar_count,
                    has_iommu,
                    bars,
                };

                {
                    let mut reg = PCI_DEVICES.lock();
                    if reg.count >= MAX_PCI_DEVICES {
                        break 'scan;
                    }
                    let idx = reg.count;
                    reg.devices[idx] = entry;
                    reg.count += 1;
                    total = reg.count;
                }

                if bar_count > 0 {
                    crate::serial_log!(
                        "[pci] {:02x}:{:02x}.{} {:04x}:{:04x} class={:02x}.{:02x}.{:02x} bar0={:#x} ({}KB) irq={}\n",
                        bus, dev, func, vendor_id, device_id, class_code, subclass, prog_if,
                        bars[0].base, bars[0].size / 1024, irq_line
                    );
                }
            }
        }
    }

    crate::serial_log!("[pci] enumerated {} device function(s) (ecam={})\n", total, has_ecam());
}

pub fn device_count() -> usize {
    PCI_DEVICES.lock().count
}

pub fn get_device(idx: usize) -> Option<UserPciDeviceInfo> {
    let reg = PCI_DEVICES.lock();
    if idx < reg.count {
        Some(reg.devices[idx])
    } else {
        None
    }
}

pub fn for_each_mmio_bar(mut f: impl FnMut(u64, u8, u8)) {
    let reg = PCI_DEVICES.lock();
    for d in &reg.devices[..reg.count] {
        // استثناء الجسور (0x06) عند التفويض مع السماح لبطاقات العرض فقط إذا خُوِّلت عبر FB
        for b in &d.bars[..d.bar_count as usize] {
            if b.is_io == 0 && b.base >= 0x200_0000 {
                f(b.base & !0xFFFu64, d.irq_line, d.class_code);
            }
        }
    }
}

pub fn is_valid_mmio_bar(bar_paddr: u64, size: usize) -> bool {
    if size == 0 || size > MAX_MMIO_BAR_SIZE { return false; }
    if bar_paddr < 0x200_0000 { return false; }
    let bar_end = match bar_paddr.checked_add(size as u64) {
        Some(e) => e,
        None => return false,
    };
    if crate::platform::is_protected_mmio(bar_paddr, bar_end) { return false; }
    if crate::mm::is_ram_range(bar_paddr, bar_end) { return false; }
    if bar_paddr >= 0x80_0000_0000 { return false; }

    let reg = PCI_DEVICES.lock();
    if reg.count > 0 {
        for d in &reg.devices[..reg.count] {
            for b in &d.bars[..d.bar_count as usize] {
                if b.is_io == 0 && b.base != 0 {
                    let b_start = b.base & !0xFFFu64;
                    let b_end = b.base.saturating_add(b.size).saturating_add(0xFFF) & !0xFFFu64;
                    if bar_paddr >= b_start && bar_end <= b_end {
                        return true;
                    }
                }
            }
        }
        return false;
    }
    true
}

pub fn find_device_by_bdf(bus: u8, device: u8, func: u8) -> Option<UserPciDeviceInfo> {
    let reg = PCI_DEVICES.lock();
    reg.devices[..reg.count]
        .iter()
        .find(|d| d.bus == bus && d.device == device && d.func == func)
        .copied()
}

/// Enable Bus Master (bit 2) and Memory Space (bit 1) in PCI Command register (offset 0x04).
pub fn ctrl_enable_bus_master(bus: u8, device: u8, func: u8) -> u16 {
    let reg04 = pci_config_read32(bus, device, func, 0x04);
    let new_cmd = ((reg04 & 0xFFFF) | 0x0006) as u16;
    pci_config_write32(bus, device, func, 0x04, new_cmd as u32);
    (pci_config_read32(bus, device, func, 0x04) & 0xFFFF) as u16
}

/// Set Interrupt Disable (bit 10 = 0x0400) in PCI Command register to suppress legacy INTx.
pub fn ctrl_disable_intx(bus: u8, device: u8, func: u8) -> u16 {
    let reg04 = pci_config_read32(bus, device, func, 0x04);
    let new_cmd = ((reg04 & 0xFFFF) | 0x0400) as u16;
    pci_config_write32(bus, device, func, 0x04, new_cmd as u32);
    (pci_config_read32(bus, device, func, 0x04) & 0xFFFF) as u16
}

#[cfg(target_arch = "x86_64")]
static ALLOCATED_MSI_MASK: core::sync::atomic::AtomicU16 =
    core::sync::atomic::AtomicU16::new(0);

#[cfg(target_arch = "x86_64")]
fn reserve_msi_vector(preferred: u64) -> Result<u8, u64> {
    let preferred_slot = if preferred == 0 {
        None
    } else if (64..=79).contains(&preferred) {
        Some((preferred - 64) as usize)
    } else if (32..=47).contains(&preferred) {
        Some((preferred - 32) as usize)
    } else {
        return Err(qet4_abi::errno::err(qet4_abi::errno::EINVAL));
    };

    loop {
        let cur = ALLOCATED_MSI_MASK.load(Ordering::Acquire);
        let slot = match preferred_slot {
            Some(s) => s,
            None => match (0..16usize).find(|&i| (cur & (1u16 << i)) == 0) {
                Some(s) => s,
                None => return Err(qet4_abi::errno::err(qet4_abi::errno::ENOSPC)),
            },
        };
        let next = cur | (1u16 << slot);
        if ALLOCATED_MSI_MASK
            .compare_exchange(cur, next, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return Ok(64 + slot as u8);
        }
    }
}

/// Walk PCI Capability list to program MSI (cap ID 0x05) targeting LAPIC BSP + IDT vector `64..=79`.
pub fn ctrl_alloc_msi(bus: u8, device: u8, func: u8, preferred_vec: u64) -> Result<u8, u64> {
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (bus, device, func, preferred_vec);
        Err(qet4_abi::errno::err(qet4_abi::errno::ENOTSUP))
    }

    #[cfg(target_arch = "x86_64")]
    {
        let status = (pci_config_read32(bus, device, func, 0x04) >> 16) as u16;
        if (status & (1 << 4)) == 0 {
            return Err(qet4_abi::errno::err(qet4_abi::errno::ENOTSUP));
        }

        let mut cap_ptr = (pci_config_read32(bus, device, func, 0x34) & 0xFC) as u8;
        let mut found_off: Option<u8> = None;
        for _ in 0..48 {
            if cap_ptr < 0x40 {
                break;
            }
            let hdr = pci_config_read32(bus, device, func, cap_ptr);
            let cap_id = (hdr & 0xFF) as u8;
            if cap_id == 0x05 {
                found_off = Some(cap_ptr);
                break;
            }
            cap_ptr = ((hdr >> 8) & 0xFC) as u8;
        }
        let Some(off) = found_off else {
            return Err(qet4_abi::errno::err(qet4_abi::errno::ENOTSUP));
        };

        let vector = reserve_msi_vector(preferred_vec)?;
        let hdr = pci_config_read32(bus, device, func, off);
        let msg_ctrl = (hdr >> 16) as u16;
        let is_64 = (msg_ctrl & (1 << 7)) != 0;

        // Physical destination mode to LAPIC BSP (0xFEE0_0000); fixed delivery vector in lower 8 bits.
        pci_config_write32(bus, device, func, off as u16 + 0x04, 0xFEE0_0000);
        if is_64 {
            pci_config_write32(bus, device, func, off as u16 + 0x08, 0);
            pci_config_write32(bus, device, func, off as u16 + 0x0C, vector as u32);
        } else {
            pci_config_write32(bus, device, func, off as u16 + 0x08, vector as u32);
        }

        // Disable legacy INTx + ensure Memory Space & Bus Master active, then enable MSI (1 vector).
        let _ = ctrl_disable_intx(bus, device, func);
        let _ = ctrl_enable_bus_master(bus, device, func);
        let updated_ctrl = ((msg_ctrl & !0x0070) | 0x0001) as u32;
        pci_config_write32(bus, device, func, off as u16, (hdr & 0xFFFF) | (updated_ctrl << 16));
        Ok(vector)
    }
}

