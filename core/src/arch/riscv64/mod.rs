// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! RISC-V 64 CPU ISA Layer (Compact Per-Arch Implementation)


pub mod context;
pub mod cpu;
pub mod mmu;

use core::sync::atomic::{AtomicUsize, Ordering};

pub const ELF_MACHINE: u16 = 0xF3; // EM_RISCV
pub const ELF_REL_RELATIVE: u32 = qet4_elf::R_RISCV_RELATIVE;

static CURRENT_SLOT_PER_CPU: [AtomicUsize; 8] = [
    AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0),
    AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0),
];

#[unsafe(naked)]
unsafe extern "C" fn riscv_trap_entry() {
    core::arch::naked_asm!(
        ".balign 4",
        "addi sp, sp, -256",
        "sd x1, 8(sp)",
        "sd x3, 24(sp)",  "sd x4, 32(sp)",  "sd x5, 40(sp)",  "sd x6, 48(sp)",
        "sd x7, 56(sp)",  "sd x8, 64(sp)",  "sd x9, 72(sp)",  "sd x10, 80(sp)",
        "sd x11, 88(sp)", "sd x12, 96(sp)", "sd x13, 104(sp)","sd x14, 112(sp)",
        "sd x15, 120(sp)","sd x16, 128(sp)","sd x17, 136(sp)","sd x18, 144(sp)",
        "sd x19, 152(sp)","sd x20, 160(sp)","sd x21, 168(sp)","sd x22, 176(sp)",
        "sd x23, 184(sp)","sd x24, 192(sp)","sd x25, 200(sp)","sd x26, 208(sp)",
        "sd x27, 216(sp)","sd x28, 224(sp)","sd x29, 232(sp)","sd x30, 240(sp)",
        "sd x31, 248(sp)",
        "csrr t0, sepc",
        "sd t0, 0(sp)",
        "mv a0, sp",
        "call {handler}",
        "ld t0, 0(sp)",
        "csrw sepc, t0",
        "ld x1, 8(sp)",
        "ld x3, 24(sp)",  "ld x4, 32(sp)",  "ld x5, 40(sp)",  "ld x6, 48(sp)",
        "ld x7, 56(sp)",  "ld x8, 64(sp)",  "ld x9, 72(sp)",  "ld x10, 80(sp)",
        "ld x11, 88(sp)", "ld x12, 96(sp)", "ld x13, 104(sp)","ld x14, 112(sp)",
        "ld x15, 120(sp)","ld x16, 128(sp)","ld x17, 136(sp)","ld x18, 144(sp)",
        "ld x19, 152(sp)","ld x20, 160(sp)","ld x21, 168(sp)","ld x22, 176(sp)",
        "ld x23, 184(sp)","ld x24, 192(sp)","ld x25, 200(sp)","ld x26, 208(sp)",
        "ld x27, 216(sp)","ld x28, 224(sp)","ld x29, 232(sp)","ld x30, 240(sp)",
        "ld x31, 248(sp)",
        "addi sp, sp, 256",
        "sret",
        handler = sym riscv_trap_dispatch,
    );
}

