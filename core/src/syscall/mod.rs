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
pub mod fastpath;     // Req #2 & #61: IPC Fastpath < 150 Cycles
mod dma_direct;
mod device; // Req #40: User-Space Driver Direct I/O   // Req #29: Kernel-Bypass DMA
mod task_primitives; // Req #6: Microkernel Primitive Syscalls
mod sigreturn;
pub(crate) mod futex;      // Req #17: Futex Subsystem       // Req #13: Safe Signal Return & SROP Mitigation

// أرقام syscalls — من qet4_abi::syscall عبر ipc/syscall_numbers.rs (المصدر الوحيد للحقيقة)
use crate::ipc::syscall_numbers::*;

#[no_mangle]
pub extern "C" fn syscall_dispatch(
    num: u64,
    arg1: u64,
    arg2: u64,
    arg3: u64,
    arg4: u64,
    arg5: u64,
    arg6: u64,
) -> u64 {
    let _ = (arg5, arg6);
    match num {
        SYS_YIELD        => process::sys_yield(),
        SYS_EXIT         => process::sys_exit(arg1),
        SYS_SPAWN        => process::sys_spawn(arg1, arg2 as usize, arg3, arg4),

        SYS_WRITE        => io::sys_write(arg1, arg2 as usize),

        SYS_SEND         => ipc::sys_send(arg1 as usize, arg2, arg3 as usize),
        SYS_RECV         => ipc::sys_recv(arg1, arg2 as usize),
        SYS_RECV2        => ipc::sys_recv2(arg1, arg2 as usize),
        SYS_GET_SENDER   => ipc::sys_get_sender(),

        SYS_GET_FB_INFO  => graphics::sys_get_fb_info(arg1),

        SYS_SIGNAL       => signal::sys_signal(arg1, arg2),
        SYS_WAIT_SIGNAL  => signal::sys_wait_signal(arg1),

        SYS_IRQ_LISTEN   => irq::sys_irq_listen(arg1, arg2),
        SYS_IRQ_ACK      => irq::sys_irq_ack(arg1),
        SYS_PORT_IO      => irq::sys_port_io(arg1, arg2, arg3, arg4), // ⑯ arg4=width
        SYS_DEV_MAP      => irq::sys_dev_map(arg1, arg2, arg3),

        SYS_SHM_CREATE   => shm::sys_shm_create(arg1),
        SYS_SHM_MAP      => shm::sys_shm_map(arg1, arg2, arg3, arg4, arg5),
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
            let has_sys_cap =
                crate::sched::check_cap(slot, crate::cap::CapType::Spawn, crate::cap::CAP_WRITE);
            let clamped_priority = if has_sys_cap {
                // مصرَّح له — لكن يُمنع منافسة النواة (1-3 محجوزة للنواة وخوادم الجذر)
                requested.max(4)
            } else {
                // عملية عادية — تخفيض فقط (أسوأ أولوية = عدد أكبر)
                requested.max(8)
            };
            if crate::sched::set_task_priority(slot, clamped_priority) { 0 } else { u64::MAX }
        }
        SYS_GET_PRIORITY => crate::sched::get_task_priority(crate::sched::current_slot()) as u64,

        // ⑮ ذاكرة ديناميكية
        SYS_MMAP     => mmap::sys_mmap(arg1, arg2, arg3),
        SYS_MUNMAP   => mmap::sys_munmap(arg1, arg2),
        SYS_MPROTECT => mmap::sys_mprotect(arg1, arg2, arg3),

        // DMA Allocation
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

        // Req #2: IPC Fastpath < 150 Cycles (Zero-Copy Register Transfer)
        SYS_FASTPATH_CALL =>
            fastpath::sys_fastpath_call(arg1, arg2, arg3, arg4, arg5),
        SYS_FASTPATH_REPLY_RECV =>
            fastpath::sys_fastpath_reply_recv(arg1, arg2),
        // ── syscalls اختبارية (feature-gated) ──────────────────
        #[cfg(feature = "abi-test-input")]
        SYS_FREE_FRAMES    => {
            crate::sched::reap_pending_dead();
            crate::mm::free_frames() + crate::mm::cpu_cache::total_cached_frames()
        }

        #[cfg(feature = "abi-test-input")]
        SYS_ARG_ECHO       => arg1 ^ arg2.rotate_left(1) ^ arg3.rotate_left(2) ^ arg4.rotate_left(3) ^ arg5.rotate_left(4) ^ arg6.rotate_left(5),

        #[cfg(feature = "abi-test-input")]
        SYS_GET_SWITCH_COUNT => crate::sched::get_switch_count(),

        // Req #6: Microkernel Primitive Syscalls (Root Task Loader Architecture)
        SYS_ASPACE_CREATE => task_primitives::sys_aspace_create(),
        SYS_THREAD_CREATE => task_primitives::sys_thread_create(arg1, arg2),
        SYS_THREAD_START  => task_primitives::sys_thread_start(arg1, arg2, arg3),

        // Req #7: Untyped Memory Capability & Dynamic Quota
        SYS_UNTYPED_RETYPE => crate::mm::untyped::sys_untyped_retype(arg1, arg2, arg3),

        // Req #8: Direct IRQ to Driver Binding
        SYS_IRQ_BIND_FAST  => crate::irq::direct::sys_irq_bind_fast(arg1, arg2, arg3),

        // Req #13: Safe Signal Return (SROP Mitigation)
        SYS_SIGRETURN       => sigreturn::sys_sigreturn(arg1),
        SYS_GET_SIG_COOKIE  => sigreturn::sys_get_signal_cookie(),

        // Req #15: PAT Init syscall (يُستدعى من init أو مشغّل مُمَيّز فقط)
        SYS_PAT_INIT => {
            let slot = crate::sched::current_slot();
            if crate::sched::current_pid() == 1
                || crate::sched::check_cap(slot, crate::cap::CapType::DeviceMap, crate::cap::CAP_WRITE)
            {
                crate::mm::dma_buf::init_pat();
                0
            } else {
                u64::MAX
            }
        },

        // Req #17: Futex Subsystem
        SYS_FUTEX_WAIT => futex::sys_futex_wait(arg1, arg2 as u32, arg3, arg4),
        SYS_FUTEX_WAKE => futex::sys_futex_wake(arg1, arg2 as u32),

        // Req #18: Multi-Source Async Waitset Multiplexer
        SYS_WAITSET_CREATE => crate::ipc::waitset::sys_waitset_create(),
        SYS_WAITSET_WAIT   => crate::ipc::waitset::sys_waitset_wait(arg1, arg2, arg3, arg4),

        // Req #19: Fault Reflection
        SYS_FAULT_RECV => crate::ipc::fault::sys_fault_recv(arg1),

        // Req #10: One-Shot Reply Tokens
        SYS_CALL_REPLY  => crate::ipc::reply::sys_call_reply(arg1 as usize, arg2, arg3 as usize),
        SYS_REPLY_RECV  => crate::ipc::reply::sys_reply_recv(arg1, arg2, arg3 as usize),

        // ── Req #27: Hot-Swap Service Migration ──────────────────────────
        SYS_PORT_FREEZE     => crate::ipc::hot_swap::sys_port_freeze(arg1),
        SYS_PORT_MIGRATE    => crate::ipc::hot_swap::sys_port_migrate(arg1, arg2 as usize, arg3),
        SYS_PORT_UNFREEZE   => crate::ipc::hot_swap::sys_port_unfreeze(arg1),

        // ── Req #29: Kernel-Bypass DMA ───────────────────────────────────
        SYS_PCI_BIND_DQ     => dma_direct::sys_pci_bind_direct_queue(
                                   arg1 as u16, arg2 as u32, arg3, arg4,
                                   if arg5 != 0 { arg5 as u32 } else { (arg2 >> 32) as u32 }),

        // ── Req #30: Snapshot Engine ──────────────────────────────────────
        SYS_SNAPSHOT_TAKE     => crate::ipc::snapshot::sys_snapshot_take(),
        SYS_SNAPSHOT_ROLLBACK => crate::ipc::snapshot::sys_snapshot_rollback(),

        // ── Req #42: User-Space I/O Port Access ─────────────────────────────
        SYS_IOPORT_IN8  => io::sys_ioport_in8(arg1),
        SYS_IOPORT_OUT8 => io::sys_ioport_out8(arg1, arg2),

        // ── Req #43: Kernel Log Ring Buffer ──────────────────────────────
        SYS_LOG_READ    => sys_log_read(arg1, arg2 as usize),

        // ── Req #44: Memory Quota ─────────────────────────────────────────
        SYS_MEM_QUOTA_GET => sys_mem_quota_get(),

        // ── Req #40: User-Space Driver Direct I/O Framework ─────────────────
        SYS_DEVICE_MAP_MMIO   => device::sys_device_map_mmio(arg1, arg2, arg3),
        SYS_IRQ_BIND_ENDPOINT => device::sys_irq_bind_endpoint(arg1, arg2),
        SYS_PCI_CONFIG_READ   => device::sys_pci_config_read(arg1, arg2),
        SYS_DEVICE_UNMAP_MMIO => device::sys_device_unmap_mmio(arg1, arg2),

        SYS_GET_TIME          => process::sys_get_time(),
        SYS_SLEEP             => process::sys_sleep(arg1),
        SYS_DMA_FREE          => dma::sys_dma_free(arg1, arg2),
        SYS_GET_ARGS          => process::sys_get_args(arg1, arg2 as usize),
        SYS_GET_BOOT_INFO     => process::sys_get_boot_info(arg1),
        SYS_ASPACE_MAP        => task_primitives::sys_aspace_map(arg1, arg2, arg3, arg4),
        SYS_ASPACE_UNMAP      => task_primitives::sys_aspace_unmap(arg1, arg2),
        SYS_EXIT_GROUP        => process::sys_exit_group(arg1),
        SYS_SET_TLS           => task_primitives::sys_set_tls(arg1),
        SYS_GET_TLS           => task_primitives::sys_get_tls(),
        SYS_PCI_ENUM          => device::sys_pci_enum(arg1, arg2),
        SYS_EP_CREATE         => crate::ipc::endpoint::sys_ep_create(),
        SYS_CAP_MINT          => crate::ipc::endpoint::sys_cap_mint(arg1, arg2, arg3, arg4),
        SYS_CAP_CLOSE         => crate::ipc::endpoint::sys_cap_close(arg1),
        SYS_IPC_OP            => crate::ipc::endpoint::sys_ipc_op(arg1, arg2, arg3, arg4, arg5),
        SYS_WAITSET_CTL       => crate::ipc::waitset::sys_waitset_ctl(arg1, arg2, arg3, arg4, arg5),
        SYS_PCI_CFG_CTRL      => device::sys_pci_cfg_ctrl(arg1, arg2, arg3, arg4),

        _ => u64::MAX,
    }
}

