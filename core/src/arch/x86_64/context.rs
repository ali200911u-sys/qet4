// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! ArchContext — حالة المعمارية الخاصة بكل عملية (x86_64)
//!
//! يحتوي كل البيانات الخاصة بالمعمارية التي يجب حفظها/استعادتها
//! عند context switch. حالياً: FPU/SSE state فقط (FXSAVE/FXRSTOR).
//!
//! مستقبلاً: يمكن إضافة AVX state (XSAVE)، debug registers، إلخ.

// ── CpuContext — سياق السجلات لكل عملية ──────────────────────────────
//
// ⚠️ الترتيب حرج: context_switch.asm يعتمد ترتيب هذه الحقول بالضبط.
// أي تعديل في الترتيب يكسر الـ assembly بصمت.
// هذا هو السبب في تعريف CpuContext هنا (مع الـ assembly) لا في sched/task.rs.

/// سياق سجلات المعالج لكل عملية — x86_64
///
/// يحتوي callee-saved registers فقط (rbx, rbp, r12-r15, rsp)
/// + rip الافتراضي (عبر user_trampoline)
/// + rflags للـ safety.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct CpuContext {
    pub r15:    u64,
    pub r14:    u64,
    pub r13:    u64,
    pub r12:    u64,
    pub rbx:    u64,
    pub rbp:    u64,
    pub rsp:    u64,
    pub rflags: u64,
    pub rip:    u64,
}

impl CpuContext {
    pub const fn zero() -> Self {
        CpuContext {
            r15: 0, r14: 0, r13: 0, r12: 0,
            rbx: 0, rbp: 0, rsp: 0, rflags: 0, rip: 0,
        }
    }
}

/// بناء سياق أولي لعملية جديدة — يُستدعى من spawn_from_elf
///
/// يكتب fake stack frame على مكدس النواة يجعل context_switch
/// يقفز لـ user_trampoline عند أول جدولة للعملية.
///
/// ## سبب استخدام kstack_top_phys بدل kstack_top الافتراضي:
/// منطقة كتابة الـ frame (0xA000_xxxx) خارج نطاق الـ identity map (0-2GB).
/// لذلك نكتب عبر العنوان الفيزيائي المباشر (phys < 2GB → identity mapped).
/// العنوان الافتراضي kstack_top يُستخدم فقط لحساب CpuContext.rsp.
///
/// التصميم (من أعلى لأسفل، كل عنصر u64):
///   [kstack_top - 8 ]  ← user_trampoline (return address)
///   [kstack_top - 16]  ← 0 (fake r15)
///   [kstack_top - 24]  ← 0 (fake r14)
///   [kstack_top - 32]  ← entry_point (fake r13 — يقرأه trampoline)
///   [kstack_top - 40]  ← user_stack_top (fake r12 — يقرأه trampoline)
///   [kstack_top - 48]  ← 0 (fake rbx)
///   [kstack_top - 56]  ← 0 (fake rbp)
///   [kstack_top - 64]  ← 0x202 (rflags: IF=1 + reserved)
///
/// CpuContext.rsp يُشير لـ kstack_top - 64 (أسفل الـ frame)
pub unsafe fn build_initial_context(
    kstack_top:     u64,   // العنوان الافتراضي لقمة المكدس (للحساب)
    kstack_top_phys: u64,  // العنوان الفيزيائي لقمة المكدس (للكتابة)
    entry_point:    u64,
    user_stack_top: u64,
) -> CpuContext {
    // نكتب عبر DPM (phys_to_virt_ptr) — آمن تحت 2MB (بعد REQ-95) وفوق 4GB
    // ترتيب الاستعادة في context_switch: popfq, pop r15, r14, r13, r12, rbp, rbx, ret
    let sp = crate::mm::phys_to_virt_ptr(kstack_top_phys) as *mut u64;
    sp.sub(1).write_volatile(super::cpu::user_trampoline as *const () as u64); // ret → user_trampoline
    sp.sub(2).write_volatile(0);              // pop rbx = 0
    sp.sub(3).write_volatile(0);              // pop rbp = 0
    sp.sub(4).write_volatile(entry_point);    // pop r12 = entry_point (trampoline: push r12 = RIP)
    sp.sub(5).write_volatile(user_stack_top); // pop r13 = user_stack_top (trampoline: push r13 = RSP)
    sp.sub(6).write_volatile(0);              // pop r14 = 0
    sp.sub(7).write_volatile(0);              // pop r15 = 0
    sp.sub(8).write_volatile(0x002);          // popfq = RFLAGS (IF=0, reserved bit 1 set)
    // P186-fix: 0x002 بدل 0x202 — IF=0 يُبقي المقاطعات معطّلة طوال context_switch
    // في النواة حتى يُفعّلها iretq عند العودة الحقيقية لـ Ring 3.
    // بدون هذا: popfq يُفعّل IF=1 داخل النواة قبل user_trampoline بعشرات التعليمات،
    // فتصل مقاطعة وتجد GS=0 (بعد swapgs في trampoline) → #PF Ring 0 فوري.

    // CpuContext.rsp يُشير للعنوان الافتراضي (يستخدمه context_switch)
    CpuContext { rsp: kstack_top - 64, ..CpuContext::zero() }
}

