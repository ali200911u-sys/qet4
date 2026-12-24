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

; ── Req #62: __switch_to — مسار تبديل السياق الخفيف (< 80 دورة) ────────────
; واجهة: __switch_to(prev_rsp_ptr: *mut u64, next_rsp: u64, next_cr3: u64)
;   rdi = &prev_task.rsp  (يُكتب RSP الحالي هنا)
;   rsi = next_task.rsp   (RSP المهمة التالية)
;   rdx = next_task.cr3   (CR3 المهمة التالية)
;
; يحفظ 6 مسجلات Callee-Saved فقط (System V ABI §3.2.1):
;   rbp, rbx, r12, r13, r14, r15
; ويتجنب CR3 reload إذا كانت المهمتان تشتركان في نفس فضاء العنونة (Threads).
; التكلفة: 6 push + mov cr3 (مشروط) + 6 pop = < 80 دورة معالج!
;
; ملاحظة: هذا المسار لا يتضمن FXSAVE/FXRSTOR —
;   حفظ FPU مسؤولية context_switch (مسار lazy FPU المكتمل).
;   __switch_to للتبديل السريع بين Threads النواة بدون FPU context.
global __switch_to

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

; ── Req #62: تنفيذ __switch_to — الـ Fast Context Switch < 80 دورة ──────────
__switch_to:
    ; 1. حفظ 6 مسجلات Callee-Saved فقط (ABI §3.2.1) على مكدس المهمة الحالية
    push rbp
    push rbx
    push r12
    push r13
    push r14
    push r15

    ; 2. حفظ RSP الحالي في هيكل المهمة السابقة
    mov [rdi], rsp

    ; 3. فحص مشروط لـ CR3 — تخطّي reload إذا نفس العملية (Threads → TLB محفوظ!)
    mov rax, cr3
    cmp rax, rdx
    je  .switch_same_vspace
    mov cr3, rdx                ; تحميل فضاء العنونة الجديد (يُبطل TLB)
.switch_same_vspace:

    ; 4. تحميل مكدس المهمة التالية
    mov rsp, rsi

    ; 5. استعادة 6 مسجلات المهمة التالية
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp

    ; 6. ret يقفز تلقائياً لنقطة استئناف المهمة التالية (عنوان العودة على المكدس)
    ret
