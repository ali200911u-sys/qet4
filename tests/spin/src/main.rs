// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! spin — companion task للـ ABI self-test
//!
//! يدور في حلقة لا نهاية، يضع أنماطاً في callee-saved (r12–r15)
//! ويتحقق منها بعد كل yield. يكشف تلوّث السجلات عبر context switch.

#![no_std]
#![no_main]

use qet4_abi::syscall::{SYS_EXIT, SYS_WRITE, SYS_YIELD};

#[inline(always)]
unsafe fn sys_write(msg: &[u8]) {
    core::arch::asm!(
        "syscall",
        inlateout("rax") SYS_WRITE => _,
        in("rdi") msg.as_ptr() as u64,
        in("rsi") msg.len() as u64,
        out("rcx") _,
        out("r11") _,
        out("r8") _,
        out("r9") _,
        out("r10") _,
        options(nostack),
    );
}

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
    loop {
        let (r12, r13, r14, r15): (u64, u64, u64, u64);
        unsafe {
            core::arch::asm!(
                "syscall",
                inlateout("rax") SYS_YIELD => _,
                inout("r12") 0xDEAD_C0DE_0012u64 => r12,
                inout("r13") 0xDEAD_C0DE_0013u64 => r13,
                inout("r14") 0xDEAD_C0DE_0014u64 => r14,
                inout("r15") 0xDEAD_C0DE_0015u64 => r15,
                out("rcx") _,
                out("r11") _,
                options(nostack),
            );
        }

        if r12 != 0xDEAD_C0DE_0012
            || r13 != 0xDEAD_C0DE_0013
            || r14 != 0xDEAD_C0DE_0014
            || r15 != 0xDEAD_C0DE_0015
        {
            unsafe {
                sys_write(b"[spin] FATAL: callee-saved clobbered after yield\n");
                sys_exit();
            }
        }
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe {
        sys_write(b"[spin] PANIC\n");
        sys_exit();
    }
}
