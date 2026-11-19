; SPDX-License-Identifier: LicenseRef-Custom
; Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
; Qet4 Microkernel — View-Only Transparency License.

; ══════════════════════════════════════════════════════════════════
; QOS — تبديل السياق (Context Switch)
;
; context_switch(old_rsp_ptr, new_rsp, new_cr3, new_kstack,
;                old_fxsave, new_fxsave)
;
; rdi = old_rsp_ptr  — مكان حفظ RSP القديم
; rsi = new_rsp      — RSP العملية الجديدة
; rdx = new_cr3      — CR3 العملية الجديدة
; rcx = new_kstack   — أعلى مكدس نواة العملية الجديدة
; ⚠️  P26-note: rcx لا يُستخدم هنا — set_kernel_stack() استدعاها Rust قبل القفز لهذا الكود.
;    هذا صحيح: IF=0 مضمون في كلا المسارين (Timer-IRQ و Syscall-SFMASK).
;    NMI تستخدم IST2 (مكدس مستقل — P17-fix) → لا تعتمد على TSS.rsp0 → النافذة آمنة.
; r8  = old_fxsave   — منطقة FXSAVE للعملية القديمة (512B, 16-aligned)
; r9  = new_fxsave   — منطقة FXRSTOR للعملية الجديدة (512B, 16-aligned)
;
; الضمانات:
;   - r8/r9 محاذيان على 16 بايت (مضمون من layout هيكل Task)
;   - fxsave_area لكل idle task تُهيَّأ بـ 0x00 (FXRSTOR يقبله)
; ══════════════════════════════════════════════════════════════════

global context_switch

section .text
bits 64

context_switch:
    ; ── حفظ FPU/SSE state للعملية القديمة ──────────────────────
    ; r8 = old_fxsave (محاذاة 16 بايت مضمونة من Rust layout)
    ; FXSAVE يحفظ: XMM0-XMM15, MXCSR, x87 FPU, opcodes
    fxsave  [r8]

    ; ── حفظ سياق العملية القديمة ────────────────────────────────
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    pushfq                      ; حفظ RFLAGS

    ; حفظ RSP الحالي
    mov [rdi], rsp

    ; ── استعادة RSP أولاً (قبل CR3!) ───────────────────────────
    ; 🔴 حرج: لو بدّلنا CR3 قبل RSP، المكدس القديم لن يكون مربوطاً
    ;    في جدول صفحات العملية الجديدة → Page Fault فوري!
    mov rsp, rsi                ; RSP = new_rsp (مربوط في كلا الجدولين)

    ; ── تبديل CR3 (لو مختلف — تجنب TLB flush) ──────────────────
    mov rax, cr3
    cmp rax, rdx
    je .same_cr3
    mov cr3, rdx
.same_cr3:

    ; ── استعادة سياق العملية الجديدة ───────────────────────────
    popfq                       ; استعادة RFLAGS
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx

    ; ── استعادة FPU/SSE state للعملية الجديدة ──────────────────
    ; r9 = new_fxsave (محاذاة 16 بايت مضمونة من layout هيكل Task)
    ; ⚠️ r9 لم يُحفظ على المكدس (caller-saved) → لا يتغير بعد context_switch
    fxrstor [r9]

    ret                         ; القفز لعنوان العودة (user_trampoline لأول مرة)
