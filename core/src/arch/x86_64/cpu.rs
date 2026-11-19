// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! واجهة CPU لـ x86_64: إدارة المقاطعات والتوقف
//!
//! هذا الملف هو المكان الوحيد في النواة الذي يحتوي
//! cli/sti/hlt/pushfq. بقية الكود يستدعي الدوال العامة.

// ═══════════════════════════════════════════════════════════════
//  Phase 37-A: MSR helpers (rdmsr / wrmsr)
// ═══════════════════════════════════════════════════════════════

/// قراءة Model Specific Register
#[inline(always)]
pub unsafe fn rdmsr(msr: u32) -> u64 {
    let lo: u32;
    let hi: u32;
    core::arch::asm!(
        "rdmsr",
        in("ecx") msr,
        out("eax") lo,
        out("edx") hi,
        options(nostack, preserves_flags)
    );
    (hi as u64) << 32 | (lo as u64)
}

/// كتابة Model Specific Register
#[inline(always)]
pub unsafe fn wrmsr(msr: u32, val: u64) {
    let lo = val as u32;
    let hi = (val >> 32) as u32;
    core::arch::asm!(
        "wrmsr",
        in("ecx") msr,
        in("eax") lo,
        in("edx") hi,
        options(nostack, preserves_flags)
    );
}

// ═══════════════════════════════════════════════════════════════
//  Phase 37-A: CPUID Pre-flight Check + NX-Bit Enable
// ═══════════════════════════════════════════════════════════════

/// نتيجة فحص المعالج
#[derive(Debug)]
pub struct CpuFeatures {
    pub has_apic:    bool,
    pub has_fxsave:  bool,
    pub has_nx:      bool,
    pub has_x2apic:  bool,
    pub has_smep:    bool, // P24: Supervisor Mode Execution Prevention
    pub has_smap:    bool, // P24: Supervisor Mode Access Prevention
}

/// فحص ميزات المعالج عبر CPUID (يُستدعى مرة واحدة عند الإقلاع)
///
/// يتحقق من: APIC / FXSAVE / NX-bit / Long Mode / SMEP / SMAP
/// ثم يفعّل: EFER.NXE + CR4.SMEP + CR4.SMAP
///
/// P24-fix: أُضيف فحص وتفعيل SMEP (CR4.bit20) و SMAP (CR4.bit21)
/// SMEP: تمنع النواة من تنفيذ كود فضاء المستخدم (Ring 0 لا ينفّذ من صفحات User)
/// SMAP: تمنع النواة من القراءة/الكتابة في صفحات المستخدم بدون stac/clac
///
/// # Safety
/// يتطلب: بيئة 64-bit جاهزة (GDT/IDT مُهيَّأة)
pub unsafe fn cpu_preflight() -> CpuFeatures {
    // CPUID leaf 1: EDX = feature flags
    // ⚠️ rbx محجوز بـ LLVM — نحفظه يدوياً عبر push/pop
    let (edx1, ecx1): (u32, u32);
    core::arch::asm!(
        "push rbx",
        "mov eax, 1",
        "cpuid",
        "pop rbx",
        out("ecx") ecx1,
        out("edx") edx1,
        lateout("eax") _,
        options(nostack, preserves_flags)
    );

    let has_apic   = edx1 & (1 << 9)  != 0;
    let has_fxsave = edx1 & (1 << 24) != 0;
    let has_x2apic = ecx1 & (1 << 21) != 0;

    // CPUID leaf 0x8000_0001: NX bit (EDX bit 20)
    let edx_ext: u32;
    core::arch::asm!(
        "push rbx",
        "mov eax, 0x80000001",
        "cpuid",
        "pop rbx",
        out("edx") edx_ext,
        lateout("eax") _,
        lateout("ecx") _,
        options(nostack, preserves_flags)
    );    let has_nx = edx_ext & (1 << 20) != 0; // NX bit (Execute Disable)

    // إذا كان المعالج يدعم NX → فعّل EFER.NXE (bit 11)
    if has_nx {
        const MSR_EFER: u32 = 0xC000_0080;
        let efer = rdmsr(MSR_EFER);
        wrmsr(MSR_EFER, efer | (1 << 11)); // NXE = bit 11
    }

    // P24-fix: CPUID leaf 7 (sub-leaf 0): EBX = structured extended feature flags
    // SMEP = EBX bit 7, SMAP = EBX bit 20
    let ebx7: u32;
    core::arch::asm!(
        "push rbx",
        "mov eax, 7",
        "xor ecx, ecx",   // sub-leaf 0
        "cpuid",
        "mov eax, ebx",   // نقل EBX → EAX (لأن rbx محجوز بـ LLVM)
        "pop rbx",
        out("eax") ebx7,
        lateout("ecx") _,
        lateout("edx") _,
        options(nostack, preserves_flags)
    );
    let has_smep = ebx7 & (1 << 7)  != 0;
    let has_smap = ebx7 & (1 << 20) != 0;

    // P24-fix: تفعيل SMEP + SMAP في CR4 إن كانا مدعومَين
    // CR4.bit20 = SMEP: النواة لا تُنفّذ كود من صفحات User (Ring 0 → PF إذا حاول)
    // CR4.bit21 = SMAP: النواة لا تقرأ/تكتب صفحات User إلا بـ stac/clac صريح
    //
    // P70-fix: SMAP مُعطَّل مؤقتاً لحين بناء طبقة copy_from_user / copy_to_user
    // السبب: نداءات النظام الحالية تصل لذاكرة المستخدم مباشرة بدون stac/clac
    // على معالجات Haswell+ و Zen+، تفعيل SMAP بدون stac يسبب #PF فوري عند أول syscall
    // SMEP آمن: النواة لا تحتاج تعليمات خاصة لمنع تنفيذ كود المستخدم
    if has_smep || has_smap {
        let cr4: u64;
        core::arch::asm!("mov {}, cr4", out(reg) cr4, options(nostack, preserves_flags));
        let mut new_cr4 = cr4;
        if has_smep { new_cr4 |= 1u64 << 20; } // SMEP — آمن للتفعيل
        // SMAP (bit21): لا يُفعَّل — بانتظار طبقة copy_from_user/copy_to_user
        // if has_smap { new_cr4 |= 1u64 << 21; } // SMAP — P70-fix: مُعطَّل
        if new_cr4 != cr4 {
            core::arch::asm!("mov cr4, {}", in(reg) new_cr4, options(nostack, preserves_flags));
        }
    }

    CpuFeatures { has_apic, has_fxsave, has_nx, has_x2apic, has_smep, has_smap }
}

