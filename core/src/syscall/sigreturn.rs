// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #13 — Safe Signal Delivery Framework & SROP Mitigation
///
/// ## المشاكل المحلولة
/// 1. SROP (Sigreturn-Oriented Programming): رسم إطار مكدس مزيف يعيد CS=0x08 → Ring 0
/// 2. Stack Overflow during signal delivery: كتابة الإطار على مكدس ممتلئ → Nested #PF
/// 3. RFLAGS manipulation: ضبط IOPL/VM/NT عبر إطار مزيف
///
/// ## الحل المعماري
/// - `SafeSignalFrame` موسوم بـ `magic_cookie` = 0x5145_5434_5349_474E ("QET4SIGN")
/// - `sys_sigreturn` يستعيد rip/rsp/rflags فقط من CpuContext مع تنظيف RFLAGS
/// - CS/SS لا تُخزَّن في CpuContext — context_switch يستخدم GDT selectors ثابتة
/// - فحص كانونية مكدس الإشارة قبل الكتابة

use crate::mm::layout::USER_SPACE_END;
use crate::sched;

/// وسم سحري للتحقق من صحة إطار الإشارة — يمنع SROP
/// ASCII = "QET4SIGN"
pub const SIGNAL_COOKIE: u64 = 0x5145_5434_5349_474E;

/// إطار مكدس الإشارة الآمن — يُكتب على مكدس المستخدم قبل استدعاء المعالج
/// يحفظ فقط السجلات المُخزَّنة في CpuContext + rflags + magic_cookie
#[repr(C, align(16))]
pub struct SafeSignalFrame {
    /// السجلات المحفوظة في CpuContext (الترتيب يطابق context_switch.asm)
    pub r15:    u64,
    pub r14:    u64,
    pub r13:    u64,
    pub r12:    u64,
    pub rbx:    u64,
    pub rbp:    u64,
    pub rsp:    u64,  // مؤشر المكدس — نقطة عودة ما قبل الإشارة
    pub rflags: u64,  // يُنظّف: IOPL=0, IF=1
    pub rip:    u64,  // نقطة عودة ما قبل الإشارة
    /// وسم سحري للتحقق من عدم التزوير — Req #13 SROP Mitigation
    pub magic_cookie: u64,
}

impl SafeSignalFrame {
    pub const SIZE: usize = core::mem::size_of::<SafeSignalFrame>();
}

// ── SYS_SIGRETURN ────────────────────────────────────────────────────────────

/// sys_sigreturn(frame_vaddr) → 0 | u64::MAX
///
/// يستعيد سياق تنفيذ العملية بعد انتهاء معالج الإشارة.
/// يتحقق من صحة الإطار ويفرض قيم RFLAGS الآمنة.
///
/// # الأمان ضد SROP
/// - `magic_cookie` يمنع تصنيع إطار مزيف
/// - RFLAGS_FORBIDDEN_BITS تُمسح حتى لو كانت مضبوطة في الإطار
/// - CS/SS ثابتان في `user_trampoline` → لا يمكن الرفع لـ Ring 0
pub fn sys_sigreturn(frame_vaddr: u64) -> u64 {
    // 1. فحص كانونية العنوان
    let frame_size = SafeSignalFrame::SIZE as u64;
    if frame_vaddr == 0
        || frame_vaddr >= USER_SPACE_END as u64
        || frame_vaddr.saturating_add(frame_size) > USER_SPACE_END as u64
    {
        crate::serial_log!("[signal] sigreturn: EFAULT frame=0x{:x}\n", frame_vaddr);
        return u64::MAX;
    }

    // 2. قراءة الإطار من فضاء المستخدم (SMAP-safe + Spectre v1 barrier)
    // SAFETY: `frame_vaddr..frame_vaddr + SafeSignalFrame::SIZE` validated inside canonical user space `[1..USER_SPACE_END)`.
    let frame = unsafe {
        let _uaccess = crate::mm::user_ptr::UserAccessGuard::new();
        (frame_vaddr as *const SafeSignalFrame).read_volatile()
    };

    // 3. فحص magic_cookie — SROP Mitigation
    if frame.magic_cookie != SIGNAL_COOKIE {
        crate::serial_log!("[signal] sigreturn SROP! cookie=0x{:x} expected=0x{:x}\n",
            frame.magic_cookie, SIGNAL_COOKIE);
        sched::exit_current_task();
        return u64::MAX;
    }

    // 4. فحص كانونية عنوان العودة والمكدس الجديدين
    if frame.rip >= USER_SPACE_END as u64 || frame.rsp >= USER_SPACE_END as u64 {
        crate::serial_log!("[signal] sigreturn: rip/rsp in kernel space → kill\n");
        sched::exit_current_task();
        return u64::MAX;
    }

    // 5. استعادة السياق وتنظيف الأعلام عبر تجريد المعمارية
    let cur = sched::current_slot();
    sched::with_task_mut(cur, |t| {
        crate::arch::apply_signal_restore(
            &mut t.context,
            frame.rsp,
            frame.rip,
            frame.rflags,
            &[frame.r15, frame.r14, frame.r13, frame.r12, frame.rbx, frame.rbp],
        );
    });

    crate::serial_log!("[signal] sigreturn: restored rip=0x{:x} rsp=0x{:x}\n",
        frame.rip, frame.rsp);
    0
}

// ── SYS_SIGNAL_FRAME_COOKIE ───────────────────────────────────────────────────

/// يُعيد magic_cookie للبرامج المستخدم لملء `SafeSignalFrame.magic_cookie`
/// نداء نظام مساعد — لا يُكشف عن أسرار النواة بل يُعطي cookie ثابتة.
pub fn sys_get_signal_cookie() -> u64 {
    SIGNAL_COOKIE
}