/// نسخ حتى `len` بايت من بافر سجلات النواة إلى مصفوفة المستخدم
fn sys_log_read(ptr: u64, len: usize) -> u64 {
    use crate::cap::{CapType, CAP_READ};
    let slot = crate::sched::current_slot();
    if !crate::sched::check_cap_target(slot, CapType::Io, 0, CAP_READ) { return u64::MAX; }

    if len == 0 || len > crate::debug::LOG_BUFFER_SIZE { return u64::MAX; }
    if !crate::mm::vmm::validate_user_buffer(ptr, len, true) { return u64::MAX; }

    let mut tmp = alloc::vec![0u8; len];
    let read_len = crate::debug::klog_read(&mut tmp);
    // SAFETY: `vmm::validate_user_buffer` verified writable user buffer `[ptr..ptr + len)`.
    unsafe {
        crate::mm::user_ptr::copy_to_user_slice(ptr, &tmp[..read_len]);
    }
    read_len as u64
}

// ── Req #44: sys_mem_quota_get — قراءة معلومات كوتا الذاكرة ────────────────

fn sys_mem_quota_get() -> u64 {
    let slot = crate::sched::current_slot();
    let tg_idx = crate::sched::slot_tg_idx(slot);
    crate::mm::aspace::with_group(tg_idx, |g| {
        let used = g.mem_pages.load(core::sync::atomic::Ordering::Relaxed) as u64;
        let max  = g.mem_quota as u64;
        used | (max << 32)
    }).unwrap_or(u64::MAX)
}
