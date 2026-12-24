// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Syscall — process syscalls
/// SYS_EXIT, SYS_YIELD, SYS_SPAWN, SYS_REBOOT, SYS_SHUTDOWN (Phase 37-D)
///
/// SYS_SPAWN: تحوّل من `pid == 1` → `CapType::Spawn + CAP_WRITE` (⑩)

use crate::mm::vmm;
use crate::ipc::sys_write_internal;

pub fn sys_yield() -> u64 {
    crate::sched::yield_now();
    0
}

pub fn sys_exit(exit_code: u64) -> u64 {
    sys_write_internal(b"[exit:");
    if exit_code == 0 { sys_write_internal(b"0"); }
    sys_write_internal(b"]\n");

    // Phase 38-C: تخزين exit_code في Task قبل الخروج
    let cur = crate::sched::current_slot();
    crate::sched::with_task_mut(cur, |t| {
        t.exit_code = exit_code;
    });

    crate::sched::exit_current_task();
    crate::sched::yield_now();
    // SAFETY: Task transitioned to Exited; idling until timer/reap deschedules this core.
    loop { unsafe { crate::arch::idle(); } }
}

pub fn sys_exit_group(exit_code: u64) -> u64 {
    sys_write_internal(b"[exit_group:");
    if exit_code == 0 { sys_write_internal(b"0"); }
    sys_write_internal(b"]\n");

    crate::sched::exit_thread_group(exit_code);
    crate::sched::yield_now();
    // SAFETY: Entire thread group transitioned to Exited; idling until timer/reap deschedules this core.
    loop { unsafe { crate::arch::idle(); } }
}

// ═══════════════════════════════════════════════════════════════
//  Phase 37-D: إعادة التشغيل والإطفاء عبر ACPI
// ═══════════════════════════════════════════════════════════════

/// # Safety
/// Must only be invoked after authorization checks confirm privileged PID 1.
pub unsafe fn hardware_reboot() -> ! {
    // SAFETY: Delegating to arch/platform reboot sequence in Ring 0.
    unsafe { crate::platform::hardware_reboot() }
}

/// # Safety
/// Must only be invoked after authorization checks confirm privileged PID 1.
pub unsafe fn hardware_poweroff() -> ! {
    // SAFETY: Delegating to arch/platform poweroff sequence in Ring 0.
    unsafe { crate::platform::hardware_poweroff() }
}

/// SYS_REBOOT — ندائي إعادة التشغيل
pub fn sys_reboot() -> u64 {
    let pid = crate::sched::current_pid();
    if pid != 1 { return u64::MAX - 2; } // EPERM
    // SAFETY: Caller authorized as PID 1 (init).
    unsafe { hardware_reboot() }
}

/// SYS_SHUTDOWN — ندائي الإطفاء
pub fn sys_shutdown() -> u64 {
    let pid = crate::sched::current_pid();
    if pid != 1 { return u64::MAX - 2; } // EPERM
    // SAFETY: Caller authorized as PID 1 (init).
    unsafe { hardware_poweroff() }
}

