// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Syscall — I/O syscalls (8.3 Deprecation)
///
/// SYS_WRITE: يبقى — يكتب على COM1 Serial
/// SYS_DRAW: مُهمَل ❌ — input_server يستخدم VGA_TEXT_BASE مباشرة أو يُلغى
/// SYS_READ_KEY: مُهمَل ❌ — input_server يستخدم SYS_IRQ_LISTEN(1, bit) + SYS_PORT_IO(0x60)

use crate::mm::vmm;

/// SYS_WRITE — يكتب على COM1 Serial (يبقى)
///
/// P23-fix: يتطلب CapType::Io لمنع أي عملية من تلويث سجلات التشخيص.
/// العمليات بدون Io cap → u64::MAX (EACCES)
pub fn sys_write(ptr: u64, len: usize) -> u64 {
    if len > 4096 { return u64::MAX; }
    // P23-fix: فحص Io capability — يمنع التزوير والإغراق من العمليات غير المرخّصة
    let slot = crate::sched::current_slot();
    let has_io = unsafe {
        crate::sched::check_cap(slot, crate::cap::CapType::Io, crate::cap::CAP_WRITE)
    };
    if !has_io { return u64::MAX; } // EACCES
    if !vmm::validate_user_buffer(ptr, len, false) { return u64::MAX; }
    unsafe {
        let slice = core::slice::from_raw_parts(ptr as *const u8, len);
        crate::ipc::sys_write_internal(slice);
    }
    0
}

/// SYS_DRAW — مُهمَل ❌
/// استخدم VGA_TEXT_BASE مباشرة عبر SYS_DEV_MAP أو احذف الميزة
#[allow(unused_variables)]
pub fn sys_draw(col: usize, row: usize, packed: u64) -> u64 {
    u64::MAX // ENOSYS
}

/// SYS_READ_KEY — ⚠️ Shim مؤقت حتى تحديث input_server
///
/// input_server لا يزال يستدعي هذا الـ syscall.
/// يبقى فعّالاً حتى يُحدَّث input_server ليعتمد على:
///   SYS_IRQ_LISTEN(1, bit) + SYS_WAIT_SIGNAL(bit) + SYS_PORT_IO(0x60)
pub fn sys_read_key() -> u64 {
    use crate::ipc::INPUT_SERVER_PID;
    use core::sync::atomic::Ordering;
    let caller_pid = unsafe { crate::sched::current_pid() };
    if caller_pid != INPUT_SERVER_PID.load(Ordering::Acquire) {
        return u64::MAX - 1; // EACCES — ليس input_server
    }
    match unsafe { crate::arch::current::keyboard::read_scancode() } {
        Some(sc) => sc as u64,
        None     => 0x100, // لا مفتاح جاهز
    }
}
