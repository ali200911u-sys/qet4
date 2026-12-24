// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! Generic FDT / MMIO Platform Layer (ARM64 / RISC-V / Embedded).
//!
//! يكتشف العتاد ديناميكياً من `BootInfo.dtb_phys` (UART، GIC/PLIC، PCIe ECAM، الذاكرة)
//! ويوفر بدائيات الإخراج وإدارة المقاطعات وإعادة التشغيل دون أي افتراض لعتاد PC/ISA.


use core::fmt;
#[cfg(target_arch = "aarch64")]
use core::sync::atomic::AtomicBool;
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use crate::hal::{Color as HalColor, TextOutput};
use crate::hal::boot::BootInfo;
use super::fdt::{self, IntcKind, MAX_FDT_CPUS, UartKind};

static UART_BASE:       AtomicU64 = AtomicU64::new(0);
static UART_KIND:       AtomicU8  = AtomicU8::new(0); // 1=PL011, 2=NS16550
static INTC_BASE:       AtomicU64 = AtomicU64::new(0); // GICD or PLIC
static INTC_BASE2:      AtomicU64 = AtomicU64::new(0); // GICC (v2) or GICR (v3)
static INTC_KIND:       AtomicU8  = AtomicU8::new(0); // 1=GICv2, 2=GICv3, 3=PLIC
static TIMEBASE_HZ:     AtomicU32 = AtomicU32::new(10_000_000);
static LAST_ACKED_IRQ:  AtomicU32 = AtomicU32::new(0);
static FDT_CPU_COUNT:   AtomicUsize = AtomicUsize::new(1);
#[cfg(target_arch = "aarch64")]
static PSCI_USE_SMC:    AtomicBool  = AtomicBool::new(false);
static FDT_CPU_IDS:     [AtomicU64; MAX_FDT_CPUS] = [
    AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0),
    AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0),
];

/// لا ثقوب ISA/VGA صلبة على الأنظمة المعتمدة على DeviceTree
pub const RESERVED_MMIO_RANGES: &[(u64, u64)] = &[];

#[inline]
pub fn discovered_cpu_count() -> usize {
    FDT_CPU_COUNT.load(Ordering::Acquire).max(1)
}

#[inline]
pub fn discovered_cpu_id(idx: usize) -> Option<u64> {
    if idx < FDT_CPU_COUNT.load(Ordering::Acquire) && idx < MAX_FDT_CPUS {
        Some(FDT_CPU_IDS[idx].load(Ordering::Acquire))
    } else {
        None
    }
}

#[cfg(target_arch = "aarch64")]
#[inline]
pub fn psci_use_smc() -> bool {
    PSCI_USE_SMC.load(Ordering::Acquire)
}

#[inline]
fn dpm_virt(phys: u64) -> u64 {
    if phys == 0 { return 0; }
    if phys < crate::mm::layout::KERNEL_DPM_BASE {
        crate::mm::layout::KERNEL_DPM_BASE + phys
    } else {
        phys
    }
}

pub unsafe fn early_init() {
    #[cfg(target_arch = "aarch64")]
    if UART_BASE.load(Ordering::Relaxed) == 0 {
        UART_BASE.store(0x0900_0000, Ordering::Relaxed); // QEMU virt PL011
        UART_KIND.store(1, Ordering::Relaxed);
    }
    #[cfg(target_arch = "riscv64")]
    if UART_BASE.load(Ordering::Relaxed) == 0 {
        UART_BASE.store(0x1000_0000, Ordering::Relaxed); // QEMU virt NS16550
        UART_KIND.store(2, Ordering::Relaxed);
    }
}

pub struct Serial;

impl Serial {
    pub unsafe fn write_byte(b: u8) {
        let base = dpm_virt(UART_BASE.load(Ordering::Acquire));
        if base == 0 { return; }
        match UART_KIND.load(Ordering::Relaxed) {
            1 => {
                // ARM PL011: DR @ +0x00, FR @ +0x18 (bit 5 = TXFF)
                let fr = (base + 0x18) as *const u32;
                let dr = (base + 0x00) as *mut u32;
                let mut timeout = 100_000u32;
                while fr.read_volatile() & (1 << 5) != 0 && timeout > 0 {
                    timeout -= 1;
                }
                dr.write_volatile(b as u32);
            }
            2 => {
                // NS16550A MMIO: THR @ +0x00, LSR @ +0x05 (bit 5 = THRE)
                let lsr = (base + 0x05) as *const u8;
                let thr = (base + 0x00) as *mut u8;
                let mut timeout = 100_000u32;
                while lsr.read_volatile() & 0x20 == 0 && timeout > 0 {
                    timeout -= 1;
                }
                thr.write_volatile(b);
            }
            _ => {}
        }
    }

