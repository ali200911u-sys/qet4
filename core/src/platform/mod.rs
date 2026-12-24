// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! Platform Abstraction Layer (Firmware, Buses, Interrupt Controllers, Legacy I/O).
//!
//! يفصل العتاد الخاص باللوحة والمنصة (ACPI/FDT، APIC/GIC/PLIC، PCI/ISA، Serial/PS2)
//! عن مجلد المعالج `core/src/arch/<cpu>/` وعن صميم النواة.


#[cfg(not(target_arch = "x86_64"))]
pub mod fdt;

#[cfg(target_arch = "x86_64")]
pub mod pc;

#[cfg(not(target_arch = "x86_64"))]
pub mod generic;

#[cfg(target_arch = "x86_64")]
pub use pc::{EarlyConsole, EarlySerial};
#[cfg(not(target_arch = "x86_64"))]
pub use generic::{EarlyConsole, EarlySerial};

use crate::hal::boot::BootInfo;

pub unsafe fn early_init() {
    #[cfg(target_arch = "x86_64")]
    pc::early_init();
    #[cfg(not(target_arch = "x86_64"))]
    generic::early_init();
}

pub unsafe fn init_platform(boot: &BootInfo) {
    #[cfg(target_arch = "x86_64")]
    {
        pc::init_interrupt_controllers(boot.acpi_rsdp);
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        generic::init_platform(boot);
    }
}

#[inline(always)]
pub unsafe fn raw_serial_write_byte(b: u8) {
    #[cfg(target_arch = "x86_64")]
    pc::io::outb(0x3F8, b);
    #[cfg(not(target_arch = "x86_64"))]
    generic::Serial::write_byte(b);
}

#[inline(always)]
pub unsafe fn serial_write_bytes(data: &[u8]) {
    let _guard = SERIAL_LOCK.lock();
    EarlySerial::write_bytes(data);
}

static SERIAL_LOCK: crate::sync::SpinlockIrq<()> = crate::sync::SpinlockIrq::new(());

#[inline(always)]
pub fn with_serial_lock<F: FnOnce(&mut EarlySerial)>(f: F) {
    let _guard = SERIAL_LOCK.lock();
    let mut serial = EarlySerial;
    f(&mut serial);
}

#[inline(always)]
pub unsafe fn mask_irq(irq: u8) {
    #[cfg(target_arch = "x86_64")]
    pc::ioapic::mask_irq(irq);
    #[cfg(not(target_arch = "x86_64"))]
    generic::mask_irq(irq);
}

#[inline(always)]
pub unsafe fn unmask_irq(irq: u8) {
    #[cfg(target_arch = "x86_64")]
    pc::ioapic::unmask_irq(irq);
    #[cfg(not(target_arch = "x86_64"))]
    generic::unmask_irq(irq);
}

#[inline(always)]
pub unsafe fn send_eoi() {
    #[cfg(target_arch = "x86_64")]
    pc::apic::send_eoi();
    #[cfg(not(target_arch = "x86_64"))]
    generic::send_eoi();
}

#[cfg(target_arch = "x86_64")]
#[inline(always)]
pub fn smp_online_count() -> usize {
    crate::arch::x86_64::smp::online_count()
}

