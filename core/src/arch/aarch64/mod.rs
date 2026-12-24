// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! AArch64 CPU ISA Layer (Compact Per-Arch Implementation)


pub mod context;
pub mod cpu;
pub mod mmu;

use core::sync::atomic::{AtomicUsize, Ordering};

pub const ELF_MACHINE: u16 = 0xB7;
pub const ELF_REL_RELATIVE: u32 = qet4_elf::R_AARCH64_RELATIVE;

static CURRENT_SLOT_PER_CPU: [AtomicUsize; 8] = [
    AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0),
    AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0),
];

#[unsafe(naked)]
unsafe extern "C" fn aarch64_vector_table() {
    core::arch::naked_asm!(
        ".balign 2048",
        // Current EL SP0
        ".balign 128", "sub sp, sp, #272", "stp x0, x1, [sp, #0]", "mov x0, #0", "b 1f",
        ".balign 128", "sub sp, sp, #272", "stp x0, x1, [sp, #0]", "mov x0, #1", "b 1f",
        ".balign 128", "b 2f",
        ".balign 128", "b 2f",
        // Current EL SPx
        ".balign 128", "sub sp, sp, #272", "stp x0, x1, [sp, #0]", "mov x0, #0", "b 1f",
        ".balign 128", "sub sp, sp, #272", "stp x0, x1, [sp, #0]", "mov x0, #1", "b 1f",
        ".balign 128", "b 2f",
        ".balign 128", "b 2f",
        // Lower EL AArch64
        ".balign 128", "sub sp, sp, #272", "stp x0, x1, [sp, #0]", "mov x0, #0", "b 1f",
        ".balign 128", "sub sp, sp, #272", "stp x0, x1, [sp, #0]", "mov x0, #1", "b 1f",
        ".balign 128", "b 2f",
        ".balign 128", "b 2f",
        // Lower EL AArch32
        ".balign 128", "b 2f",
        ".balign 128", "b 2f",
        ".balign 128", "b 2f",
        ".balign 128", "b 2f",
        "1:",
        "stp x2, x3, [sp, #16]",
        "stp x4, x5, [sp, #32]",
        "stp x6, x7, [sp, #48]",
        "stp x8, x9, [sp, #64]",
        "stp x10, x11, [sp, #80]",
        "stp x12, x13, [sp, #96]",
        "stp x14, x15, [sp, #112]",
        "stp x16, x17, [sp, #128]",
        "stp x18, x19, [sp, #144]",
        "stp x20, x21, [sp, #160]",
        "stp x22, x23, [sp, #176]",
        "stp x24, x25, [sp, #192]",
        "stp x26, x27, [sp, #208]",
        "stp x28, x29, [sp, #224]",
        "str x30, [sp, #240]",
        "mrs x9, elr_el1",
        "mrs x10, spsr_el1",
        "stp x9, x10, [sp, #256]",
        "mov x1, sp",
        "bl {handler}",
        "ldp x9, x10, [sp, #256]",
        "msr elr_el1, x9",
        "msr spsr_el1, x10",
        "ldr x30, [sp, #240]",
        "ldp x28, x29, [sp, #224]",
        "ldp x26, x27, [sp, #208]",
        "ldp x24, x25, [sp, #192]",
        "ldp x22, x23, [sp, #176]",
        "ldp x20, x21, [sp, #160]",
        "ldp x18, x19, [sp, #144]",
        "ldp x16, x17, [sp, #128]",
        "ldp x14, x15, [sp, #112]",
        "ldp x12, x13, [sp, #96]",
        "ldp x10, x11, [sp, #80]",
        "ldp x8, x9, [sp, #64]",
        "ldp x6, x7, [sp, #48]",
        "ldp x4, x5, [sp, #32]",
        "ldp x2, x3, [sp, #16]",
        "ldp x0, x1, [sp, #0]",
        "add sp, sp, #272",
        "eret",
        "2: wfi",
        "b 2b",
        handler = sym aarch64_trap_dispatch,
    );
}