    pub unsafe fn write_bytes(s: &[u8]) {
        for &b in s {
            if b == b'\n' { Self::write_byte(b'\r'); }
            Self::write_byte(b);
        }
    }
}

impl fmt::Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        unsafe { Serial::write_bytes(s.as_bytes()); }
        Ok(())
    }
}

pub use Serial as EarlySerial;

pub struct EarlyConsole;

impl TextOutput for EarlyConsole {
    fn write_str(&mut self, s: &str) {
        let _ = fmt::Write::write_str(&mut Serial, s);
    }
    fn write_colored(&mut self, s: &str, _fg: HalColor, _bg: HalColor) {
        let _ = fmt::Write::write_str(&mut Serial, s);
    }
    fn clear(&mut self) {}
}

pub unsafe fn init_platform(boot: &BootInfo) {
    if boot.dtb_phys != 0 {
        let dtb_virt = crate::mm::phys_to_virt_ptr(boot.dtb_phys);
        let info = fdt::parse_fdt(dtb_virt);
        if info.valid {
            if info.uart_base != 0 {
                UART_BASE.store(info.uart_base, Ordering::Release);
                UART_KIND.store(match info.uart_kind {
                    UartKind::Pl011 => 1,
                    UartKind::Ns16550Mmio => 2,
                    UartKind::Unknown => 0,
                }, Ordering::Release);
            }
            if info.intc_base != 0 {
                INTC_BASE.store(info.intc_base, Ordering::Release);
                INTC_BASE2.store(info.intc_base2, Ordering::Release);
                INTC_KIND.store(match info.intc_kind {
                    IntcKind::GicV2 => 1,
                    IntcKind::GicV3 => 2,
                    IntcKind::Plic  => 3,
                    IntcKind::Unknown => 0,
                }, Ordering::Release);
            }
            if info.timebase_hz != 0 {
                TIMEBASE_HZ.store(info.timebase_hz, Ordering::Release);
            }
            if info.pci_ecam != 0 {
                let end_bus = (info.pci_ecam_sz >> 20).saturating_sub(1).min(255) as u8;
                crate::drivers::pci::set_ecam_base(info.pci_ecam, 0, end_bus);
            }
            if info.cpu_count > 0 {
                for i in 0..info.cpu_count.min(MAX_FDT_CPUS) {
                    FDT_CPU_IDS[i].store(info.cpu_ids[i], Ordering::Release);
                }
                FDT_CPU_COUNT.store(info.cpu_count.min(MAX_FDT_CPUS), Ordering::Release);
            } else if boot.uefi_cpu_count > 1 {
                let n = (boot.uefi_cpu_count as usize).min(MAX_FDT_CPUS);
                for i in 0..n {
                    FDT_CPU_IDS[i].store(i as u64, Ordering::Release);
                }
                FDT_CPU_COUNT.store(n, Ordering::Release);
            }
            #[cfg(target_arch = "aarch64")]
            PSCI_USE_SMC.store(info.psci_use_smc, Ordering::Release);
            crate::serial_log!(
                "[platform] FDT: uart={:#x} intc={:#x}/{:#x} ecam={:#x} cpus={} ram={}MB\n",
                info.uart_base, info.intc_base, info.intc_base2,
                info.pci_ecam, FDT_CPU_COUNT.load(Ordering::Relaxed), info.total_ram / (1024 * 1024)
            );
        } else {
            crate::serial_log!("[platform] WARN: Invalid FDT magic at {:#x}\n", boot.dtb_phys);
        }
    }

    // افتراضات QEMU virt الآمنة عند غياب DTB صريح
    #[cfg(target_arch = "aarch64")]
    if INTC_BASE.load(Ordering::Acquire) == 0 {
        INTC_BASE.store(0x0800_0000, Ordering::Release);  // QEMU virt GICD
        INTC_BASE2.store(0x0801_0000, Ordering::Release); // QEMU virt GICC
        INTC_KIND.store(1, Ordering::Release);
    }
    #[cfg(target_arch = "riscv64")]
    if INTC_BASE.load(Ordering::Acquire) == 0 {
        INTC_BASE.store(0x0C00_0000, Ordering::Release); // QEMU virt PLIC
        INTC_KIND.store(3, Ordering::Release);
    }

    init_interrupt_controller();
    init_timer(100);
    if crate::drivers::pci::has_ecam() {
        crate::drivers::pci::scan_pci_bus();
    }
}