#[inline(always)]
pub unsafe fn broadcast_reschedule() {
    #[cfg(target_arch = "x86_64")]
    {
        if smp_online_count() > 0 {
            pc::apic::broadcast_reschedule();
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    generic::broadcast_reschedule();
}

#[inline(always)]
pub unsafe fn broadcast_tlb_flush() {
    #[cfg(target_arch = "x86_64")]
    {
        if smp_online_count() > 0 {
            pc::apic::broadcast_tlb_flush();
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    generic::broadcast_tlb_flush();
}

pub unsafe fn hardware_reboot() -> ! {
    #[cfg(target_arch = "x86_64")]
    pc::hardware_reboot();
    #[cfg(not(target_arch = "x86_64"))]
    generic::hardware_reboot();
}

pub unsafe fn hardware_poweroff() -> ! {
    #[cfg(target_arch = "x86_64")]
    pc::hardware_poweroff();
    #[cfg(not(target_arch = "x86_64"))]
    generic::hardware_poweroff();
}

pub const fn supports_port_io() -> bool {
    cfg!(target_arch = "x86_64")
}

#[inline(always)]
pub unsafe fn port_in8(port: u16) -> u8 {
    #[cfg(target_arch = "x86_64")]
    { pc::io::inb(port) }
    #[cfg(not(target_arch = "x86_64"))]
    { let _ = port; 0 }
}

#[inline(always)]
pub unsafe fn port_in16(port: u16) -> u16 {
    #[cfg(target_arch = "x86_64")]
    { pc::io::inw(port) }
    #[cfg(not(target_arch = "x86_64"))]
    { let _ = port; 0 }
}

#[inline(always)]
pub unsafe fn port_in32(port: u16) -> u32 {
    #[cfg(target_arch = "x86_64")]
    { pc::io::inl(port) }
    #[cfg(not(target_arch = "x86_64"))]
    { let _ = port; 0 }
}

#[inline(always)]
pub unsafe fn port_out8(port: u16, val: u8) {
    #[cfg(target_arch = "x86_64")]
    pc::io::outb(port, val);
    #[cfg(not(target_arch = "x86_64"))]
    { let _ = (port, val); }
}

#[inline(always)]
pub unsafe fn port_out16(port: u16, val: u16) {
    #[cfg(target_arch = "x86_64")]
    pc::io::outw(port, val);
    #[cfg(not(target_arch = "x86_64"))]
    { let _ = (port, val); }
}

#[inline(always)]
pub unsafe fn port_out32(port: u16, val: u32) {
    #[cfg(target_arch = "x86_64")]
    pc::io::outl(port, val);
    #[cfg(not(target_arch = "x86_64"))]
    { let _ = (port, val); }
}

pub fn reserved_mmio_ranges() -> &'static [(u64, u64)] {
    #[cfg(target_arch = "x86_64")]
    { pc::RESERVED_MMIO_RANGES }
    #[cfg(not(target_arch = "x86_64"))]
    { generic::RESERVED_MMIO_RANGES }
}

pub fn is_protected_mmio(start: u64, end: u64) -> bool {
    let (ecam_start, ecam_end) = crate::drivers::pci::ecam_range();
    if ecam_start != 0 && start < ecam_end && end > ecam_start {
        return true;
    }
    #[cfg(target_arch = "x86_64")]
    {
        const APIC_BLOCK_START: u64 = 0xFEC0_0000;
        const APIC_BLOCK_END:   u64 = 0xFEF0_0000;
        if start < APIC_BLOCK_END && end > APIC_BLOCK_START {
            return true;
        }
        if pc::iommu::is_iommu_reg_mmio(start, end) {
            return true;
        }
        false
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

#[inline(always)]
pub fn is_interactive_irq(irq: u8) -> bool {
    #[cfg(target_arch = "x86_64")]
    { irq == 1 || irq == 12 }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = irq;
        false
    }
}

#[inline(always)]
pub const fn io_port_cap_target(port: u16) -> Option<u64> {
    #[cfg(target_arch = "x86_64")]
    { pc::io_port_cap_target(port) }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = port;
        None
    }
}

/// تردد مؤقت الدقة بالهرتز (TSC على x86_64 أو المؤقت المعماري العام)
#[inline]
pub fn timer_freq_hz() -> u64 {
    #[cfg(target_arch = "x86_64")]
    { pc::time::tsc_khz().saturating_mul(1_000).max(1) }
    #[cfg(not(target_arch = "x86_64"))]
    { generic::timer_freq_hz() }
}

static BOOT_CLOCK_BASE: core::sync::atomic::AtomicU64 =
    core::sync::atomic::AtomicU64::new(0);

/// تثبيت خط الأساس للساعة الرتيبة بعد معايرة مؤقت المنصة
pub fn init_monotonic_clock() {
    BOOT_CLOCK_BASE.store(crate::arch::read_timestamp(), core::sync::atomic::Ordering::Release);
}

/// الزمن الرتيب بالنانوثانية منذ إقلاع النواة (خالي من الحسابات العشرية)
#[inline]
pub fn monotonic_ns() -> u64 {
    let base = BOOT_CLOCK_BASE.load(core::sync::atomic::Ordering::Acquire);
    let now = crate::arch::read_timestamp();
    let delta = if now >= base { now - base } else { 0 };
    let freq = timer_freq_hz().max(1) as u128;
    ((delta as u128).saturating_mul(1_000_000_000) / freq) as u64
}

static BOOT_INFO_SNAPSHOT: crate::sync::SpinlockIrq<qet4_abi::syscall::UserBootInfo> =
    crate::sync::SpinlockIrq::new(qet4_abi::syscall::UserBootInfo::zeroed());

/// حفظ نسخة مقروءة فقط من بيانات الإقلاع لتزويد فضاء المستخدم الآمن عبر `SYS_GET_BOOT_INFO`
pub fn set_boot_info_snapshot(boot: &crate::hal::boot::BootInfo) {
    use qet4_abi::boot::{ABI_VERSION, MemoryKind};
    use qet4_abi::syscall::{USER_BOOT_CMDLINE_MAX, USER_BOOT_MAGIC, UserBootInfo};

    let mut total_ram = 0u64;
    let mut usable_ram = 0u64;
    for r in boot.regions() {
        total_ram = total_ram.saturating_add(r.length);
        if r.kind() == Some(MemoryKind::Free) {
            usable_ram = usable_ram.saturating_add(r.length);
        }
    }

    let mut snap = UserBootInfo::zeroed();
    snap.magic = USER_BOOT_MAGIC;
    snap.abi_version = ABI_VERSION;
    snap.cpu_count = (crate::arch::cpu_count().max(boot.uefi_cpu_count as usize).max(1)) as u32;
    snap.total_ram_bytes = total_ram;
    snap.usable_ram_bytes = usable_ram;
    snap.timer_freq_hz = timer_freq_hz();
    snap.boot_time_ns = monotonic_ns();
    snap.initrd_base = if boot.initrd_start != 0 && boot.initrd_size != 0 {
        qet4_abi::layout::USER_INITRD_BASE
    } else {
        0
    };
    snap.initrd_size = boot.initrd_size;
    snap.dtb_phys = boot.dtb_phys;
    snap.rsdp_phys = boot.acpi_rsdp;
    snap.fb_present = if boot.fb_present != 0 { 1 } else { 0 };

    if boot.cmdline_addr != 0 && boot.cmdline_len != 0 {
        let len = (boot.cmdline_len as usize).min(USER_BOOT_CMDLINE_MAX);
        let ptr = if boot.cmdline_addr < crate::mm::layout::KERNEL_DPM_BASE {
            crate::mm::phys_to_virt_ptr(boot.cmdline_addr) as *const u8
        } else {
            boot.cmdline_addr as *const u8
        };
        // SAFETY: Validated non-zero cmdline range mapped in DPM/higher-half for `len <= 256` bytes.
        let src = unsafe { core::slice::from_raw_parts(ptr, len) };
        snap.cmdline[..len].copy_from_slice(src);
        snap.cmdline_len = len as u32;
    }

    *BOOT_INFO_SNAPSHOT.lock() = snap;
}

/// قراءة معلومات الإقلاع؛ تُصفّر `rsdp_phys`/`dtb_phys` للعمليات غير المميزة لحماية العناوين الفيزيائية
pub fn boot_info_snapshot(include_hw_addrs: bool) -> qet4_abi::syscall::UserBootInfo {
    let mut info = *BOOT_INFO_SNAPSHOT.lock();
    info.boot_time_ns = monotonic_ns();
    if !include_hw_addrs {
        info.dtb_phys = 0;
        info.rsdp_phys = 0;
    }
    info
}

#[inline(always)]
pub unsafe fn legacy_pci_read32(bus: u8, dev: u8, func: u8, offset: u8) -> u32 {
    #[cfg(target_arch = "x86_64")]
    { pc::legacy_pci_read32(bus, dev, func, offset) }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (bus, dev, func, offset);
        0xFFFF_FFFF
    }
}

#[inline(always)]
pub unsafe fn legacy_pci_write32(bus: u8, dev: u8, func: u8, offset: u8, val: u32) {
    #[cfg(target_arch = "x86_64")]
    { pc::legacy_pci_write32(bus, dev, func, offset, val); }
    #[cfg(not(target_arch = "x86_64"))]
    { let _ = (bus, dev, func, offset, val); }
}

#[inline]
pub fn has_iommu() -> bool {
    #[cfg(target_arch = "x86_64")]
    { pc::iommu::has_iommu() }
    #[cfg(not(target_arch = "x86_64"))]
    { false }
}

#[inline]
pub fn iommu_bind_pci_device(bus: u8, dev: u8, func: u8) -> bool {
    #[cfg(target_arch = "x86_64")]
    { pc::iommu::bind_pci_device(bus, dev, func) }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (bus, dev, func);
        false
    }
}

#[inline]
pub fn iommu_map_dma(phys_base: u64, pages: usize) -> bool {
    #[cfg(target_arch = "x86_64")]
    { pc::iommu::map_dma_pages(phys_base, pages) }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = (phys_base, pages);
        true
    }
}

#[inline]
pub fn iommu_unmap_dma(phys_base: u64, pages: usize) {
    #[cfg(target_arch = "x86_64")]
    { pc::iommu::unmap_dma_pages(phys_base, pages); }
    #[cfg(not(target_arch = "x86_64"))]
    { let _ = (phys_base, pages); }
}