extern "C" fn aarch64_trap_dispatch(is_irq: u64, frame: *mut u64) {
    unsafe {
        if is_irq != 0 {
            while let Some(irq) = crate::platform::generic::ack_active_irq() {
                if irq == 27 {
                    crate::platform::generic::rearm_arch_timer(100);
                    crate::platform::generic::eoi_active_irq(irq);
                    crate::sched::tick();
                } else if irq == 0 {
                    crate::platform::generic::eoi_active_irq(irq);
                    crate::sched::tick();
                } else if irq < 16 {
                    crate::platform::generic::eoi_active_irq(irq);
                } else {
                    crate::irq::dispatch_irq(irq as u8);
                    crate::platform::generic::eoi_active_irq(irq);
                }
            }
            return;
        }

        let esr: u64;
        let far: u64;
        core::arch::asm!("mrs {0}, esr_el1", out(reg) esr, options(nostack));
        core::arch::asm!("mrs {0}, far_el1", out(reg) far, options(nostack));
        let ec = (esr >> 26) & 0x3F;
        match ec {
            0x15 => {
                // SVC64 من EL0: رقم النداء في x8 والمعاملات في x0..x5
                let ret = crate::syscall::syscall_dispatch(
                    *frame.add(8), *frame.add(0), *frame.add(1), *frame.add(2),
                    *frame.add(3), *frame.add(4), *frame.add(5),
                );
                *frame.add(0) = ret;
            }
            0x20..=0x25 => {
                let root = mmu::user_root();
                let is_write = (esr & (1 << 6)) != 0;
                let dfsc = esr & 0x3F;
                let is_translation = matches!(dfsc, 0x04..=0x07);
                if !crate::mm::vmm::handle_cow_fault(root, far)
                    && !(is_translation && crate::mm::vmm::handle_demand_mmap_fault(root, far, is_write))
                {
                    crate::serial_log!("[aarch64] fatal abort ec={:#x} esr={:#x} far={:#x}\n", ec, esr, far);
                    loop { cpu::halt(); }
                }
            }
            _ => {
                crate::serial_log!("[aarch64] unhandled sync trap ec={:#x} esr={:#x}\n", ec, esr);
                loop { cpu::halt(); }
            }
        }
    }
}

pub unsafe fn early_init() {
    crate::platform::early_init();
}

pub unsafe fn init(kernel_stack: u64) {
    cpu::set_kernel_stack(kernel_stack);
    let _ = cpu::cpu_preflight();
}

pub fn init_interrupts() {
    let vbar = aarch64_vector_table as *const () as u64;
    unsafe { core::arch::asm!("msr vbar_el1, {0}; isb", in(reg) vbar, options(nostack)); }
}

pub fn post_mm_init() {}
pub unsafe fn unmap_boot_low_half() {}
pub fn has_1gb_pages() -> bool { true }

const PSCI_CPU_ON_64: u64 = 0xC400_0003;
const MAX_ARM_CPUS: usize = 8;

#[repr(C)]
struct Aarch64ApBoot {
    ttbr0:      u64,
    ttbr1:      u64,
    tcr:        u64,
    mair:       u64,
    sctlr:      u64,
    vbar:       u64,
    stack_top:  u64,
    rust_entry: u64,
    logical_id: u64,
    hw_id:      u64,
    ready:      core::sync::atomic::AtomicU32,
}

impl Aarch64ApBoot {
    const fn empty() -> Self {
        Self {
            ttbr0: 0, ttbr1: 0, tcr: 0, mair: 0, sctlr: 0, vbar: 0,
            stack_top: 0, rust_entry: 0, logical_id: 0, hw_id: 0,
            ready: core::sync::atomic::AtomicU32::new(0),
        }
    }
}

static AP_BOOT_BLOCKS: crate::sync::SpinlockIrq<[Aarch64ApBoot; MAX_ARM_CPUS]> =
    crate::sync::SpinlockIrq::new([const { Aarch64ApBoot::empty() }; MAX_ARM_CPUS]);
static AP_ONLINE: AtomicUsize = AtomicUsize::new(1);
static LOGICAL_TO_HW: [core::sync::atomic::AtomicU64; MAX_ARM_CPUS] = [
    core::sync::atomic::AtomicU64::new(0), core::sync::atomic::AtomicU64::new(0),
    core::sync::atomic::AtomicU64::new(0), core::sync::atomic::AtomicU64::new(0),
    core::sync::atomic::AtomicU64::new(0), core::sync::atomic::AtomicU64::new(0),
    core::sync::atomic::AtomicU64::new(0), core::sync::atomic::AtomicU64::new(0),
];

