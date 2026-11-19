// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # kernel/syscall/mod.rs — Syscall Router
///
/// يستقبل syscall_dispatch من arch ويوزّع الأرقام على الملفات:
/// - process.rs : SYS_EXIT, SYS_YIELD, SYS_SPAWN
/// - ipc.rs     : SYS_SEND, SYS_RECV, SYS_RECV2, SYS_GET_SENDER
/// - io.rs      : SYS_WRITE, SYS_DRAW, SYS_READ_KEY
/// - graphics.rs: SYS_DRAW_FB, SYS_DRAW_CHAR_FB, SYS_FILL_FB_RECT, SYS_GET_FB_INFO

mod process;
mod ipc;
mod io;
mod graphics;
mod signal;
mod irq;
mod shm;
mod dma;          // ⑰ SYS_DMA_ALLOC
mod port_connect; // ⑱ SYS_PORT_CONNECT
mod cap;          // P55: SYS_CAP_GRANT / SYS_CAP_REVOKE
pub(crate) mod mmap; // ⑮ sys_mmap / sys_munmap

// أرقام syscalls — من ipc/syscall_numbers.rs (المصدر الوحيد للحقيقة)
use crate::ipc::syscall_numbers::*;

// رقم اختباري خاص بـ abi-test-input
#[cfg(feature = "abi-test-input")]
const SYS_ARG_ECHO      : u64 = 98;
#[cfg(feature = "abi-test-input")]
const SYS_GET_SWITCH_CNT: u64 = 99;
#[cfg(feature = "abi-test-input")]
const SYS_FREE_FRAMES   : u64 = 97;

#[no_mangle]
pub extern "C" fn syscall_dispatch(num: u64, arg1: u64, arg2: u64, arg3: u64, arg4: u64) -> u64 {
    match num {
        SYS_YIELD        => process::sys_yield(),
        SYS_EXIT         => process::sys_exit(arg1),
        SYS_SPAWN        => process::sys_spawn(arg1, arg2 as usize, arg4),

        SYS_WRITE        => io::sys_write(arg1, arg2 as usize),
        SYS_DRAW         => io::sys_draw(arg1 as usize, arg2 as usize, arg3),
        SYS_READ_KEY     => io::sys_read_key(),

        SYS_SEND         => ipc::sys_send(arg1 as usize, arg2, arg3 as usize),
        SYS_RECV         => ipc::sys_recv(arg1, arg2 as usize),
        SYS_RECV2        => ipc::sys_recv2(arg1, arg2 as usize),
        SYS_GET_SENDER   => ipc::sys_get_sender(),

        SYS_GET_FB_INFO  => graphics::sys_get_fb_info(arg1),
        SYS_DRAW_FB      => graphics::sys_draw_fb(arg1, arg2 as usize, arg3 as usize),
        SYS_DRAW_CHAR_FB => graphics::sys_draw_char_fb(arg1, arg2, arg3),
        SYS_FILL_FB_RECT => graphics::sys_fill_fb_rect(arg1, arg2, arg3),

        SYS_SIGNAL       => signal::sys_signal(arg1, arg2),
        SYS_WAIT_SIGNAL  => signal::sys_wait_signal(arg1),

        SYS_IRQ_LISTEN   => irq::sys_irq_listen(arg1, arg2),
        SYS_IRQ_ACK      => irq::sys_irq_ack(arg1),
        SYS_PORT_IO      => irq::sys_port_io(arg1, arg2, arg3, arg4), // ⑯ arg4=width
        SYS_DEV_MAP      => irq::sys_dev_map(arg1, arg2, arg3),

        SYS_SHM_CREATE   => shm::sys_shm_create(arg1),
        SYS_SHM_MAP      => shm::sys_shm_map(arg1, arg2, arg3),
        SYS_SHM_GRANT    => shm::sys_shm_grant(arg1, arg2),
        SYS_SHM_UNMAP    => shm::sys_shm_unmap(arg1),

        SYS_SET_PRIORITY => {
            let slot = crate::sched::current_slot();
            let requested = arg1 as u8;
            // P48-fix: تقييد رفع الأولوية — العمليات بدون صلاحية Spawn تُخفض فقط (8-14)
            // العمليات ذات CapType::Spawn (init والخوادم المتميزة) يُسمح لها بأي أولوية (1-14)
            // يمنع هجوم Starvation: أي تطبيق يرفع أولويته فوق خوادم النظام
            // P143-fix: تضييق النطاق المسموح به للعمليات الممتازة من (1-14) إلى (4-14)
            // يحمي خوادم النظام والنواة (أولوية 1-3) من Starvation الممتاز
            let has_sys_cap = unsafe {
                crate::sched::check_cap(slot, crate::cap::CapType::Spawn, crate::cap::CAP_WRITE)
            };
            let clamped_priority = if has_sys_cap {
                // مصرَّح له — لكن يُمنع منافسة النواة (1-3 محجوزة للنواة وخوادم الجذر)
                requested.max(4)
            } else {
                // عملية عادية — تخفيض فقط (أسوأ أولوية = عدد أكبر)
                // لا يُسمح بأقل من 8 (الأولوية الافتراضية للعمليات العادية)
                requested.max(8)
            };
            if unsafe { crate::sched::set_task_priority(slot, clamped_priority) } { 0 } else { u64::MAX }
        }
        SYS_GET_PRIORITY => crate::sched::get_task_priority(crate::sched::current_slot()) as u64,

        // ⑮ ذاكرة ديناميكية
        SYS_MMAP   => mmap::sys_mmap(arg1, arg2, arg3),
        SYS_MUNMAP => mmap::sys_munmap(arg1, arg2),

        // u246f DMA Allocation (NVMe)
        SYS_DMA_ALLOC => dma::sys_dma_alloc(arg1, arg2),
        SYS_PORT_CONNECT => port_connect::sys_port_connect(arg1),

        // Phase 37-D: إعادة التشغيل والإطفاء (PID 1 فقط)
        SYS_REBOOT   => process::sys_reboot(),
        SYS_SHUTDOWN => process::sys_shutdown(),

        // Phase 38-C: انتظار خروج عملية ابن
        SYS_WAITPID  => process::sys_waitpid(arg1),

        // P55-fix: تفويض وإلغاء الصلاحيات ديناميكياً
        SYS_CAP_GRANT  => cap::sys_cap_grant(arg1, arg2, arg3, arg4),
        SYS_CAP_REVOKE => cap::sys_cap_revoke(arg1, arg2, arg3),

        // P86-fix: رد مباشر على عميل عبر reply_token من sys_recv2 (بدون حد MAX_PORTS)
        SYS_REPLY => ipc::sys_reply(arg1 as usize, arg2, arg3 as usize),

        // ── syscalls اختبارية (feature-gated) ──────────────────
        #[cfg(feature = "abi-test-input")]
        SYS_FREE_FRAMES    => crate::mm::free_frames(),

        #[cfg(feature = "abi-test-input")]
        SYS_ARG_ECHO       => arg1 ^ arg2.rotate_left(1) ^ arg3.rotate_left(2) ^ arg4.rotate_left(3),

        #[cfg(feature = "abi-test-input")]
        SYS_GET_SWITCH_CNT => crate::sched::get_switch_count(),

        _ => u64::MAX,
    }
}
