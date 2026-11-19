// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe, static_mut_refs, stable_features)]
/// # بيانات خاصة بالمعالج (Per-CPU Data)
///
/// تُستخدم عبر GS segment أثناء syscall entry لتبديل المكدس.
/// العنوان يُحمل في IA32_KERNEL_GS_BASE (0xC0000102) — ليس GS_BASE!
/// لأن swapgs يبادل GS.base مع KERNEL_GS_BASE.

use super::acpi::MAX_CPUS;

#[repr(C)]
pub struct PerCpu {
    pub kernel_rsp: u64,       // [gs:0]  مكدس النواة للعملية الحالية
    pub user_rsp: u64,         // [gs:8]  مكان مؤقت لحفظ RSP المستخدم
    pub current_task_ptr: u64, // [gs:16] مؤشر للعملية الحالية
    pub cpu_id: u64,           // [gs:24] رقم النواة
    /// slot العملية الجارية على هذه النواة (إصلاح P11: per-CPU بدلاً من CURRENT العالمي)
    pub current_slot: u64,     // [gs:32]
}

/// PER_CPU[0] لـ BSP ، PER_CPU[1..] لـ APs
#[no_mangle]
pub static mut PER_CPU_DATA: [PerCpu; MAX_CPUS] = [
    PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 0, current_slot: 0 },
    PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 1, current_slot: 0 },
    PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 2, current_slot: 0 },
    PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 3, current_slot: 0 },
    PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 4, current_slot: 0 },
    PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 5, current_slot: 0 },
    PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 6, current_slot: 0 },
    PerCpu { kernel_rsp: 0, user_rsp: 0, current_task_ptr: 0, cpu_id: 7, current_slot: 0 },
];

/// الحفاظ على التوافق مع الكود القديم الذي يستخدم PER_CPU
#[no_mangle]
pub static mut PER_CPU: PerCpu = PerCpu {
    kernel_rsp: 0,
    user_rsp: 0,
    current_task_ptr: 0,
    cpu_id: 0,
    current_slot: 0,
};

/// MSR addresses
const IA32_GS_BASE: u32 = 0xC0000101;
const IA32_KERNEL_GS_BASE: u32 = 0xC0000102;

unsafe fn wrmsr(msr: u32, value: u64) {
    let low = value as u32;
    let high = (value >> 32) as u32;
    core::arch::asm!("wrmsr", in("ecx") msr, in("eax") low, in("edx") high, options(nostack, preserves_flags));
}

/// تهيئة Per-CPU لـ BSP — يُستدعى بعد GDT
pub unsafe fn init(kernel_stack: u64) {
    PER_CPU.kernel_rsp = kernel_stack;
    PER_CPU_DATA[0].kernel_rsp = kernel_stack;

    let percpu_addr = core::ptr::addr_of!(PER_CPU) as u64;
    // الإصلاح (P8): GS_BASE = percpu_addr حتى تعمل [gs:0] في كود النواة مباشرة.
    // KERNEL_GS_BASE = 0 (يُبدَّل عند swapgs في syscall_entry/interrupt entry).
    // عند الانتقال لـ Ring 3: swapgs → GS_BASE=0 (user), KERNEL_GS_BASE=percpu_addr ✅
    // عند العودة من Ring 3: swapgs → GS_BASE=percpu_addr (kernel) ✅
    wrmsr(IA32_GS_BASE, percpu_addr);
    wrmsr(IA32_KERNEL_GS_BASE, 0);
}

/// تهيئة Per-CPU لـ AP — ⑯ SMP
/// يُستدعى من ap_rust_entry.
pub unsafe fn init_ap(cpu_id: usize) {
    if cpu_id >= MAX_CPUS { return; }
    PER_CPU_DATA[cpu_id].cpu_id = cpu_id as u64;
    let percpu_addr = core::ptr::addr_of!(PER_CPU_DATA[cpu_id]) as u64;
    // الإصلاح (P8): نفس الثابت للـ BSP — GS_BASE=percpu_addr في وضع النواة.
    // حذف: asm!("swapgs") — كان يعكس الإعداد ويجعل [gs:0] يقرأ من KERNEL_GS_BASE=0.
    // بدونه: GS_BASE=percpu_addr (kernel يقرأ [gs:0] مباشرة) ✅
    // عند syscall_entry: swapgs → GS_BASE=0, KERNEL_GS_BASE=percpu_addr (user) ✅
    wrmsr(IA32_GS_BASE, percpu_addr);
    wrmsr(IA32_KERNEL_GS_BASE, 0);
}

/// تحديث مكدس النواة في Per-CPU (عند context switch)
pub unsafe fn set_kernel_rsp(rsp: u64) {
    PER_CPU.kernel_rsp = rsp;
}
