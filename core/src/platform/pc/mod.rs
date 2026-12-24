// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! PC / x86_64 Platform Layer (Board, Firmware, Chipset, Legacy Buses)
//!
//! مفصول كلياً عن مجلد المعالج `core/src/arch/x86_64/` لتقليص كود المعالج:
//!   - ACPI MADT / FADT / Reboot / Shutdown
//!   - Local APIC + I/O APIC + Legacy PIC 8259 + PIT 8254
//!   - Serial COM1 (0x3F8) + PS/2 Keyboard (0x60/0x64) + Port I/O


pub mod acpi;
pub mod apic;
pub mod io;
pub mod ioapic;
pub mod iommu;
pub mod pic;
pub mod serial;
pub mod time;
pub mod vga_output;

pub use vga_output::VgaTextOutput as EarlyConsole;
pub use serial::Serial as EarlySerial;

/// نطاقات MMIO/ISA الثابتة المحمية في معمارية PC (تُحجز من PMM)
pub const RESERVED_MMIO_RANGES: &[(u64, u64)] = &[
    (0x000A_0000, 0x0010_0000), // Legacy VGA + BIOS ROM area
    (0xE000_0000, 0xF000_0000), // PCI Hole / GPU Framebuffer MMIO
    (0xFEC0_0000, 0xFED0_0000), // I/O APIC registers
    (0xFEE0_0000, 0xFEF0_0000), // Local APIC registers
    (0xFFF0_0000, 0x1_0000_0000), // Firmware/SPI ROM Top Area
];

/// إخماد متحكم PIC 8259 القديم قبل الانتقال إلى I/O APIC
pub unsafe fn disable_legacy_pic() {
    use io::outb;
    outb(0x20, 0x11);
    outb(0xA0, 0x11);
    outb(0x21, 0x20);
    outb(0xA1, 0x28);
    outb(0x21, 0x04);
    outb(0xA1, 0x02);
    outb(0x21, 0x01);
    outb(0xA1, 0x01);
    outb(0x21, 0xFF);
    outb(0xA1, 0xFF);
}

pub unsafe fn early_init() {
    serial::Serial::init();
}

pub unsafe fn init_interrupt_controllers(acpi_rsdp: u64) {
    apic::init_local_apic();
    if acpi_rsdp != 0 {
        let madt = acpi::parse_madt(acpi_rsdp);
        apic::set_lapic_base(madt.lapic_base);
        ioapic::set_ioapic_base(madt.ioapic_base);
        crate::serial_log!("[qet4] LAPIC base={:#x}, IOAPIC base={:#x}\n",
                           madt.lapic_base, madt.ioapic_base);
        crate::serial_log!("[qet4] MADT overrides: {}\n", madt.override_count);
        let pw = acpi::get_power_info();
        crate::serial_log!("[qet4] ACPI PM1a_CNT={:#x} RESET_REG={:#x}\n",
                           pw.pm1a_cnt, pw.reset_reg_addr);
        *acpi::CACHED_MADT.lock() = Some(madt);

        let mcfg = acpi::get_mcfg_info();
        if mcfg.count > 0 {
            let e0 = mcfg.entries[0];
            crate::drivers::pci::set_ecam_base(e0.base_addr, e0.start_bus, e0.end_bus);
            crate::serial_log!(
                "[qet4] ACPI MCFG PCIe ECAM seg={} bus={}..{} base={:#x}\n",
                e0.segment, e0.start_bus, e0.end_bus, e0.base_addr
            );
        }
    }
    iommu::init();
    crate::drivers::pci::scan_pci_bus();
    ioapic::init();
    crate::serial_log!("[qet4] I/O APIC ready (PIC 8259 disabled)\n");
    apic::init_apic_timer();
    crate::serial_log!("[qet4] APIC Timer ready (PIT replaced)\n");
}

pub unsafe fn hardware_reboot() -> ! {
    use acpi::get_power_info;
    crate::serial_log!("[reboot] Hardware reboot initiated\n");
    let pw = get_power_info();
    if pw.reset_space == 1 && pw.reset_reg_addr != 0 {
        io::outb(pw.reset_reg_addr as u16, pw.reset_value);
        for _ in 0..1000 { crate::arch::spin_hint(); }
    }
    let mut tries = 0u32;
    while io::inb(0x64) & 0x02 != 0 && tries <= 100_000 {
        tries += 1;
        crate::arch::spin_hint();
    }
    io::outb(0x64, 0xFE);
    loop { crate::arch::halt(); }
}

pub unsafe fn hardware_poweroff() -> ! {
    use acpi::get_power_info;
    crate::serial_log!("[poweroff] ACPI S5 shutdown initiated\n");
    let pw = get_power_info();
    if pw.pm1a_cnt != 0 {
        let val = pw.slp_typa | (1 << 13);
        io::outw(pw.pm1a_cnt as u16, val);
        if pw.pm1b_cnt != 0 {
            io::outw(pw.pm1b_cnt as u16, val);
        }
        for _ in 0..1_000_000 { crate::arch::spin_hint(); }
    }
    io::outw(0x604, 0x2000); // QEMU ISA exit fallback
    loop { crate::arch::halt(); }
}

/// ربط كل منفذ مسموح به بهدف القدرة الخاص به (عزل PS/2 عن PCI عن Serial)
#[inline(always)]
pub const fn io_port_cap_target(port: u16) -> Option<u64> {
    match port {
        0x60 | 0x64   => Some(0x60),
        0x61          => Some(0x61),
        0x70 | 0x71   => Some(0x70),
        0xCF8..=0xCFF => Some(0xCF8),
        0x3F8..=0x3FF => Some(0x3F8),
        _             => None,
    }
}

const PCI_CONFIG_ADDRESS: u16 = 0xCF8;
const PCI_CONFIG_DATA:    u16 = 0xCFC;

#[inline(always)]
const fn pci_cfg_addr(bus: u8, dev: u8, func: u8, offset: u8) -> u32 {
    0x8000_0000u32
        | ((bus as u32) << 16)
        | (((dev as u32) & 0x1F) << 11)
        | (((func as u32) & 0x07) << 8)
        | ((offset as u32) & 0xFC)
}

#[inline(always)]
pub unsafe fn legacy_pci_read32(bus: u8, dev: u8, func: u8, offset: u8) -> u32 {
    io::outl(PCI_CONFIG_ADDRESS, pci_cfg_addr(bus, dev, func, offset));
    io::inl(PCI_CONFIG_DATA)
}

#[inline(always)]
pub unsafe fn legacy_pci_write32(bus: u8, dev: u8, func: u8, offset: u8, val: u32) {
    io::outl(PCI_CONFIG_ADDRESS, pci_cfg_addr(bus, dev, func, offset));
    io::outl(PCI_CONFIG_DATA, val);
}