#[unsafe(naked)]
unsafe extern "C" fn aarch64_ap_trampoline(_boot_phys: u64) -> ! {
    core::arch::naked_asm!(
        "msr daifset, #15",
        "ldp x1, x2, [x0, #0]",   // ttbr0, ttbr1
        "ldp x3, x4, [x0, #16]",  // tcr, mair
        "ldp x5, x6, [x0, #32]",  // sctlr, vbar
        "ldp x7, x8, [x0, #48]",  // stack_top, rust_entry
        "ldp x9, x10, [x0, #64]", // logical_id, hw_id
        "msr mair_el1, x4",
        "msr tcr_el1, x3",
        "msr ttbr0_el1, x1",
        "msr ttbr1_el1, x2",
        "dsb ish",
        "isb",
        "tlbi vmalle1",
        "dsb nsh",
        "isb",
        "msr sctlr_el1, x5",
        "isb",
        "msr vbar_el1, x6",
        "isb",
        "mov sp, x7",
        "mov x0, x9",
        "mov x1, x10",
        "br x8",
    );
}

unsafe extern "C" fn aarch64_ap_rust_entry(logical_id: u64, hw_id: u64) -> ! {
    let cid = (logical_id as usize).min(MAX_ARM_CPUS - 1);
    LOGICAL_TO_HW[cid].store(hw_id, Ordering::Release);
    let _ = cpu::cpu_preflight();
    crate::platform::generic::init_secondary_irq(cid, hw_id);
    {
        let blocks = AP_BOOT_BLOCKS.lock();
        blocks[cid].ready.store(1, Ordering::Release);
    }
    AP_ONLINE.fetch_add(1, Ordering::Release);
    cpu::irq_enable();
    loop {
        crate::sched::ap_schedule();
        cpu::halt();
    }
}

unsafe fn kernel_v2p(vaddr: u64, ttbr0: u64, ttbr1: u64) -> Option<u64> {
    if vaddr >= crate::mm::layout::KERNEL_DPM_BASE && vaddr < qet4_abi::layout::KERNEL_VIRT_BASE {
        return Some(vaddr - crate::mm::layout::KERNEL_DPM_BASE);
    }
    let root = if vaddr >= 0xFFFF_0000_0000_0000 { ttbr1 } else { ttbr0 };
    if root != 0 {
        if let Some(p) = mmu::get_mapped_phys(root & 0x0000_FFFF_FFFF_F000, vaddr) {
            return Some(p);
        }
    }
    Some(vaddr)
}

unsafe fn psci_cpu_on(target_mpidr: u64, entry_phys: u64, ctx_phys: u64, use_smc: bool) -> i64 {
    let ret: i64;
    if use_smc {
        core::arch::asm!(
            "smc #0",
            inlateout("x0") PSCI_CPU_ON_64 => ret,
            in("x1") target_mpidr,
            in("x2") entry_phys,
            in("x3") ctx_phys,
            options(nostack),
        );
    } else {
        core::arch::asm!(
            "hvc #0",
            inlateout("x0") PSCI_CPU_ON_64 => ret,
            in("x1") target_mpidr,
            in("x2") entry_phys,
            in("x3") ctx_phys,
            options(nostack),
        );
    }
    ret
}