#[cfg(target_arch = "aarch64")]
unsafe fn init_interrupt_controller() {
    let gicd = dpm_virt(INTC_BASE.load(Ordering::Acquire));
    if gicd == 0 { return; }
    match INTC_KIND.load(Ordering::Acquire) {
        1 => {
            // GICv2: تفعيل موزع GICD + واجهة CPU GICC
            let mut gicc_phys = INTC_BASE2.load(Ordering::Acquire);
            if gicc_phys == 0 { gicc_phys = gicd.saturating_sub(crate::mm::layout::KERNEL_DPM_BASE) + 0x1_0000; }
            let gicc = dpm_virt(gicc_phys);
            (gicd as *mut u32).write_volatile(1);
            ((gicc + 0x004) as *mut u32).write_volatile(0xFF); // GICC_PMR
            (gicc as *mut u32).write_volatile(1);              // GICC_CTLR
            crate::serial_log!("[platform] GICv2 ready (GICD={:#x} GICC={:#x})\n", gicd, gicc);
        }
        2 => {
            // GICv3: GICD ARE_NS + إيقاظ GICR + تفعيل واجهة ICC عبر سجلات النظام
            (gicd as *mut u32).write_volatile((1 << 4) | (1 << 1) | 1);
            let gicr = dpm_virt(INTC_BASE2.load(Ordering::Acquire));
            if gicr != 0 {
                let waker = (gicr + 0x014) as *mut u32;
                waker.write_volatile(waker.read_volatile() & !(1 << 1)); // Clear ProcessorSleep
                let mut timeout = 100_000u32;
                while waker.read_volatile() & (1 << 2) != 0 && timeout > 0 {
                    timeout -= 1;
                }
                ((gicr + 0x1_0080) as *mut u32).write_volatile(0xFFFF_FFFF); // GICR_IGROUPR0 = NS Group1
            }
            core::arch::asm!(
                "msr icc_sre_el1, {one}",
                "isb",
                "msr icc_pmr_el1, {pmr}",
                "msr icc_igrpen1_el1, {one}",
                "isb",
                one = in(reg) 1u64,
                pmr = in(reg) 0xFFu64,
                options(nostack),
            );
            crate::serial_log!("[platform] GICv3 ready (GICD={:#x} GICR={:#x})\n", gicd, gicr);
        }
        _ => {}
    }
}

#[cfg(target_arch = "riscv64")]
unsafe fn init_interrupt_controller() {
    let plic = dpm_virt(INTC_BASE.load(Ordering::Acquire));
    if plic == 0 || INTC_KIND.load(Ordering::Acquire) != 3 { return; }
    // السياق 1 (Hart 0 Supervisor Mode): عتبة الأولوية = 0 لقبول جميع المقاطعات
    const PLIC_CTX: u64 = 1;
    let thresh = (plic + 0x20_0000 + PLIC_CTX * 0x1000) as *mut u32;
    thresh.write_volatile(0);
    crate::serial_log!("[platform] RISC-V PLIC ready (base={:#x}, ctx={})\n", plic, PLIC_CTX);
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "riscv64")))]
unsafe fn init_interrupt_controller() {}

pub unsafe fn mask_irq(irq: u8) {
    let base = dpm_virt(INTC_BASE.load(Ordering::Acquire));
    if base == 0 { return; }
    let n = irq as u64;
    match INTC_KIND.load(Ordering::Acquire) {
        1 | 2 => {
            let reg = (base + 0x180 + 4 * (n / 32)) as *mut u32; // GICD_ICENABLERn
            reg.write_volatile(1u32 << (n % 32));
            if INTC_KIND.load(Ordering::Acquire) == 2 && n < 32 {
                let gicr = dpm_virt(INTC_BASE2.load(Ordering::Acquire));
                if gicr != 0 {
                    ((gicr + 0x1_0180) as *mut u32).write_volatile(1u32 << n);
                }
            }
        }
        3 => {
            if n == 0 { return; }
            const PLIC_CTX: u64 = 1;
            let en = (base + 0x2000 + PLIC_CTX * 0x80 + 4 * (n / 32)) as *mut u32;
            en.write_volatile(en.read_volatile() & !(1u32 << (n % 32)));
        }
        _ => {}
    }
}