pub fn sys_spawn(elf_ptr: u64, elf_len: usize, args_ptr: u64, port_outptr: u64) -> u64 {
    use qet4_abi::syscall::{SpawnArgs, MAX_SPAWN_ARGS_BYTES};

    crate::sched::reap_pending_dead();
    let caller_slot = crate::sched::current_slot();
    if !crate::sched::check_cap(caller_slot, crate::cap::CapType::Spawn, crate::cap::CAP_WRITE) {
        return u64::MAX - 2;
    }

    if elf_len == 0 || elf_len > 8 * 1024 * 1024 { return u64::MAX; }
    if !vmm::validate_user_buffer(elf_ptr, elf_len, false) { return u64::MAX; }

    if port_outptr == 0
        || !vmm::validate_user_buffer(port_outptr, core::mem::size_of::<u64>(), true)
    {
        return u64::MAX - 1;
    }

    let mut argv_buf = alloc::vec::Vec::new();
    let mut envp_buf = alloc::vec::Vec::new();
    if args_ptr != 0 {
        let sa_size = core::mem::size_of::<SpawnArgs>();
        if !vmm::validate_user_buffer(args_ptr, sa_size, false) {
            return u64::MAX;
        }
        // SAFETY: `vmm::validate_user_buffer` verified readable `SpawnArgs` at `args_ptr`.
        let sa = unsafe { crate::mm::user_ptr::read_user::<SpawnArgs>(args_ptr) };
        if sa.argv_len > MAX_SPAWN_ARGS_BYTES as u64 || sa.envp_len > MAX_SPAWN_ARGS_BYTES as u64 {
            return u64::MAX;
        }
        if sa.argv_len > 0 {
            let len = sa.argv_len as usize;
            if sa.argv_ptr == 0 || !vmm::validate_user_buffer(sa.argv_ptr, len, false) {
                return u64::MAX;
            }
            argv_buf.resize(len, 0);
            // SAFETY: `vmm::validate_user_buffer` verified readable `argv` slice `[argv_ptr..argv_ptr + len)`.
            unsafe { crate::mm::user_ptr::copy_from_user_slice(sa.argv_ptr, &mut argv_buf); }
        }
        if sa.envp_len > 0 {
            let len = sa.envp_len as usize;
            if sa.envp_ptr == 0 || !vmm::validate_user_buffer(sa.envp_ptr, len, false) {
                return u64::MAX;
            }
            envp_buf.resize(len, 0);
            // SAFETY: `vmm::validate_user_buffer` verified readable `envp` slice `[envp_ptr..envp_ptr + len)`.
            unsafe { crate::mm::user_ptr::copy_from_user_slice(sa.envp_ptr, &mut envp_buf); }
        }
    }

    let mut elf_snapshot = alloc::vec![0u8; elf_len];
    // SAFETY: `vmm::validate_user_buffer` checked readable user ELF slice `[elf_ptr..elf_ptr + elf_len)`.
    unsafe {
        crate::mm::user_ptr::copy_from_user_slice(elf_ptr, &mut elf_snapshot);
    }
    let elf_slice = elf_snapshot.as_slice();

    match crate::sched::spawn_from_elf(elf_slice) {
        Ok(new_pid) => {
            let caller_pid = crate::sched::current_pid();
            let init_slot  = crate::sched::current_slot();
            if let Some(new_slot) = crate::sched::find_task_slot(new_pid) {
                crate::sched::with_task_mut(new_slot, |t| {
                    t.parent_pid = caller_pid;
                });
                if !argv_buf.is_empty() || !envp_buf.is_empty() {
                    crate::sched::spawn::set_task_args(new_slot, argv_buf, envp_buf);
                }
                match crate::sched::kernel_grant_port_pair(init_slot, new_slot) {
                    Ok(()) => {
                        let port_val = crate::sched::get_granted_port_index(init_slot, new_slot)
                            .map(|i| i as u64).unwrap_or(u64::MAX);
                        let _ = crate::sched::kernel_grant_cap(
                            init_slot,
                            crate::cap::Capability::new(
                                crate::cap::CapType::Endpoint,
                                new_pid,
                                crate::cap::CAP_WRITE | crate::cap::CAP_GRANT,
                            ),
                        );
                        let _ = crate::sched::kernel_grant_cap(
                            new_slot,
                            crate::cap::Capability::new(
                                crate::cap::CapType::Endpoint,
                                caller_pid,
                                crate::cap::CAP_WRITE,
                            ),
                        );
                        // SAFETY: `vmm::validate_user_buffer` checked writable u64 at `port_outptr`.
                        unsafe { crate::mm::user_ptr::write_user(port_outptr, port_val); }
                        crate::sched::activate_spawned_task(new_slot);
                        new_pid
                    }
                    Err(()) => {
                        crate::sched::spawn::clear_task_args(new_slot);
                        crate::sched::abort_embryo_task(new_slot);
                        // SAFETY: `vmm::validate_user_buffer` checked writable u64 at `port_outptr`.
                        unsafe { crate::mm::user_ptr::write_user(port_outptr, u64::MAX); }
                        u64::MAX - 3 // EMFILE: نفدت منافذ IPC
                    }
                }
            } else {
                u64::MAX
            }
        }
        Err(_) => u64::MAX,
    }
}

// ── Phase 38-C: SYS_WAITPID ───────────────────────────────────────────