// ── Req #21: XSAVE/XRSTOR Extended CPU State ─────────────────────────────
//
// بافر يتسع لـ: FXSAVE(512) + XSAVE_HEADER(64) + AVX/AVX-512(1536) = 2112 بايت
// محاذاة 64-byte صارمة (متطلب XSAVE/XRSTOR في Intel SDM Vol.1 §13.4)
// FXSAVE لا تحتاج أكثر من 512 بايت — نستخدم نفس البنية كـ fallback.

use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// Req #21: متغيرات XSAVE عالمية — تُهيأ في init_fpu_subsystem()
pub static XSAVE_AREA_SIZE: AtomicUsize = AtomicUsize::new(512); // حجم ديناميكي من CPUID
pub static XCR0_MASK: AtomicU64 = AtomicU64::new(0);           // ميزات XCR0 المُفعَّلة
pub static HAS_XSAVE: AtomicBool = AtomicBool::new(false);     // هل المعالج يدعم XSAVE؟

/// Req #21: منطقة حفظ حالة FPU/SSE/AVX الكاملة
/// حجم أقصى 2112 بايت يتسع لـ AVX-512 + PKRU
#[repr(C, align(64))]
pub struct ExtendedCpuState {
    pub buf: [u8; 2112],
}

impl ExtendedCpuState {
    pub const fn zeroed_with_defaults() -> Self {
        let mut buf = [0u8; 2112];
        // FCW @ bytes 0-1: 0x037F — حجب استثناءات x87
        buf[0] = 0x7F; buf[1] = 0x03;
        // MXCSR @ bytes 24-27: 0x1F80 — حجب استثناءات SSE/SIMD
        buf[24] = 0x80; buf[25] = 0x1F;
        // XSAVE header @ bytes 512-575: XSTATE_BV=0x07 (x87+SSE+AVX valid)
        // bytes 512-519 = XSTATE_BV: بِتات الحالات الصالحة
        buf[512] = 0x07; // XSTATE_BV low byte: X87=1, SSE=1, AVX=1
        Self { buf }
    }
}

/// Req #21: تهيئة نظام FPU — يُستدعى مبكراً في boot
pub unsafe fn init_fpu_subsystem() {
    use core::arch::asm;
    // 1. فحص XSAVE عبر CPUID EAX=1, ECX bit 26
    let ecx1: u32;
    let ebx_xsave: u32;
    // LLVM reserves rbx — use push/pop workaround for CPUID
    core::arch::asm!(
        "push rbx",
        "xor eax, eax",
        "inc eax",           // EAX = 1
        "cpuid",
        "mov r8d, ecx",      // save ECX before pop (r8 is caller-saved)
        "pop rbx",
        inout("eax") 1u32 => _,
        out("ecx") _,
        out("edx") _,
        out("r8d") ecx1,
        options(preserves_flags)
    );
    let has_xsave = ecx1 & (1 << 26) != 0;
    HAS_XSAVE.store(has_xsave, Ordering::Release);
    if !has_xsave {
        // FXSAVE فقط — 512 بايت كافية
        XSAVE_AREA_SIZE.store(512, Ordering::Release);
        XCR0_MASK.store(0, Ordering::Release);
        return;
    }
    // 2. تفعيل OSXSAVE في CR4 (bit 18)
    let mut cr4: u64;
    asm!("mov {}, cr4", out(reg) cr4, options(nostack, preserves_flags));
    cr4 |= (1 << 9) | (1 << 10) | (1 << 18); // OSFXSR | OSXMMEXCPT | OSXSAVE
    asm!("mov cr4, {}", in(reg) cr4, options(nostack, preserves_flags));
    // 3. تفعيل X87+SSE+AVX في XCR0
    let xcr0 = 0x07u64; // bits 0=X87, 1=SSE, 2=AVX
    XCR0_MASK.store(xcr0, Ordering::Release);
    let lo = (xcr0 & 0xFFFF_FFFF) as u32;
    let hi = (xcr0 >> 32) as u32;
    asm!("xsetbv", in("ecx") 0u32, in("eax") lo, in("edx") hi, options(nostack));
    // 4. قراءة الحجم الديناميكي الدقيق عبر CPUID EAX=0Dh, ECX=0 → EBX
    core::arch::asm!(
        "push rbx",
        "mov eax, 0x0d",
        "xor ecx, ecx",
        "cpuid",
        "mov r8d, ebx",      // save EBX before pop
        "pop rbx",
        out("eax") _,
        out("ecx") _,
        out("edx") _,
        out("r8d") ebx_xsave,
        options(preserves_flags)
    );
    // نُقيّد الحجم بحجم البافر الأقصى (2112)
    let area_size = (ebx_xsave as usize).min(2112).max(512);
    XSAVE_AREA_SIZE.store(area_size, Ordering::Release);
    crate::serial_log!("[fpu] XSAVE supported size={} xcr0={:#x}\n", area_size, xcr0);
}

