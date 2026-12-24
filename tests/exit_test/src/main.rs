// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![no_std]
#![no_main]

use qet4_abi::syscall::SYS_EXIT;

#[inline(always)]
unsafe fn sys_exit() -> ! {
    core::arch::asm!(
        "syscall",
        in("rax") SYS_EXIT,
        in("rdi") 0u64,
        options(noreturn, nostack),
    );
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    unsafe { sys_exit(); }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe { sys_exit(); }
}
