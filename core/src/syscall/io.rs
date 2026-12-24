// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Syscall — I/O syscalls (Pure Microkernel)
///
/// SYS_WRITE / SYS_IOPORT_IN8 / SYS_IOPORT_OUT8

use crate::mm::vmm;

/// SYS_WRITE — يكتب على COM1 Serial
pub fn sys_write(ptr: u64, len: usize) -> u64 {
    if len > 4096 { return u64::MAX; }
    let slot = crate::sched::current_slot();
    if !crate::sched::check_cap_target(slot, crate::cap::CapType::Io, 0, crate::cap::CAP_WRITE) {
        return u64::MAX;
    }
    if !vmm::validate_user_buffer(ptr, len, false) { return u64::MAX; }
    let mut kbuf = [0u8; 512];
    let mut off = 0usize;
    while off < len {
        let chunk = (len - off).min(kbuf.len());
        // SAFETY: `vmm::validate_user_buffer` verified readable user buffer `[ptr..ptr + len)`.
        unsafe {
            crate::mm::user_ptr::copy_from_user_slice(ptr + off as u64, &mut kbuf[..chunk]);
        }
        crate::ipc::sys_write_internal(&kbuf[..chunk]);
        off += chunk;
    }
    0
}

pub fn sys_ioport_in8(port: u64) -> u64 {
    use crate::cap::{CapType, CAP_READ};
    if !crate::platform::supports_port_io() { return u64::MAX; }

    let p = port as u16;
    let cap_target = match crate::platform::io_port_cap_target(p) {
        Some(t) if t == 0x60 || t == 0x61 || t == 0x70 => t,
        _ => return u64::MAX,
    };

    let slot = crate::sched::current_slot();
    if !crate::sched::check_cap_target(slot, CapType::Io, cap_target, CAP_READ) {
        return u64::MAX;
    }

    // SAFETY: Caller holds target-bound `CapType::Io` and `p` is restricted to platform legacy 8-bit ports.
    unsafe { crate::platform::port_in8(p) as u64 }
}

pub fn sys_ioport_out8(port: u64, val: u64) -> u64 {
    use crate::cap::{CapType, CAP_WRITE};
    if !crate::platform::supports_port_io() { return u64::MAX; }

    let p = port as u16;
    let cap_target = match crate::platform::io_port_cap_target(p) {
        Some(t) if t == 0x60 || t == 0x61 || t == 0x70 => t,
        _ => return u64::MAX,
    };

    let slot = crate::sched::current_slot();
    if !crate::sched::check_cap_target(slot, CapType::Io, cap_target, CAP_WRITE) {
        return u64::MAX;
    }

    // SAFETY: Caller holds target-bound `CapType::Io` and `p` is restricted to platform legacy 8-bit ports.
    unsafe { crate::platform::port_out8(p, val as u8); }
    0
}
