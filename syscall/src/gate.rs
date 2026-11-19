// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// syscall/src/gate.rs
//
// حارس الصلاحيات — بوابة التحقق من Capabilities
// =================================================
// نداءات عتادية حساسة لا تمر إلا بـ Capability صريحة

use qet4_cap::{CSpace, CapType, CAP_READ, CAP_WRITE};
use crate::error::{EPERM, SysResult};
use crate::numbers::*;

/// تصنيف النداء من حيث الحساسية
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyscallClass {
    /// أي عملية مسموح لها (yield, exit, read_key, إلخ)
    Unprivileged,
    /// يتطلب Cap::Irq + CAP_READ
    RequiresIrq,
    /// يتطلب Cap::Io + CAP_WRITE
    RequiresIo,
    /// يتطلب Cap::DeviceMap + CAP_WRITE
    RequiresDeviceMap,
    /// يتطلب Cap::ShmHandle + CAP_GRANT (لنقل ملكية SHM)
    RequiresShmGrant,
    /// يتطلب Cap::Spawn + CAP_WRITE
    RequiresSpawn,
}

/// تصنيف رقم النداء
pub fn classify(num: u64) -> SyscallClass {
    match num {
        SYS_IRQ_LISTEN | SYS_IRQ_ACK  => SyscallClass::RequiresIrq,
        SYS_PORT_IO                    => SyscallClass::RequiresIo,
        SYS_DEV_MAP | SYS_DMA_ALLOC   => SyscallClass::RequiresDeviceMap,
        SYS_SHM_GRANT                  => SyscallClass::RequiresShmGrant,
        SYS_SPAWN                      => SyscallClass::RequiresSpawn,
        _                              => SyscallClass::Unprivileged,
    }
}

/// فحص بوابة الصلاحيات
///
/// يُعيد `0` إذا مُنح المرور، أو `EPERM` إذا الـ Capability مفقودة
pub fn check_gate(num: u64, cspace: &CSpace) -> SysResult {
    match classify(num) {
        SyscallClass::Unprivileged  => 0, // مسموح دائماً

        SyscallClass::RequiresIrq   =>
            if cspace.lookup(CapType::Irq, CAP_READ).is_ok() { 0 } else { EPERM },

        SyscallClass::RequiresIo    =>
            if cspace.lookup(CapType::Io, CAP_WRITE).is_ok() { 0 } else { EPERM },

        SyscallClass::RequiresDeviceMap =>
            if cspace.lookup(CapType::DeviceMap, CAP_WRITE).is_ok() { 0 } else { EPERM },

        SyscallClass::RequiresShmGrant =>
            if cspace.lookup(CapType::ShmHandle, CAP_WRITE).is_ok() { 0 } else { EPERM },

        SyscallClass::RequiresSpawn =>
            if cspace.lookup(CapType::Spawn, CAP_WRITE).is_ok() { 0 } else { EPERM },
    }
}