// ═══════════════════════════════════════════════════════════════
//  Phase 37-A: PAT MSR — Write-Combining للـ Framebuffer
// ═══════════════════════════════════════════════════════════════

/// رقم IA32_PAT MSR
const MSR_IA32_PAT: u32 = 0x0277;

/// أنواع ذاكرة PAT
const PAT_WB:  u8 = 0x06; // Write-Back (الافتراضي)
const PAT_WC:  u8 = 0x01; // Write-Combining
const PAT_UC:  u8 = 0x00; // Uncacheable
const PAT_WP:  u8 = 0x05; // Write-Protect

/// تفعيل Write-Combining في PAT index 2
///
/// PAT register layout (8 entries × 8 bits):
/// [7][6][5][4]  [3][2][1][0]
/// bits[n*8+2:n*8] = memory type for index n
///
/// Intel default:
///   PA0=WB, PA1=WT, PA2=UC-, PA3=UC,
///   PA4=WB, PA5=WT, PA6=UC-, PA7=UC
///
/// نضبط PA2=WC بدلاً من UC-
/// PTE flags لـ PA2: PWT=1, PCD=0, PAT(bit7 for 4KB)=0 → index = 0*4+1*2+0 = 2
///
/// # Safety  
/// يتطلب: CPUID تأكّد وجود PAT (عبر CPUID.01H:EDX[16]=1)
pub unsafe fn pat_enable_write_combining() {
    let old = rdmsr(MSR_IA32_PAT);

    // احتفظ بـ PA0,PA1,PA3..PA7، غيّر PA2 فقط
    let pa0 = (old >>  0) & 0xFF; // WB
    let pa1 = (old >>  8) & 0xFF; // WT
    // PA2 → WC (0x01) بدلاً من UC- (0x07)
    let pa3 = (old >> 24) & 0xFF; // UC
    let pa4 = (old >> 32) & 0xFF; // WB
    let pa5 = (old >> 40) & 0xFF; // WT
    let pa6 = (old >> 48) & 0xFF; // UC-
    let pa7 = (old >> 56) & 0xFF; // UC

    let new_pat = pa0
        | (pa1          <<  8)
        | ((PAT_WC as u64) << 16)   // PA2 = WC ← التغيير الأساسي
        | (pa3          << 24)
        | (pa4          << 32)
        | (pa5          << 40)
        | (pa6          << 48)
        | (pa7          << 56);

    wrmsr(MSR_IA32_PAT, new_pat);
}

/// تعطيل المقاطعات وإرجاع الحالة السابقة (RFLAGS.IF)
///
/// يُستخدم مع `irq_restore` لحماية أقسام حرجة
/// بدون فقدان حالة المقاطعات الأصلية.
#[inline(always)]
pub unsafe fn irq_save() -> usize {
    let flags: u64;
    core::arch::asm!("pushfq; pop {}", out(reg) flags);
    let was_enabled = (flags >> 9) & 1; // bit 9 = IF
    core::arch::asm!("cli", options(nostack, preserves_flags));
    was_enabled as usize
}

/// استعادة حالة المقاطعات المحفوظة بـ `irq_save`
#[inline(always)]
pub unsafe fn irq_restore(state: usize) {
    if state != 0 {
        core::arch::asm!("sti", options(nostack, preserves_flags));
    }
}

/// تفعيل المقاطعات — صريحة (ليس save/restore)
#[inline(always)]
pub unsafe fn irq_enable() {
    core::arch::asm!("sti", options(nostack, preserves_flags));
}

/// تعطيل المقاطعات — صريحة (ليس save/restore)
#[inline(always)]
pub unsafe fn irq_disable() {
    core::arch::asm!("cli", options(nostack, preserves_flags));
}

