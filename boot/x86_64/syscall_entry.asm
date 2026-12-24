; SPDX-License-Identifier: LicenseRef-Custom
; Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
; Qet4 Microkernel — View-Only Transparency License.

; ══════════════════════════════════════════════════════════════════
; Qet4 OS — نقطة دخول Syscall (v15)
;
; اتفاقية تسجيلات المعالج القياسية لمعمارية x86_64 (Standard System V ABI):
;   rax = رقم الـ syscall
;   rdi = arg1, rsi = arg2, rdx = arg3, r10 = arg4, r8 = arg5, r9 = arg6
;   (r10 بدل rcx لأن syscall يحفظ RIP في rcx تلقائياً)
;
; اتفاقية SysV للاستدعاء الداخلي:
;   rdi=num, rsi=arg1, rdx=arg2, rcx=arg3, r8=arg4, r9=arg5, [rsp+8]=arg6
;
; تخطيط الـ frame (15 pushes + 1 arg6 push = 128 بايت):
;   [rsp+00] = pushed arg6 (user r9)        ← محاذاة 16 بايت قبل call
;   [rsp+08] = r10 (arg4 أصل)
;   [rsp+16] = r9  (arg6 أصل)
;   [rsp+24] = r8  (arg5 أصل)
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
;   [rsp+120] = user RSP                    ← deepest
; ══════════════════════════════════════════════════════════════════

global syscall_entry
extern syscall_dispatch
extern fastpath_ipc_call    ; Req #61: Rust fastpath dispatcher (fastpath.rs)

section .text
bits 64

; ══════════════════════════════════════════════════════════════════
; Req #61: Assembly Syscall Fastpath < 150 Cycles
;
; المسار السريع يُفحص أولاً:
;   SYS_FASTPATH_CALL  (rax=36) → fastpath_ipc_call → sysretq مباشر إن نجح
;   SYS_FASTPATH_REPLY_RECV (rax=37) → fastpath_ipc_call → sysretq مباشر
;
; إذا فشل الـ Fastpath (مستقبل غير جاهز، رسالة كبيرة، SMP) → السقوط للـ Slowpath
; الـ Slowpath يحفظ كافة السجلات الـ 15 ويدخل syscall_dispatch العام
; ══════════════════════════════════════════════════════════════════

syscall_entry:
    ; P201-fix: نافذة CVE-2015-3290 — بين syscall و swapgs:
    ; تعليمات syscall تضبط CS.RPL=0 لكن لا تُغيّر GS → GS لا يزال User GS.
    ; أي NMI تقع هنا: nmi_handler يرى CS.RPL=0 ويظن GS=Kernel → لا يُنفّذ swapgs → Confused Deputy.
    ; الإصلاح: تصدير syscall_swapgs_window_begin/end ليفحصها nmi_handler.
    global syscall_swapgs_window_begin
    global syscall_swapgs_window_end
syscall_swapgs_window_begin:
    ; 1. بدّل GS لـ per-CPU kernel struct
    swapgs
syscall_swapgs_window_end:

    ; 2. احفظ user RSP في per-CPU مؤقتاً
    mov [gs:8], rsp

    ; 3. حمّل مكدس النواة الآمن
    mov rsp, [gs:0]

    ; ── Req #61: فحص الـ Fastpath قبل أي push ──────────────────────────────
    ; SYS_FASTPATH_CALL=36  → rax=36
    ; SYS_FASTPATH_REPLY_RECV=37 → rax=37
    ; الفحص في 3 تعليمات: sub + cmp + jbe بدون أي push على المكدس بعد!
    ; إذا نجح: sysretq مع < 150 دورة معالج
    ; إذا فشل: سقوط مباشر للـ slowpath_entry أدناه
    ; [1] حفظ user RIP (rcx) و user RFLAGS (r11) قبل أي تعديل
    ;     syscall تضع user RIP في rcx و user RFLAGS في r11 — يجب الحفاظ عليهما
    mov [gs:40], rcx           ; [1] حفظ user RIP  في PerCpu.saved_user_rip  [gs:40]
    mov [gs:48], r11           ; [1] حفظ user RFLAGS في PerCpu.saved_user_rflags [gs:48]

    cmp rax, 36
    je  .fastpath_entry
    cmp rax, 37
    jne .slowpath_entry        ; لا → Slowpath مباشرة (يحفظ r11 الأصلي وجميع المعاملات)