pub unsafe fn init_smp(_info_phys: u64) {
    let bsp_hw = current_hw_cpu_id();
    LOGICAL_TO_HW[0].store(bsp_hw, Ordering::Release);

    let total = crate::platform::generic::discovered_cpu_count().min(MAX_ARM_CPUS);
    if total <= 1 {
        crate::serial_log!("[SMP] AArch64 single core active (mpidr={:#x})\n", bsp_hw);
        return;
    }

    let (ttbr0, ttbr1, tcr, mair, sctlr): (u64, u64, u64, u64, u64);
    core::arch::asm!("mrs {0}, ttbr0_el1", out(reg) ttbr0, options(nostack, nomem));
    core::arch::asm!("mrs {0}, ttbr1_el1", out(reg) ttbr1, options(nostack, nomem));
    core::arch::asm!("mrs {0}, tcr_el1", out(reg) tcr, options(nostack, nomem));
    core::arch::asm!("mrs {0}, mair_el1", out(reg) mair, options(nostack, nomem));
    core::arch::asm!("mrs {0}, sctlr_el1", out(reg) sctlr, options(nostack, nomem));
    let vbar = aarch64_vector_table as *const () as u64;
    let entry_phys = match kernel_v2p(aarch64_ap_trampoline as *const () as u64, ttbr0, ttbr1) {
        Some(p) => p,
        None => return,
    };
    let use_smc = crate::platform::generic::psci_use_smc();
    let stack_pages = crate::mm::layout::KERNEL_STACK_PAGES;

    let mut logical = 1usize;
    for idx in 0..total {
        let mpidr = match crate::platform::generic::discovered_cpu_id(idx) {
            Some(id) => id,
            None => continue,
        };
        if (mpidr & 0x00FF_FFFF) == (bsp_hw & 0x00FF_FFFF) {
            continue;
        }
        if logical >= MAX_ARM_CPUS { break; }

        let stack_phys = match crate::mm::alloc_contiguous(stack_pages) {
            Some(p) => p,
            None => break,
        };
        core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(stack_phys), 0, stack_pages * 4096);
        let stack_top = crate::mm::phys_to_virt_ptr(stack_phys).add(stack_pages * 4096) as u64;

        let block_ptr: *const Aarch64ApBoot = {
            let mut blocks = AP_BOOT_BLOCKS.lock();
            blocks[logical].ttbr0 = ttbr0;
            blocks[logical].ttbr1 = ttbr1;
            blocks[logical].tcr = tcr;
            blocks[logical].mair = mair;
            blocks[logical].sctlr = sctlr;
            blocks[logical].vbar = vbar;
            blocks[logical].stack_top = stack_top;
            blocks[logical].rust_entry = aarch64_ap_rust_entry as *const () as u64;
            blocks[logical].logical_id = logical as u64;
            blocks[logical].hw_id = mpidr;
            blocks[logical].ready.store(0, Ordering::Release);
            &blocks[logical] as *const Aarch64ApBoot
        };

        let ctx_phys = match kernel_v2p(block_ptr as u64, ttbr0, ttbr1) {
            Some(p) => p,
            None => break,
        };
        // تنظيف D-Cache لبيانات الإقلاع حتى يراها المعالج الثاني قبل تفعيل MMU
        let baddr = block_ptr as u64;
        for off in [0u64, 64] {
            core::arch::asm!("dc cvac, {0}", in(reg) baddr + off, options(nostack));
        }
        core::arch::asm!("dsb sy", options(nostack));

        let rc = psci_cpu_on(mpidr, entry_phys, ctx_phys, use_smc);
        if rc == 0 {
            for _ in 0..1_000_000u32 {
                let ready = { AP_BOOT_BLOCKS.lock()[logical].ready.load(Ordering::Acquire) };
                if ready != 0 { break; }
                core::arch::asm!("yield", options(nostack));
            }
            crate::serial_log!("[SMP] AArch64 AP {} (mpidr={:#x}) online\n", logical, mpidr);
            logical += 1;
        } else {
            crate::serial_log!("[SMP] WARN: PSCI CPU_ON failed mpidr={:#x} rc={}\n", mpidr, rc);
        }
    }
    crate::serial_log!("[SMP] AArch64 {} core(s) online\n", AP_ONLINE.load(Ordering::Acquire));
}

pub fn cpu_count() -> usize {
    AP_ONLINE.load(Ordering::Acquire).max(1)
}

pub fn current_hw_cpu_id() -> u64 {
    let mpidr: u64;
    unsafe { core::arch::asm!("mrs {0}, mpidr_el1", out(reg) mpidr, options(nostack)); }
    mpidr & 0x00FF_FFFF
}

pub fn current_logical_cpu_id() -> usize {
    let hw = current_hw_cpu_id();
    let count = AP_ONLINE.load(Ordering::Acquire).min(MAX_ARM_CPUS);
    for i in 0..count {
        if LOGICAL_TO_HW[i].load(Ordering::Acquire) == hw {
            return i;
        }
    }
    (hw as usize) & (MAX_ARM_CPUS - 1)
}

pub fn get_ap_current_slot(cpu_id: usize) -> usize {
    CURRENT_SLOT_PER_CPU[cpu_id.min(7)].load(Ordering::Relaxed)
}

pub fn set_ap_current_slot(cpu_id: usize, slot: usize) {
    CURRENT_SLOT_PER_CPU[cpu_id.min(7)].store(slot, Ordering::Relaxed);
}