/// حالة المعمارية لكل عملية — x86_64 (Req #21: XSAVE-aware)
#[repr(C)]
pub struct ArchContext {
    pub xstate: ExtendedCpuState,
}

impl ArchContext {
    pub const fn zeroed() -> Self {
        Self { xstate: ExtendedCpuState::zeroed_with_defaults() }
    }

    /// مؤشر للكتابة — XSAVE/FXSAVE يكتب هنا
    pub fn save_ptr(&mut self) -> *mut u8 {
        self.xstate.buf.as_mut_ptr()
    }

    /// مؤشر للقراءة — XRSTOR/FXRSTOR يقرأ من هنا
    pub fn restore_ptr(&self) -> *const u8 {
        self.xstate.buf.as_ptr()
    }
}

extern "C" {
    #[link_name = "context_switch"]
    fn asm_context_switch(
        old_rsp_ptr: *mut u64,
        new_rsp:     u64,
        new_root:    u64,
        new_kstack:  u64,
        old_xstate:  *mut u8,
        new_xstate:  *const u8,
    );
}

#[inline(always)]
pub unsafe fn context_switch(
    old_rsp_ptr: *mut u64,
    new_rsp:     u64,
    new_root:    u64,
    new_kstack:  u64,
    old_xstate:  *mut u8,
    new_xstate:  *const u8,
) {
    asm_context_switch(old_rsp_ptr, new_rsp, new_root, new_kstack, old_xstate, new_xstate);
}

#[inline(always)]
pub fn apply_signal_restore(
    ctx: &mut CpuContext,
    sp: u64,
    pc: u64,
    flags: u64,
    callee_regs: &[u64; 6],
) {
    const RFLAGS_FORBIDDEN_BITS: u64 = (0x3 << 12) | (1 << 14) | (1 << 16) | (1 << 17);
    const RFLAGS_MANDATORY_BITS: u64 = (1 << 1) | (1 << 9);
    ctx.r15    = callee_regs[0];
    ctx.r14    = callee_regs[1];
    ctx.r13    = callee_regs[2];
    ctx.r12    = callee_regs[3];
    ctx.rbx    = callee_regs[4];
    ctx.rbp    = callee_regs[5];
    ctx.rsp    = sp;
    ctx.rip    = pc;
    ctx.rflags = (flags & !RFLAGS_FORBIDDEN_BITS) | RFLAGS_MANDATORY_BITS;
}

static AP_DUMMY_ARCH_CTX: crate::sync::SyncCell<[ArchContext; 8]> =
    crate::sync::SyncCell::new([
        ArchContext::zeroed(), ArchContext::zeroed(), ArchContext::zeroed(), ArchContext::zeroed(),
        ArchContext::zeroed(), ArchContext::zeroed(), ArchContext::zeroed(), ArchContext::zeroed(),
    ]);

#[inline(always)]
pub unsafe fn dummy_arch_ctx_save_ptr(cpu_id: usize) -> *mut u8 {
    (*AP_DUMMY_ARCH_CTX.get())[cpu_id.min(7)].save_ptr()
}