/// sys_waitpid(target_pid) → (exit_code << 8 | exit_signal)
pub fn sys_waitpid(target_pid: u64) -> u64 {
    use crate::sched;
    use crate::sched::task::TaskState;

    let caller_pid = sched::current_pid();
    let cur = sched::current_slot();

    let slot = match sched::with_sched(|st| {
        let s = match st.find_slot(target_pid) {
            Some(s) => s,
            None => return Err(u64::MAX),
        };
        if let Some(t) = st.task_mut(s) {
            if t.parent_pid != caller_pid {
                return Err(u64::MAX - 1); // ECHILD
            }
            if t.state == TaskState::Exited || t.state == TaskState::Dead {
                let result = (t.exit_code << 8) | (t.exit_signal as u64);
                t.state = TaskState::Dead;
                return Err(result);
            }
        }
        Ok(s)
    }) {
        Ok(s) => s,
        Err(early_ret) => return early_ret,
    };

    loop {
        if let Some(result) = sched::with_sched(|st| {
            if let Some(me) = st.task_mut(cur) {
                me.waitpid_slot = slot;
                me.state = TaskState::Blocked;
            }
            if let Some(t) = st.task_mut(slot) {
                if t.state == TaskState::Exited || t.state == TaskState::Dead {
                    let res = (t.exit_code << 8) | (t.exit_signal as u64);
                    t.state = TaskState::Dead;
                    if let Some(me) = st.task_mut(cur) {
                        me.state = TaskState::Running;
                        me.waitpid_slot = usize::MAX;
                    }
                    return Some(res);
                }
            }
            None
        }) {
            return result;
        }

        let already_woken = sched::with_task(cur, |me| me.state != TaskState::Blocked)
            .unwrap_or(false);
        if !already_woken {
            sched::yield_now();
        }

        if let Some(ret) = sched::with_sched(|st| {
            if let Some(me) = st.task_mut(cur) {
                me.waitpid_slot = usize::MAX;
            }
            match st.task_mut(slot) {
                Some(t) => {
                    if t.state == TaskState::Exited || t.state == TaskState::Dead {
                        let result = (t.exit_code << 8) | (t.exit_signal as u64);
                        t.state = TaskState::Dead;
                        Some(result)
                    } else {
                        None
                    }
                }
                None => Some(u64::MAX),
            }
        }) {
            return ret;
        }
    }
}

/// قراءة وسائط الإطلاق `argv`/`envp` الخاصة بالعملية الحالية
pub fn sys_get_args(out_ptr: u64, out_cap: usize) -> u64 {
    let slot = crate::sched::current_slot();
    crate::sched::spawn::read_task_args(slot, out_ptr, out_cap)
}

/// قراءة الوقت الرتيب بالنانوثانية منذ إقلاع النواة
pub fn sys_get_time() -> u64 {
    crate::platform::monotonic_ns()
}

/// تعليق العملية الحالية حتى انقضاء `ns` نانوثانية على الأقل
pub fn sys_sleep(ns: u64) -> u64 {
    if ns == 0 {
        crate::sched::yield_now();
        return 0;
    }
    let deadline = crate::platform::monotonic_ns().saturating_add(ns);
    let slot = crate::sched::current_slot();
    while crate::platform::monotonic_ns() < deadline {
        if !crate::sched::sleep_until_ns(slot, deadline) {
            break;
        }
        crate::sched::yield_now();
        let _ = crate::sched::consume_sleep_timed_out(slot);
    }
    0
}

/// قراءة معلومات الإقلاع الآمنة (`UserBootInfo`) إلى بافر المستخدم
pub fn sys_get_boot_info(out_ptr: u64) -> u64 {
    use qet4_abi::syscall::UserBootInfo;
    if !vmm::validate_user_buffer(out_ptr, core::mem::size_of::<UserBootInfo>(), true) {
        return u64::MAX;
    }
    let slot = crate::sched::current_slot();
    let include_hw = crate::sched::current_pid() == 1
        || crate::sched::check_cap(slot, crate::cap::CapType::DeviceMap, crate::cap::CAP_READ);
    let info = crate::platform::boot_info_snapshot(include_hw);
    // SAFETY: `vmm::validate_user_buffer` verified writable `UserBootInfo` at `out_ptr`.
    unsafe { crate::mm::user_ptr::write_user(out_ptr, info); }
    0
}