.fastpath_entry:
    ; حفظ المعاملات الأصلية للمسار البطيء الاحتياطي + سياق العودة على مكدس المهمة الخاص (10 pushes = 80 bytes)
    push rax
    push rdi
    push rsi
    push rdx
    push r10
    push r8
    push r9
    push qword [gs:8]          ; user RSP محمي على مكدس النواة الخاص بهذه المهمة
    push rcx                   ; user RIP
    push r11                   ; user RFLAGS

    ; ── Fastpath IPC: تمرير المعاملات وإجراء الانتقال السريع ──────────────
    ; User Linux ABI: rax=num, rdi=a1, rsi=a2, rdx=a3, r10=a4
    ; SysV ABI: fastpath_ipc_call(rdi=num, rsi=a1, rdx=a2, rcx=a3, r8=a4)
    mov r8,  r10               ; a4 (w2) -> SysV r8
    mov rcx, rdx               ; a3 (w1) -> SysV rcx
    mov rdx, rsi               ; a2 (w0 / reply_target) -> SysV rdx
    mov rsi, rdi               ; a1 (port / reply_w0) -> SysV rsi
    mov rdi, rax               ; num (36 or 37) -> SysV rdi

    call fastpath_ipc_call     ; Rust: returns IPC result or u64::MAX on fallback

    pop r11                    ; استعادة user RFLAGS الخاص بهذه المهمة
    pop rcx                    ; استعادة user RIP  الخاص بهذه المهمة
    cmp rax, -1                ; u64::MAX = fallback مطلوب؟
    je  .slowpath_restart      ; نعم → Slowpath

    pop qword [gs:8]           ; استعادة user RSP مؤقتاً في PerCpu (IF=0 هنا!)
    add rsp, 56                ; التخلص من معاملات الـ fallback الـ 7 المحفوظة
    ; ── عودة سريعة لـ Ring 3 ─────────────────────────────────────────────
    mov rsp, [gs:8]            ; استعادة مكدس المستخدم
    swapgs
    o64 sysret                 ; < 150 دورة معالج من syscall حتى هنا!

.slowpath_restart:
    pop qword [gs:8]
    pop r9
    pop r8
    pop r10
    pop rdx
    pop rsi
    pop rdi
    pop rax

.slowpath_entry:

    ; ─── حفظ context (15 pushes → rsp%16 = 8) ─────────────────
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

    ; ─── arg translation → SysV (num, a1..a6) ─────────────────
    ; Linux: rax=num, rdi=a1, rsi=a2, rdx=a3, r10=a4, r8=a5, r9=a6
    ; SysV dispatch(num,a1,a2,a3,a4,a5,a6): rdi, rsi, rdx, rcx, r8, r9, [rsp+8]
    ; 15×8 + push r9 = 128 بايت → rsp%16 = 0 ✅ قبل call
    push r9             ; arg6 على المكدس ليكون 7th arg لـ syscall_dispatch
    mov r9,  r8         ; a5 (user r8) → SysV r9
    mov r8,  r10        ; a4 (user r10) → SysV r8
    mov rcx, rdx        ; a3 → SysV rcx
    mov rdx, rsi        ; a2 → SysV rdx
    mov rsi, rdi        ; a1 → SysV rsi
    mov rdi, rax        ; num → SysV rdi

%ifdef DEBUG_ABI
    test rsp, 0xF
    jz .aligned_ok
    ud2                 ; خطأ محاذاة: يجب ألا يصل هنا أبداً
.aligned_ok:
%endif

    call syscall_dispatch    ; → u64 في rax فقط

    add rsp, 8               ; تنظيف arg6 واستعادة محاذاة الـ 15 pushes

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

    ; ─── عودة لـ Ring 3 ───────────────────────────────────────
    ; P170-fix: CVE-2012-0217 — فحص Canonical Address قبل sysret.
    ; نستخدم r11 كمسجل مؤقت قبل pop r11 للحفاظ على قيمة الإرجاع في rax سليمة 100%!
    ; الترتيب في المكدس الآن: [rsp+0]=r11(RFLAGS), [rsp+8]=rcx(RIP), [rsp+16]=user_rsp
    mov r11, 0x0000002000000000     ; USER_SPACE_END (128GB, لا نلمس rax!)
    cmp qword [rsp + 8], r11        ; فحص [rsp+8] = RIP المستخدم مقابل USER_SPACE_END
    jb .rcx_canonical               ; RIP < USER_SPACE_END → قانوني
    mov qword [rsp + 8], 0          ; RIP غير قانوني → صفّر في المكدس (سيُسبب #PF في Ring 3 بأمان)
.rcx_canonical:
    pop r11             ; user RFLAGS — سليمة بلا أي تعديل بعد هذه النقطة
    pop rcx             ; user RIP — تم فحصه وتصحيحه أعلاه
    pop rsp             ; user RSP ← يبدّل المكدس مباشرة

    ; P174-fix: نُصدّر رمزَي بداية ونهاية نافذة swapgs..sysret
    ; حتى يتمكن nmi_handler من الكشف عن NMI في هذه النافذة الحرجة
    global sysret_window_begin
    global sysret_window_end
sysret_window_begin:
    swapgs
sysret_window_end:
    o64 sysret