/// إيقاف المعالج حتى المقاطعة التالية
#[inline(always)]
pub unsafe fn halt() {
    core::arch::asm!("hlt");
}

/// تفعيل المقاطعات + إيقاف (atomic: لا نافذة بين sti و hlt)
#[inline(always)]
pub unsafe fn idle() {
    core::arch::asm!("sti", "hlt");
}

/// تحديث مكدس النواة في TSS + Per-CPU
///
/// P40-fix: يقرأ cpu_id من GS:[24] (PerCpu.cpu_id) ثم يكتب في TSS الصحيح:
///   • BSP (cpu_id == 0): set_tss_rsp0 → TSS العالمي
///   • AP  (cpu_id  > 0): set_ap_tss_rsp0 → TSS_PER_CPU[cpu_id]
///
/// قبل الإصلاح: كانت تكتب جميع الأنوية في TSS الخاص بـ BSP فقط،
/// مما يتسبب في تشارك مكدسات النواة وانهيار النظام عند وجود مقاطعات متزامنة.
///
/// ⚠️ يتخطى لو top==0 (idle task بدون مكدس مخصص)
pub unsafe fn set_kernel_stack(top: u64) {
    if top == 0 { return; }

    // قراءة cpu_id من PerCpu الخاص بهذه النواة (offset 24 = gs:[24])
    // PerCpu layout: kernel_rsp(8) + user_rsp(8) + current_task_ptr(8) + cpu_id(8) + ...
    let cpu_id: u64;
    core::arch::asm!(
        "mov {id}, gs:[24]",
        id = out(reg) cpu_id,
        options(nostack, preserves_flags)
    );

    // كتابة في TSS الصحيح بناءً على النواة الحالية
    if cpu_id == 0 {
        // BSP — يستخدم TSS العالمي
        super::gdt::set_tss_rsp0(top);
    } else {
        // AP — يستخدم TSS_PER_CPU[cpu_id] المستقل
        super::gdt::set_ap_tss_rsp0(cpu_id as usize, top);
    }

    // تحديث percpu.kernel_rsp (offset 0) لاستخدامه عند syscall التالي
    core::arch::asm!(
        "mov gs:[0], {val}",
        val = in(reg) top,
        options(nostack, preserves_flags)
    );
}

/// Trampoline: انتقال من kernel mode إلى user mode
///
/// يُستدعى من context_switch عند أول تشغيل لعملية جديدة.
/// المسجلات المتوقعة (callee-saved من spawn):
///   r12 = user RIP (entry point)
///   r13 = user RSP (user stack top)
///
/// P42-fix: تصفير جميع سجلات الأغراض العامة قبل iretq
/// بدون التصفير كانت السجلات تحمل مؤشرات حساسة للنواة:
///   rdi = old_rsp_ptr (عنوان مكدس نواة سابق)
///   rsi = new_rsp
///   rdx = new_cr3 (عنوان فيزيائي لجدول صفحات النواة)
///   rcx = new_kstack
///   r8  = old_fxsave (عنوان في heap النواة)
///   r9  = new_fxsave
///   r14/r15 = قيم متبقية من context_switch
/// هذه القيم تكشف KASLR وبنية ذاكرة النواة لأي كود مستخدم يقرأ سجلاته عند _start.
///
/// r12/r13 يُستخدمان لبناء إطار iretq — يُصفَّران بعد push مباشرة.
/// x86_64-specific: swapgs + iretq + GDT selectors (0x1B=USER_DS, 0x23=USER_CS)
#[unsafe(naked)]
pub unsafe extern "C" fn user_trampoline() -> ! {
    core::arch::naked_asm!(
        // ── إعادة ضبط GS invariant ──
        // الثابت بعد إصلاح P8:
        //   وضع النواة: GS_BASE = percpu_addr
        //   وضع المستخدم: GS_BASE = 0, KERNEL_GS_BASE = percpu_addr
        "swapgs",
        // بناء إطار iretq (5 عناصر، كل عنصر 8 بايت)
        "push 0x1B",         // SS = USER_DS (0x18 | 3)
        "push r13",          // RSP (user stack top)
        "push 0x202",        // RFLAGS (IF=1, reserved bit 1)
        "push 0x23",         // CS = USER_CS (0x20 | 3)
        "push r12",          // RIP (user entry point)
        // P42-fix: تصفير جميع السجلات الحساسة قبل iretq
        // r12/r13 نُصفّرهما بعد push — قيمهما محفوظة في الإطار
        "xor eax, eax",
        "xor ebx, ebx",
        "xor ecx, ecx",
        "xor edx, edx",
        "xor esi, esi",
        "xor edi, edi",
        "xor r8d,  r8d",
        "xor r9d,  r9d",
        "xor r10d, r10d",
        "xor r11d, r11d",
        "xor r12d, r12d",   // ← لم يعد مطلوباً بعد push
        "xor r13d, r13d",   // ← لم يعد مطلوباً بعد push
        "xor r14d, r14d",
        "xor r15d, r15d",
        "iretq",
    );
}