pub unsafe fn unmask_irq(irq: u8) {
    let base = dpm_virt(INTC_BASE.load(Ordering::Acquire));
    if base == 0 { return; }
    let n = irq as u64;
    match INTC_KIND.load(Ordering::Acquire) {
        1 | 2 => {
            if n >= 32 && INTC_KIND.load(Ordering::Acquire) == 1 {
                let target = (base + 0x800 + n) as *mut u8; // GICD_ITARGETSR → CPU 0
                target.write_volatile(0x01);
            }
            let reg = (base + 0x100 + 4 * (n / 32)) as *mut u32; // GICD_ISENABLERn
            reg.write_volatile(1u32 << (n % 32));
            if INTC_KIND.load(Ordering::Acquire) == 2 && n < 32 {
                let gicr = dpm_virt(INTC_BASE2.load(Ordering::Acquire));
                if gicr != 0 {
                    ((gicr + 0x1_0100) as *mut u32).write_volatile(1u32 << n);
                }
            }
        }
        3 => {
            if n == 0 { return; }
            const PLIC_CTX: u64 = 1;
            ((base + 4 * n) as *mut u32).write_volatile(1); // priority >= 1
            let en = (base + 0x2000 + PLIC_CTX * 0x80 + 4 * (n / 32)) as *mut u32;
            en.write_volatile(en.read_volatile() | (1u32 << (n % 32)));
        }
        _ => {}
    }
}

pub unsafe fn ack_active_irq() -> Option<u32> {
    let base = dpm_virt(INTC_BASE.load(Ordering::Acquire));
    match INTC_KIND.load(Ordering::Acquire) {
        1 => {
            let mut gicc_phys = INTC_BASE2.load(Ordering::Acquire);
            if gicc_phys == 0 { gicc_phys = INTC_BASE.load(Ordering::Acquire) + 0x1_0000; }
            let gicc = dpm_virt(gicc_phys);
            if gicc == 0 { return None; }
            let iar = ((gicc + 0x00C) as *const u32).read_volatile() & 0x3FF;
            if iar >= 1020 { return None; }
            LAST_ACKED_IRQ.store(iar, Ordering::Release);
            Some(iar)
        }
        2 => {
            #[cfg(target_arch = "aarch64")]
            {
                let iar: u64;
                core::arch::asm!("mrs {0}, icc_iar1_el1", out(reg) iar, options(nostack));
                let id = (iar & 0xFF_FFFF) as u32;
                if id >= 1020 { return None; }
                LAST_ACKED_IRQ.store(id, Ordering::Release);
                return Some(id);
            }
            #[cfg(not(target_arch = "aarch64"))]
            None
        }
        3 => {
            if base == 0 { return None; }
            const PLIC_CTX: u64 = 1;
            let claim = ((base + 0x20_0004 + PLIC_CTX * 0x1000) as *const u32).read_volatile();
            if claim == 0 { return None; }
            LAST_ACKED_IRQ.store(claim, Ordering::Release);
            Some(claim)
        }
        _ => None,
    }
}

pub unsafe fn eoi_active_irq(irq: u32) {
    match INTC_KIND.load(Ordering::Acquire) {
        1 => {
            let mut gicc_phys = INTC_BASE2.load(Ordering::Acquire);
            if gicc_phys == 0 { gicc_phys = INTC_BASE.load(Ordering::Acquire) + 0x1_0000; }
            let gicc = dpm_virt(gicc_phys);
            if gicc != 0 {
                ((gicc + 0x010) as *mut u32).write_volatile(irq);
            }
        }
        2 => {
            #[cfg(target_arch = "aarch64")]
            core::arch::asm!("msr icc_eoir1_el1, {0}; isb", in(reg) irq as u64, options(nostack));
        }
        3 => {
            let base = dpm_virt(INTC_BASE.load(Ordering::Acquire));
            if base != 0 && irq != 0 {
                const PLIC_CTX: u64 = 1;
                ((base + 0x20_0004 + PLIC_CTX * 0x1000) as *mut u32).write_volatile(irq);
            }
        }
        _ => {}
    }
}

#[inline(always)]
pub unsafe fn send_eoi() {
    let irq = LAST_ACKED_IRQ.swap(0, Ordering::AcqRel);
    if irq != 0 {
        eoi_active_irq(irq);
    }
}

