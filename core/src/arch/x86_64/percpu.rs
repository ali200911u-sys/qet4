// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # بيانات خاصة بالمعالج (Per-CPU Data)
///
/// تُستخدم عبر GS segment أثناء syscall entry لتبديل المكدس.
/// العنوان يُحمل في IA32_KERNEL_GS_BASE (0xC0000102) — ليس GS_BASE!
/// لأن swapgs يبادل GS.base مع KERNEL_GS_BASE.

pub const MAX_CPUS: usize = 8;

#[repr(C)]
pub struct PerCpu {
    pub kernel_rsp: u64,          // [gs:0]  مكدس النواة للعملية الحالية
    pub user_rsp: u64,            // [gs:8]  مكان مؤقت لحفظ RSP المستخدم
    pub current_task_ptr: u64,    // [gs:16] مؤشر للعملية الحالية
    pub cpu_id: u64,              // [gs:24] رقم النواة
    /// slot العملية الجارية على هذه النواة (إصلاح P11: per-CPU بدلاً من CURRENT العالمي)
    pub current_slot: u64,        // [gs:32]
    // [1] خانات حفظ user RIP/RFLAGS للـ Fastpath (محمية من الكتابة في الـ Slowpath)
    pub saved_user_rip: u64,      // [gs:40] user RIP  (rcx عند syscall)
    pub saved_user_rflags: u64,   // [gs:48] user RFLAGS (r11 عند syscall)
}

/// PER_CPU_DATA[0] لـ BSP ، PER_CPU_DATA[1..] لـ APs
#[no_mangle]
pub static PER_CPU_DATA: crate::sync::SyncCell<[PerCpu; MAX_CPUS]> =
    crate::sync::SyncCell::new([
        PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 0, current_slot: 0, saved_user_rip: 0, saved_user_rflags: 0 },
        PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 1, current_slot: 0, saved_user_rip: 0, saved_user_rflags: 0 },
        PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 2, current_slot: 0, saved_user_rip: 0, saved_user_rflags: 0 },
        PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 3, current_slot: 0, saved_user_rip: 0, saved_user_rflags: 0 },
        PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 4, current_slot: 0, saved_user_rip: 0, saved_user_rflags: 0 },
        PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 5, current_slot: 0, saved_user_rip: 0, saved_user_rflags: 0 },
        PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 6, current_slot: 0, saved_user_rip: 0, saved_user_rflags: 0 },
        PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 7, current_slot: 0, saved_user_rip: 0, saved_user_rflags: 0 },
    ]);

/// MSR addresses
const IA32_GS_BASE: u32 = 0xC0000101;
const IA32_KERNEL_GS_BASE: u32 = 0xC0000102;

unsafe fn wrmsr(msr: u32, value: u64) {
    let low = value as u32;
    let high = (value >> 32) as u32;
    core::arch::asm!("wrmsr", in("ecx") msr, in("eax") low, in("edx") high, options(nostack, preserves_flags));
}

static PERCPU_READY: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// قراءة رقم المعالج المنطقي عبر GS في تعليمة واحدة بدون أي MMIO VMEXIT
#[inline(always)]
pub fn fast_cpu_id() -> usize {
    if !PERCPU_READY.load(core::sync::atomic::Ordering::Relaxed) {
        return 0;
    }
    let id: u64;
    unsafe {
        core::arch::asm!(
            "mov {}, gs:[24]",
            out(reg) id,
            options(nostack, pure, readonly, preserves_flags)
        );
    }
    (id as usize).min(MAX_CPUS - 1)
}

/// تهيئة Per-CPU لـ BSP — يُستدعى بعد GDT
pub unsafe fn init(kernel_stack: u64) {
    let data = &mut *PER_CPU_DATA.get();
    data[0].cpu_id = 0;
    data[0].kernel_rsp = kernel_stack;
    data[0].current_slot = 0;

    let percpu_addr = core::ptr::addr_of!(data[0]) as u64;
    wrmsr(IA32_GS_BASE, percpu_addr);
    wrmsr(IA32_KERNEL_GS_BASE, 0);
    PERCPU_READY.store(true, core::sync::atomic::Ordering::Release);
}

/// تهيئة Per-CPU لـ AP — ⑯ SMP
/// يُستدعى من ap_rust_entry.
pub unsafe fn init_ap(cpu_id: usize) {
    if cpu_id >= MAX_CPUS { return; }
    let data = &mut *PER_CPU_DATA.get();
    data[cpu_id].cpu_id = cpu_id as u64;
    let percpu_addr = core::ptr::addr_of!(data[cpu_id]) as u64;
    wrmsr(IA32_GS_BASE, percpu_addr);
    wrmsr(IA32_KERNEL_GS_BASE, 0);
}
