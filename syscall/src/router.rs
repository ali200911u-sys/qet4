// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// syscall/src/router.rs
//
// الموزع النقي — آلة حالات حتمية لتوجيه نداءات النظام
// ======================================================
// لا حالة عامة | لا alloc | آلة حتمية قابلة للتحقق

use crate::error::*;
use crate::gate::check_gate;
use crate::numbers::*;
use crate::sanitize::check_user_ptr;
use qet4_cap::CSpace;

/// معاملات نداء النظام الأربعة
#[derive(Debug, Clone, Copy)]
pub struct SyscallArgs {
    pub num:  u64,
    pub arg1: u64,
    pub arg2: u64,
    pub arg3: u64,
    pub arg4: u64,
}

/// نتيجة التوجيه — ما الذي يجب على الكرنل فعله
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteDecision {
    /// رفض فوري مع كود الخطأ
    Reject(u64),
    /// توجيه لخدمة exit
    Exit(u64),
    /// توجيه لخدمة yield
    Yield,
    /// توجيه لخدمة send (port_idx, ptr, len)
    Send(usize, u64, usize),
    /// توجيه لخدمة recv (buf_ptr, buf_len)
    Recv(u64, usize),
    /// توجيه لخدمة spawn (elf_ptr, elf_len, priority)
    Spawn(u64, usize, u64),
    /// نداءات IRQ عتادية (num, arg1, arg2)
    Hardware(u64, u64, u64),
    /// نداءات ذاكرة مشتركة (num, arg1, arg2)
    Shm(u64, u64, u64),
    /// ضبط الأولوية (priority)
    SetPriority(u64),
    /// نداء mmap/munmap (ptr, len)
    Mmap(u64, u64),
    /// نداء مسموح عام (يُمرَّر للكرنل كما هو)
    Generic(u64),
}

/// الموزع المركزي — آلة حالات حتمية
///
/// يُنجز ثلاث مراحل بالترتيب:
/// 1. رفض الأرقام غير المعروفة (ENOSYS)
/// 2. فحص Capability (EPERM)
/// 3. تطهير المؤشرات وبناء RouteDecision
pub fn dispatch(args: SyscallArgs, cspace: &CSpace) -> RouteDecision {

    // ── [1] رفض الأرقام غير المعروفة ─────────────────────────────────
    if args.num > SYS_MAX {
        return RouteDecision::Reject(ENOSYS);
    }

    // ── [2] فحص Capability ────────────────────────────────────────────
    let gate = check_gate(args.num, cspace);
    if gate != 0 {
        return RouteDecision::Reject(gate);
    }

    // ── [3] التوجيه مع تطهير المؤشرات ────────────────────────────────
    match args.num {

        SYS_EXIT  => RouteDecision::Exit(args.arg1),
        SYS_YIELD => RouteDecision::Yield,

        SYS_SEND => {
            // arg2=ptr, arg3=len
            let err = check_user_ptr(args.arg2, args.arg3);
            if err != 0 { return RouteDecision::Reject(err); }
            RouteDecision::Send(args.arg1 as usize, args.arg2, args.arg3 as usize)
        }

        SYS_RECV | SYS_RECV2 => {
            // arg1=buf_ptr, arg2=buf_len
            let err = check_user_ptr(args.arg1, args.arg2);
            if err != 0 { return RouteDecision::Reject(err); }
            RouteDecision::Recv(args.arg1, args.arg2 as usize)
        }

        SYS_SPAWN => {
            // arg1=elf_ptr, arg2=elf_len, arg4=priority
            let err = check_user_ptr(args.arg1, args.arg2);
            if err != 0 { return RouteDecision::Reject(err); }
            RouteDecision::Spawn(args.arg1, args.arg2 as usize, args.arg4)
        }

        SYS_WRITE | SYS_DRAW_FB => {
            // arg1=ptr, arg2=len
            let err = check_user_ptr(args.arg1, args.arg2);
            if err != 0 { return RouteDecision::Reject(err); }
            RouteDecision::Generic(args.num)
        }

        SYS_IRQ_LISTEN | SYS_IRQ_ACK |
        SYS_PORT_IO    | SYS_DEV_MAP |
        SYS_DMA_ALLOC  =>
            RouteDecision::Hardware(args.num, args.arg1, args.arg2),

        SYS_SHM_CREATE | SYS_SHM_MAP |
        SYS_SHM_GRANT  | SYS_SHM_UNMAP =>
            RouteDecision::Shm(args.num, args.arg1, args.arg2),

        SYS_SET_PRIORITY =>
            RouteDecision::SetPriority(args.arg1),

        SYS_MMAP | SYS_MUNMAP =>
            RouteDecision::Mmap(args.arg1, args.arg2),

        // النداءات العامة المسموحة (GET_SENDER, READ_KEY, GET_FB_INFO, إلخ)
        _ => RouteDecision::Generic(args.num),
    }
}