pub unsafe fn init_timer(freq_hz: u32) {
    rearm_arch_timer(freq_hz);
    #[cfg(target_arch = "aarch64")]
    {
        unmask_irq(27); // ARM Generic Virtual Timer PPI
        crate::serial_log!("[platform] ARM Generic Virtual Timer ready ({}Hz, PPI 27)\n", freq_hz.max(1));
    }
    #[cfg(target_arch = "riscv64")]
    {
        // تفعيل SSIE (bit 1) و STIE (bit 5) و SEIE (bit 9) في سجل sie
        let mask: u64 = (1 << 1) | (1 << 5) | (1 << 9);
        core::arch::asm!("csrs sie, {0}", in(reg) mask, options(nostack));
        crate::serial_log!("[platform] RISC-V SBI Timer ready ({}Hz, timebase={}Hz)\n",
            freq_hz.max(1), TIMEBASE_HZ.load(Ordering::Relaxed));
    }
}

pub unsafe fn init_secondary_irq(logical_cpu: usize, hw_cpu_id: u64) {
    #[cfg(target_arch = "aarch64")]
    {
        let gicd = dpm_virt(INTC_BASE.load(Ordering::Acquire));
        match INTC_KIND.load(Ordering::Acquire) {
            1 => {
                let mut gicc_phys = INTC_BASE2.load(Ordering::Acquire);
                if gicc_phys == 0 {
                    gicc_phys = INTC_BASE.load(Ordering::Acquire) + 0x1_0000;
                }
                let gicc = dpm_virt(gicc_phys);
                ((gicc + 0x004) as *mut u32).write_volatile(0xFF);
                (gicc as *mut u32).write_volatile(1);
                if gicd != 0 {
                    ((gicd + 0x100) as *mut u32).write_volatile(1 << 27); // PPI 27 + SGI banked
                }
            }
            2 => {
                let gicr_base = dpm_virt(INTC_BASE2.load(Ordering::Acquire));
                if gicr_base != 0 {
                    let gicr = gicr_base + (logical_cpu as u64) * 0x2_0000;
                    let waker = (gicr + 0x014) as *mut u32;
                    waker.write_volatile(waker.read_volatile() & !(1 << 1));
                    let mut timeout = 100_000u32;
                    while waker.read_volatile() & (1 << 2) != 0 && timeout > 0 {
                        timeout -= 1;
                    }
                    ((gicr + 0x1_0080) as *mut u32).write_volatile(0xFFFF_FFFF);
                    ((gicr + 0x1_0100) as *mut u32).write_volatile(1 << 27);
                }
                core::arch::asm!(
                    "msr icc_sre_el1, {one}",
                    "isb",
                    "msr icc_pmr_el1, {pmr}",
                    "msr icc_igrpen1_el1, {one}",
                    "isb",
                    one = in(reg) 1u64,
                    pmr = in(reg) 0xFFu64,
                    options(nostack),
                );
            }
            _ => {}
        }
        rearm_arch_timer(100);
        let _ = hw_cpu_id;
    }
    #[cfg(target_arch = "riscv64")]
    {
        let plic = dpm_virt(INTC_BASE.load(Ordering::Acquire));
        if plic != 0 && INTC_KIND.load(Ordering::Acquire) == 3 {
            let ctx = hw_cpu_id * 2 + 1; // Hart N Supervisor context
            let thresh = (plic + 0x20_0000 + ctx * 0x1000) as *mut u32;
            thresh.write_volatile(0);
        }
        let mask: u64 = (1 << 1) | (1 << 5) | (1 << 9);
        core::arch::asm!("csrs sie, {0}", in(reg) mask, options(nostack));
        rearm_arch_timer(100);
        let _ = logical_cpu;
    }
    #[cfg(target_arch = "x86_64")]
    {
        let _ = (logical_cpu, hw_cpu_id);
    }
}

pub unsafe fn rearm_arch_timer(freq_hz: u32) {
    let hz = freq_hz.max(1) as u64;
    #[cfg(target_arch = "aarch64")]
    {
        let freq: u64;
        core::arch::asm!("mrs {0}, cntfrq_el0", out(reg) freq, options(nostack, nomem));
        let tval = (freq / hz).max(1);
        core::arch::asm!(
            "msr cntv_tval_el0, {tval}",
            "msr cntv_ctl_el0, {ctl}",
            "isb",
            tval = in(reg) tval,
            ctl  = in(reg) 1u64, // ENABLE=1, IMASK=0
            options(nostack),
        );
    }
    #[cfg(target_arch = "riscv64")]
    {
        let base_hz = TIMEBASE_HZ.load(Ordering::Relaxed).max(1) as u64;
        let now = crate::arch::read_timestamp();
        let deadline = now.wrapping_add((base_hz / hz).max(1));
        core::arch::asm!(
            "li a7, 0x54494D45", // SBI TIME extension
            "li a6, 0",          // set_timer
            "mv a0, {deadline}",
            "ecall",
            deadline = in(reg) deadline,
            out("a0") _,
            out("a1") _,
            out("a6") _,
            out("a7") _,
            options(nostack),
        );
    }
}

