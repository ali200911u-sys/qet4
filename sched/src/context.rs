// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// sched/src/context.rs
//
// CpuContext + FxsaveArea — حفظ سياق المعالج
// ============================================
// System V AMD64 ABI: callee-saved = rbx, rbp, r12-r15
// FXSAVE: 512 بايت، محاذاة 16 بايت إلزامية

/// سياق سجلات المعالج — callee-saved registers فقط
///
/// ⚠️ ترتيب الحقول حرج: context_switch.asm يعتمده بالضبط.
/// أي تعديل في الترتيب يكسر الـ assembly بصمت.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CpuContext {
    pub r15:    u64,
    pub r14:    u64,
    pub r13:    u64,
    pub r12:    u64,
    pub rbx:    u64,
    pub rbp:    u64,
    pub rsp:    u64,  // ← مؤشر المكدس
    pub rflags: u64,  // ← RFLAGS (IF=1 للعمليات العادية)
    pub rip:    u64,  // ← عنوان العودة / التنفيذ
}

impl CpuContext {
    /// سياق فارغ — الافتراضي لعملية جديدة قبل بناء الـ frame
    pub const fn zero() -> Self {
        CpuContext {
            r15: 0, r14: 0, r13: 0, r12: 0,
            rbx: 0, rbp: 0, rsp: 0, rflags: 0x02, rip: 0,
        }
    }

    /// بناء سياق جديد بعنوان مكدس وعنوان تنفيذ
    pub const fn with_stack_and_entry(rsp: u64, rip: u64) -> Self {
        CpuContext {
            r15: 0, r14: 0, r13: 0, r12: 0,
            rbx: 0, rbp: 0,
            rsp,
            rflags: 0x202, // IF=1 (Interrupt Flag)
            rip,
        }
    }
}

/// منطقة FXSAVE/FXRSTOR — حفظ حالة FPU/MMX/SSE
///
/// ⚠️ **شرط الأمان الصارم**: يجب أن يكون عنوان هذه البنية
/// **محاذياً لـ 16 بايت** في الذاكرة.
/// `fxsave` على عنوان غير محاذٍ → #GP (General Protection Fault).
///
/// `repr(C, align(16))` يضمن المحاذاة عند التضمين في Task.
#[repr(C, align(16))]
#[derive(Clone, Copy)]
pub struct FxsaveArea {
    pub data: [u8; 512],
}

impl FxsaveArea {
    /// منطقة مهيأة بالأصفار (FPU initial state)
    pub const fn zeroed() -> Self {
        FxsaveArea { data: [0u8; 512] }
    }

    /// التحقق من المحاذاة — يُستخدم في الاختبارات والإثباتات
    pub fn is_aligned(&self) -> bool {
        (self as *const Self as usize) % 16 == 0
    }
}
