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
    // نكتب عبر العنوان الفيزيائي (identity mapped في 0-2GB)
    // ترتيب الاستعادة في context_switch: popfq, pop r15, r14, r13, r12, rbp, rbx, ret
    let sp = kstack_top_phys as *mut u64;
    sp.sub(1).write_volatile(super::cpu::user_trampoline as *const () as u64); // ret → user_trampoline
    sp.sub(2).write_volatile(0);              // pop rbx = 0
    sp.sub(3).write_volatile(0);              // pop rbp = 0
    sp.sub(4).write_volatile(entry_point);    // pop r12 = entry_point (trampoline: push r12 = RIP)
    sp.sub(5).write_volatile(user_stack_top); // pop r13 = user_stack_top (trampoline: push r13 = RSP)
    sp.sub(6).write_volatile(0);              // pop r14 = 0
    sp.sub(7).write_volatile(0);              // pop r15 = 0
    sp.sub(8).write_volatile(0x202);          // popfq = RFLAGS (IF=1)

    // CpuContext.rsp يُشير للعنوان الافتراضي (يستخدمه context_switch)
    CpuContext { rsp: kstack_top - 64, ..CpuContext::zero() }
}

/// منطقة FXSAVE/FXRSTOR — 512 بايت، محاذاة 16-byte (شرط المعالج)
/// تحفظ: XMM0-XMM15, MXCSR, x87 FPU state
#[repr(C, align(16))]
struct FxsaveArea([u8; 512]);

/// حالة المعمارية لكل عملية — x86_64
///
/// يُحفظ/يُستعاد عند كل context switch عبر FXSAVE/FXRSTOR.
/// بدونه: XMM registers تتسرب بين العمليات (ثغرة أمنية).
#[repr(C)]
pub struct ArchContext {
    fxsave: FxsaveArea,
}

impl ArchContext {
    /// إنشاء حالة أولية صحيحة لعملية جديدة — قيم x87/SSE القياسية وفق Intel SDM Vol.1 §11.5.1
    ///
    /// P71-fix: بدلاً من تصفير كامل 512 بايت (يُنتج MXCSR=0x0000):
    ///   - FCW  @ offset  0: 0x037F → حجب جميع استثناءات x87 (Precision، Underflow، ...) وضبط extended precision
    ///   - MXCSR @ offset 24: 0x1F80 → حجب جميع استثناءات SSE/SIMD (bits 7-12 = 1)
    ///   - باقي البايتات: 0 (سجلات XMM ومناطق فارغة)
    ///
    /// MXCSR=0x0000 يعني: ALL exceptions unmasked → أي Underflow/Denormal يُطلق #XM فوراً
    /// MXCSR=0x1F80 يعني: ALL exceptions masked → IEEE 754 quiet NaN behavior ← السلوك المطلوب
    pub const fn zeroed() -> Self {
        // نبدأ بمصفوفة صفرية ثم نضبط البايتات الحرجة
        let mut buf = [0u8; 512];

        // FCW (x87 Floating-Point Control Word) @ bytes 0-1
        // 0x037F: Precision=Extended (11), Rounding=Nearest (00), all exceptions masked (1111111)
        buf[0] = 0x7F; // low byte
        buf[1] = 0x03; // high byte → FCW = 0x037F

        // MXCSR (SSE Control/Status Register) @ bytes 24-27
        // 0x1F80: bits 7-12 all set → mask all SIMD exceptions (Invalid, Denormal, DivZero, Overflow, Underflow, Precision)
        buf[24] = 0x80; // low byte
        buf[25] = 0x1F; // → MXCSR = 0x1F80
        buf[26] = 0x00;
        buf[27] = 0x00;

        ArchContext {
            fxsave: FxsaveArea(buf),
        }
    }

    /// مؤشر للكتابة — FXSAVE يكتب هنا
    pub fn save_ptr(&mut self) -> *mut u8 {
        self.fxsave.0.as_mut_ptr()
    }

    /// مؤشر للقراءة — FXRSTOR يقرأ من هنا
    pub fn restore_ptr(&self) -> *const u8 {
        self.fxsave.0.as_ptr()
    }
}