#[inline(always)]
pub unsafe fn broadcast_reschedule() {
    if crate::arch::cpu_count() <= 1 {
        return;
    }
    #[cfg(target_arch = "aarch64")]
    {
        match INTC_KIND.load(Ordering::Acquire) {
            1 => {
                // GICD_SGIR: TargetListFilter=0b01 (كل الأنوية باستثناء الحالية), INTID=0
                let gicd = dpm_virt(INTC_BASE.load(Ordering::Acquire));
                if gicd != 0 {
                    ((gicd + 0xF00) as *mut u32).write_volatile(1 << 24);
                }
            }
            2 => {
                // GICv3 ICC_SGI1R_EL1: IRM=1 (bit 40 = جميع الأنوية الأخرى), INTID=0
                let val: u64 = 1 << 40;
                core::arch::asm!("msr icc_sgi1r_el1, {0}; isb", in(reg) val, options(nostack));
            }
            _ => {}
        }
    }
    #[cfg(target_arch = "riscv64")]
    {
        let n = discovered_cpu_count().min(64);
        let mask: u64 = if n >= 64 { u64::MAX } else { (1u64 << n) - 1 };
        core::arch::asm!(
            "li a7, 0x735049", // SBI sPI extension
            "li a6, 0",        // sbi_send_ipi
            "mv a0, {mask}",
            "li a1, 0",        // hart_mask_base
            "ecall",
            mask = in(reg) mask,
            out("a0") _,
            out("a1") _,
            out("a6") _,
            out("a7") _,
            options(nostack),
        );
    }
}

#[inline(always)]
pub unsafe fn broadcast_tlb_flush() {
    crate::arch::flush_all();
    #[cfg(target_arch = "riscv64")]
    if crate::arch::cpu_count() > 1 {
        let n = discovered_cpu_count().min(64);
        let mask: u64 = if n >= 64 { u64::MAX } else { (1u64 << n) - 1 };
        core::arch::asm!(
            "li a7, 0x52464E43", // SBI RFENCE extension
            "li a6, 1",          // sbi_remote_sfence_vma
            "mv a0, {mask}",
            "li a1, 0",
            "li a2, 0",
            "li a3, -1",
            "ecall",
            mask = in(reg) mask,
            out("a0") _,
            out("a1") _,
            out("a2") _,
            out("a3") _,
            out("a6") _,
            out("a7") _,
            options(nostack),
        );
    }
}

pub fn timer_freq_hz() -> u64 {
    #[cfg(target_arch = "aarch64")]
    {
        let freq: u64;
        // SAFETY: Reading read-only EL1 counter frequency register `cntfrq_el0`.
        unsafe { core::arch::asm!("mrs {0}, cntfrq_el0", out(reg) freq, options(nostack, nomem)); }
        if freq != 0 {
            return freq;
        }
    }
    TIMEBASE_HZ.load(Ordering::Relaxed).max(1) as u64
}

pub unsafe fn hardware_reboot() -> ! {
    #[cfg(target_arch = "aarch64")]
    {
        core::arch::asm!("mov x0, {id}; hvc #0", id = in(reg) 0x8400_0009u64, options(nostack));
    }
    #[cfg(target_arch = "riscv64")]
    {
        core::arch::asm!(
            "li a7, 0x53525354",
            "li a6, 0",
            "li a0, 1",
            "li a1, 0",
            "ecall",
            options(nostack)
        );
    }
    loop { crate::arch::halt(); }
}

pub unsafe fn hardware_poweroff() -> ! {
    #[cfg(target_arch = "aarch64")]
    {
        core::arch::asm!("mov x0, {id}; hvc #0", id = in(reg) 0x8400_0008u64, options(nostack));
    }
    #[cfg(target_arch = "riscv64")]
    {
        core::arch::asm!(
            "li a7, 0x53525354",
            "li a6, 0",
            "li a0, 0",
            "li a1, 0",
            "ecall",
            options(nostack)
        );
    }
    loop { crate::arch::halt(); }
}
