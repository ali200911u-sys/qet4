; SPDX-License-Identifier: LicenseRef-Custom
; Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
; Qet4 Microkernel — View-Only Transparency License.

; ══════════════════════════════════════════════════════════════════
; Qet4 OS — نقطة دخول Syscall (v15)
;
; اتفاقية تسجيلات المعالج القياسية لمعمارية x86_64 (Standard System V ABI):
;   rax = رقم الـ syscall
;   rdi = arg1, rsi = arg2, rdx = arg3, r10 = arg4
;   (r10 بدل rcx لأن syscall يحفظ RIP في rcx تلقائياً)
;
; اتفاقية SysV للاستدعاء الداخلي:
;   rdi=num, rsi=arg1, rdx=arg2, rcx=arg3, r8=arg4
;
; تخطيط الـ frame (15 pushes + sub 8 = 128 بايت):
;   [rsp+00] = sub 8 (فراغ محاذاة)          ← shallowest
;   [rsp+08] = r10 (arg4 أصل)
;   [rsp+16] = r9
;   [rsp+24] = r8
;   [rsp+32] = rdx (arg3 أصل)
;   [rsp+40] = rsi (arg2 أصل)
;   [rsp+48] = rdi (arg1 أصل)
;   [rsp+56] = r15
;   [rsp+64] = r14
;   [rsp+72] = r13
;   [rsp+80] = r12
;   [rsp+88] = rbx
;   [rsp+96] = rbp
;   [rsp+104] = r11 = user RFLAGS
;   [rsp+112] = rcx = user RIP
;   [rsp+120] = user RSP              ← deepest
; ══════════════════════════════════════════════════════════════════

global syscall_entry
extern syscall_dispatch

section .text
bits 64

syscall_entry:
    ; 1. بدّل GS لـ per-CPU kernel struct
    swapgs

    ; 2. احفظ user RSP في per-CPU مؤقتاً
    mov [gs:8], rsp

    ; 3. حمّل مكدس النواة الآمن
    mov rsp, [gs:0]

    ; ─── حفظ context (15 pushes) ──────────────────────────────
    push qword [gs:8]   ; ❶ user RSP  ← deepest في الـ frame
    push rcx            ; ❷ user RIP  (syscall حفظها هنا)
    push r11            ; ❸ user RFLAGS
    push rbp            ; callee-saved
    push rbx
    push r12
    push r13
    push r14
    push r15            ; ← 9 pushes حتى الآن
    push rdi            ; caller-saved / args أصلية
    push rsi
    push rdx
    push r8
    push r9
    push r10            ; ← 15 pushes المجموع

    ; ─── arg translation → SysV ──────────────────────────────
    ; Linux: rax=num, rdi=a1, rsi=a2, rdx=a3, r10=a4
    ; SysV dispatch(num,a1,a2,a3,a4): rdi, rsi, rdx, rcx, r8
    mov r8,  r10        ; a4 (r10) → SysV r8
    mov rcx, rdx        ; a3 → SysV rcx
    mov rdx, rsi        ; a2 → SysV rdx
    mov rsi, rdi        ; a1 → SysV rsi
    mov rdi, rax        ; num → SysV rdi

    ; ─── محاذاة ───────────────────────────────────────────────
    ; 15×8 = 120 بايت ← rsp%16 = 8 (غير محاذٍ)
    ; sub rsp, 8 → 128 بايت ← rsp%16 = 0 ✅ قبل call
    sub rsp, 8

%ifdef DEBUG_ABI
    test rsp, 0xF
    jz .aligned_ok
    ud2                 ; خطأ محاذاة: يجب ألا يصل هنا أبداً
.aligned_ok:
%endif

    call syscall_dispatch    ; → u64 في rax فقط

    add rsp, 8               ; استعادة المحاذاة

    ; ─── استعادة (عكس الـ push بالضبط) ───────────────────────
    pop r10
    pop r9
    pop r8
    pop rdx
    pop rsi
    pop rdi
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp
    pop r11             ; user RFLAGS
    pop rcx             ; user RIP
    pop rsp             ; user RSP ← يبدّل المكدس مباشرة

    ; ─── عودة لـ Ring 3 ───────────────────────────────────────
    ; P170-fix: CVE-2012-0217 — فحص Canonical Address قبل sysret.
    ; إذا كان rcx (user RIP) عنواناً غير قانوني (Bit 47 ممتد إلى Bits 48-63 بالكامل)،
    ; فإن Intel تطلق #GP(0) في Ring 0 بعد swapgs وbعد تبديل RSP!
    ; الحل: نتحقق أن rcx < USER_SPACE_END = 0xA000_0000.
    ; أي عنوان مستخدم قانوني يقع دائماً في [0, 0xA000_0000).
    ; إذا كان غير قانوني، نضع null في rcx ونكمل بأمان.
    mov rax, 0xA000_0000        ; USER_SPACE_END
    cmp rcx, rax
    jb .sysret_safe             ; rcx < USER_SPACE_END → قانوني → متابعة
    ; عنوان غير قانوني — أعد RIP للمستخدم إلى 0 (ستنهار العملية بـ #PF في Ring 3 بأمان)
    xor rcx, rcx
.sysret_safe:
    ; P174-fix: نُصدّر رمزَي بداية ونهاية نافذة swapgs..sysret
    ; حتى يتمكن nmi_handler من الكشف عن NMI في هذه النافذة الحرجة
    global sysret_window_begin
    global sysret_window_end
sysret_window_begin:
    swapgs
sysret_window_end:
    o64 sysret