extern "C" fn riscv_trap_dispatch(frame: *mut u64) {
    unsafe {
        let scause: u64;
        let stval: u64;
        core::arch::asm!("csrr {0}, scause", out(reg) scause, options(nostack));
        core::arch::asm!("csrr {0}, stval", out(reg) stval, options(nostack));
        let is_intr = (scause >> 63) != 0;
        let code = scause & 0xFFF;

        if is_intr {
            match code {
                1 => {
                    // Supervisor Software Interrupt (SBI sPI reschedule IPI)
                    let ssip: u64 = 1 << 1;
                    core::arch::asm!("csrc sip, {0}", in(reg) ssip, options(nostack));
                    crate::sched::tick();
                }
                5 => {
                    // Supervisor Timer Interrupt
                    crate::platform::generic::rearm_arch_timer(100);
                    crate::sched::tick();
                }
                9 => {
                    // Supervisor External Interrupt (PLIC)
                    while let Some(irq) = crate::platform::generic::ack_active_irq() {
                        crate::irq::dispatch_irq(irq as u8);
                        crate::platform::generic::eoi_active_irq(irq);
                    }
                }
                _ => {}
            }
            return;
        }

        match code {
            8 => {
                // U-mode ECALL: رقم النداء في a7 (frame[17]) والمعاملات في a0..a5 (frame[10..15])
                *frame.add(0) = (*frame.add(0)).wrapping_add(4);
                let ecall_num = *frame.add(17);
                let ret = crate::syscall::syscall_dispatch(
                    ecall_num,
                    *frame.add(10), *frame.add(11), *frame.add(12),
                    *frame.add(13), *frame.add(14), *frame.add(15),
                );
                *frame.add(10) = ret;
                if ecall_num == qet4_abi::syscall::SYS_SET_TLS && ret == 0 {
                    // `frame[4]` holds saved U-mode `tp` (`x4`), restored before `sret`.
                    *frame.add(4) = crate::sched::current_slot_tls();
                }
            }
            12 | 13 | 15 => {
                let root = mmu::user_root();
                if !crate::mm::vmm::handle_cow_fault(root, stval)
                    && !crate::mm::vmm::handle_demand_mmap_fault(root, stval, code == 15)
                {
                    crate::serial_log!("[riscv64] fatal fault scause={:#x} sepc={:#x} stval={:#x}\n",
                        scause, *frame.add(0), stval);
                    loop { cpu::halt(); }
                }
            }
            _ => {
                crate::serial_log!("[riscv64] unhandled trap scause={:#x} sepc={:#x}\n", scause, *frame.add(0));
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
    let stvec = riscv_trap_entry as *const () as u64;
    unsafe { core::arch::asm!("csrw stvec, {0}", in(reg) stvec, options(nostack)); }
}

pub fn post_mm_init() {}
pub unsafe fn unmap_boot_low_half() {}
pub fn has_1gb_pages() -> bool { true }
const SBI_EXT_HSM: u64 = 0x48534D;
const MAX_RV_CPUS: usize = 8;

#[repr(C)]
struct RiscvApBoot {
    satp:       u64,
    stvec:      u64,
    stack_top:  u64,
    rust_entry: u64,
    logical_id: u64,
    hartid:     u64,
    ready:      core::sync::atomic::AtomicU32,
}

impl RiscvApBoot {
    const fn empty() -> Self {
        Self {
            satp: 0, stvec: 0, stack_top: 0, rust_entry: 0,
            logical_id: 0, hartid: 0,
            ready: core::sync::atomic::AtomicU32::new(0),
        }
    }
}

static AP_BOOT_BLOCKS: crate::sync::SpinlockIrq<[RiscvApBoot; MAX_RV_CPUS]> =
    crate::sync::SpinlockIrq::new([const { RiscvApBoot::empty() }; MAX_RV_CPUS]);
static AP_ONLINE: AtomicUsize = AtomicUsize::new(1);
static AP_STACK_BASES: [core::sync::atomic::AtomicU64; MAX_RV_CPUS] = [
    core::sync::atomic::AtomicU64::new(0), core::sync::atomic::AtomicU64::new(0),
    core::sync::atomic::AtomicU64::new(0), core::sync::atomic::AtomicU64::new(0),
    core::sync::atomic::AtomicU64::new(0), core::sync::atomic::AtomicU64::new(0),
    core::sync::atomic::AtomicU64::new(0), core::sync::atomic::AtomicU64::new(0),
];
static AP_STACK_TOPS: [core::sync::atomic::AtomicU64; MAX_RV_CPUS] = [
    core::sync::atomic::AtomicU64::new(0), core::sync::atomic::AtomicU64::new(0),
    core::sync::atomic::AtomicU64::new(0), core::sync::atomic::AtomicU64::new(0),
    core::sync::atomic::AtomicU64::new(0), core::sync::atomic::AtomicU64::new(0),
    core::sync::atomic::AtomicU64::new(0), core::sync::atomic::AtomicU64::new(0),
];

#[unsafe(naked)]
unsafe extern "C" fn riscv64_ap_trampoline(_hartid: u64, _boot_phys: u64) -> ! {
    core::arch::naked_asm!(
        "csrw sie, zero",
        "ld t0, 0(a1)",   // satp
        "ld t1, 8(a1)",   // stvec
        "ld sp, 16(a1)",  // stack_top
        "ld t2, 24(a1)",  // rust_entry
        "ld a0, 32(a1)",  // logical_id
        "ld a1, 40(a1)",  // hartid
        "csrw stvec, t1",
        "csrw satp, t0",
        "sfence.vma zero, zero",
        "jr t2",
    );
}

unsafe extern "C" fn riscv64_ap_rust_entry(logical_id: u64, hartid: u64) -> ! {
    let cid = (logical_id as usize).min(MAX_RV_CPUS - 1);
    let _ = cpu::cpu_preflight();
    crate::platform::generic::init_secondary_irq(cid, hartid);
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

unsafe fn sbi_hsm_get_status(hartid: u64) -> Result<u64, i64> {
    let err: i64;
    let val: u64;
    core::arch::asm!(
        "ecall",
        in("a7") SBI_EXT_HSM,
        in("a6") 2u64, // FID 2 = hart_get_status
        inlateout("a0") hartid => err,
        lateout("a1") val,
        options(nostack),
    );
    if err == 0 { Ok(val) } else { Err(err) }
}

unsafe fn sbi_hsm_hart_start(hartid: u64, start_phys: u64, opaque: u64) -> i64 {
    let err: i64;
    core::arch::asm!(
        "ecall",
        in("a7") SBI_EXT_HSM,
        in("a6") 0u64, // FID 0 = hart_start
        inlateout("a0") hartid => err,
        in("a1") start_phys,
        in("a2") opaque,
        lateout("a1") _,
        options(nostack),
    );
    err
}

unsafe fn rv_kernel_v2p(vaddr: u64, satp_root: u64) -> Option<u64> {
    if vaddr >= crate::mm::layout::KERNEL_DPM_BASE && vaddr < qet4_abi::layout::KERNEL_VIRT_BASE {
        return Some(vaddr - crate::mm::layout::KERNEL_DPM_BASE);
    }
    if satp_root != 0 {
        if let Some(p) = mmu::get_mapped_phys(satp_root, vaddr) {
            return Some(p);
        }
    }
    Some(vaddr)
}

pub unsafe fn init_smp(_info_phys: u64) {
    let total = crate::platform::generic::discovered_cpu_count().min(MAX_RV_CPUS);
    if total <= 1 {
        crate::serial_log!("[SMP] RISC-V single hart active\n");
        return;
    }

    let satp: u64;
    core::arch::asm!("csrr {0}, satp", out(reg) satp, options(nostack, nomem));
    let satp_root = mmu::user_root();
    let stvec = riscv_trap_entry as *const () as u64;
    let entry_phys = match rv_kernel_v2p(riscv64_ap_trampoline as *const () as u64, satp_root) {
        Some(p) => p,
        None => return,
    };
    let stack_pages = crate::mm::layout::KERNEL_STACK_PAGES;

    let mut logical = 1usize;
    for idx in 0..total {
        let hartid = match crate::platform::generic::discovered_cpu_id(idx) {
            Some(id) => id,
            None => continue,
        };
        // فحص حالة الهارت عبر SBI HSM — الهارت القائد (STARTED=0) يُتجاوز تلقائياً
        match sbi_hsm_get_status(hartid) {
            Ok(0) => continue, // Already started (BSP)
            Ok(_) => {}
            Err(_) => {
                if hartid == 0 { continue; }
            }
        }
        if logical >= MAX_RV_CPUS { break; }

        let stack_phys = match crate::mm::alloc_contiguous(stack_pages) {
            Some(p) => p,
            None => break,
        };
        core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(stack_phys), 0, stack_pages * 4096);
        let stack_base = crate::mm::phys_to_virt_ptr(stack_phys) as u64;
        let stack_top = stack_base + (stack_pages * 4096) as u64;
        AP_STACK_BASES[logical].store(stack_base, Ordering::Release);
        AP_STACK_TOPS[logical].store(stack_top, Ordering::Release);

        let block_ptr: *const RiscvApBoot = {
            let mut blocks = AP_BOOT_BLOCKS.lock();
            blocks[logical].satp = satp;
            blocks[logical].stvec = stvec;
            blocks[logical].stack_top = stack_top;
            blocks[logical].rust_entry = riscv64_ap_rust_entry as *const () as u64;
            blocks[logical].logical_id = logical as u64;
            blocks[logical].hartid = hartid;
            blocks[logical].ready.store(0, Ordering::Release);
            &blocks[logical] as *const RiscvApBoot
        };

        let ctx_phys = match rv_kernel_v2p(block_ptr as u64, satp_root) {
            Some(p) => p,
            None => break,
        };
        core::arch::asm!("fence iorw, iorw", options(nostack));

        let rc = sbi_hsm_hart_start(hartid, entry_phys, ctx_phys);
        if rc == 0 {
            for _ in 0..1_000_000u32 {
                let ready = { AP_BOOT_BLOCKS.lock()[logical].ready.load(Ordering::Acquire) };
                if ready != 0 { break; }
                core::arch::asm!("nop", options(nostack));
            }
            crate::serial_log!("[SMP] RISC-V Hart {} (logical={}) online\n", hartid, logical);
            logical += 1;
        } else {
            crate::serial_log!("[SMP] WARN: SBI HSM hart_start failed hartid={} rc={}\n", hartid, rc);
        }
    }
    crate::serial_log!("[SMP] RISC-V {} hart(s) online\n", AP_ONLINE.load(Ordering::Acquire));
}

pub fn cpu_count() -> usize {
    AP_ONLINE.load(Ordering::Acquire).max(1)
}

pub fn current_logical_cpu_id() -> usize {
    let online = AP_ONLINE.load(Ordering::Acquire);
    if online <= 1 {
        return 0;
    }
    let sp: u64;
    // SAFETY: Reading current CPU stack pointer CSR/GPR in Supervisor mode.
    unsafe { core::arch::asm!("mv {0}, sp", out(reg) sp, options(nostack, nomem)); }
    for cid in 1..online.min(MAX_RV_CPUS) {
        let base = AP_STACK_BASES[cid].load(Ordering::Acquire);
        let top = AP_STACK_TOPS[cid].load(Ordering::Acquire);
        if base != 0 && sp >= base && sp <= top {
            return cid;
        }
    }
    let kbase = crate::mm::layout::KERNEL_KSTACK_BASE;
    let stride = crate::mm::layout::KERNEL_STACK_SIZE as u64 + 4096;
    let kend = kbase + (crate::sched::task::MAX_TASKS as u64) * stride;
    if sp >= kbase && sp < kend {
        let slot = ((sp - kbase) / stride) as usize;
        if slot > 0 {
            for cid in 1..online.min(MAX_RV_CPUS) {
                if CURRENT_SLOT_PER_CPU[cid].load(Ordering::Acquire) == slot {
                    return cid;
                }
            }
        }
    }
    0
}

pub fn get_ap_current_slot(cpu_id: usize) -> usize {
    CURRENT_SLOT_PER_CPU[cpu_id.min(7)].load(Ordering::Relaxed)
}

pub fn set_ap_current_slot(cpu_id: usize, slot: usize) {
    CURRENT_SLOT_PER_CPU[cpu_id.min(7)].store(slot, Ordering::Relaxed);
}
