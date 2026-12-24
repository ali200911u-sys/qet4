// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! SMP — تشغيل Application Processors (⑯)
//!
//! ## تسلسل الإقلاع لكل AP:
//!   BSP: parse_madt → AP_COUNT ← عدد الأنوية
//!   BSP: نسخ trampoline_bytes لـ 0x8000 (تحت 1MB)
//!   BSP: إرسال INIT + SIPI × 2 لكل AP
//!   AP: ينبثق في 16-bit real mode على 0x8000
//!   AP: ينتقل لـ 64-bit → يستدعي ap_rust_entry
//!   AP: يُهيئ GDT/IDT/LAPIC/APIC Timer → يدخل scheduler loop
//!
//! ## تصميم الذاكرة (identity map مطلوبة لـ 0x8000):
//!   0x8000..0x9000 → trampoline 16-bit code (مؤقت)
//!   0x9000        → AP_CR3 (CR3 للـ BSP — مُشترك مع APs)
//!   0x9008        → AP_STACK_TOP (مؤشر المكدس للـ AP الأول)
//!   0x9010        → AP_READY_FLAG (flag يضعه AP بعد انتهاء التهيئة)

use core::sync::atomic::{AtomicUsize, Ordering};
use crate::platform::pc::acpi::{parse_madt, MAX_CPUS};
use crate::platform::pc::{apic, time};

// ── ثوابت عناوين Trampoline ────────────────────────────────────────────

pub const TRAMPOLINE_PHYS:    u64 = 0x8000;
const AP_CR3_ADDR:     u64 = 0x9000; // BSP يكتب CR3 هنا
const AP_STACK_PTR:    u64 = 0x9008; // BSP يكتب RSP هنا (legacy — يُستخدم فقط كـ fallback)
const AP_READY_FLAG:   u64 = 0x9010; // AP يكتب 1 هنا بعد الجهوز
const AP_ENTRY_PTR:    u64 = 0x9018; // عنوان ap_rust_entry (64-bit PIC-safe للـ Virtual KASLR)
const AP_GDTR_PTR:     u64 = 0x9020; // GDTR pointer (6 bytes)
const AP_GDT_BASE:     u64 = 0x9028; // GDT descriptors (32 bytes)
/// P138-fix: جدول مكدسات مفهرس بـ APIC ID — يمنع تضارب المكدسات عند Timeout
/// كل AP يقرأ مكدسه من 0x9050 + (apic_id * 8) بدلاً من 0x9008 المشترك
/// يمنع AP المتأخر من قراءة مكدس AP آخر لو تأخر واستيقظ بعد تحديث 0x9008
const AP_STACK_TABLE:  u64 = 0x9050; // 256 × 8 bytes = 2048 bytes (0x9050..0x9850)

// ── بيانات SMP عامة ──────────────────────────────────────────────────

/// عدد APs الفعّالة (لا يشمل BSP)
static AP_COUNT: AtomicUsize = AtomicUsize::new(0);
/// عدد APs الجاهزة (وصلوا لـ ap_rust_entry)
static AP_ONLINE: AtomicUsize = AtomicUsize::new(0);

use core::sync::atomic::AtomicU8;

/// APICIDs المكتشفة — BSP دائماً [0]
static AP_APIC_IDS: [AtomicU8; MAX_CPUS] = [const { AtomicU8::new(0) }; MAX_CPUS];
static AP_APIC_COUNT: AtomicUsize = AtomicUsize::new(0);

// P51-fix: جدول تعيين APIC-ID → logical CPU index (1..MAX_CPUS).
// BSP دائماً logical_id = 0.
// SENTINEL=0xFF يعني "غير مُعيَّن".
const APIC_ID_SENTINEL: u8 = 0xFF;
static APIC_TO_LOGICAL: [AtomicU8; 256] = [const { AtomicU8::new(APIC_ID_SENTINEL) }; 256];

/// احصل على logical CPU id من APIC hardware ID.
/// يُعيد 0 (BSP) إن لم يُعثر على تعيين (fallback آمن).
pub fn apic_id_to_logical(apic_id: u8) -> usize {
    let v = APIC_TO_LOGICAL[apic_id as usize].load(Ordering::Acquire);
    if v == APIC_ID_SENTINEL { 0 } else { v as usize }
}

pub fn cpu_count() -> usize { 1 + AP_COUNT.load(Ordering::Relaxed) }
pub fn online_count() -> usize { AP_ONLINE.load(Ordering::Relaxed) }

// ── Trampoline binary (16-bit → 64-bit) ──────────────────────────────

extern "C" {
    static trampoline_start: u8;
    static trampoline_end:   u8;
}

core::arch::global_asm!(
    ".code16",
    "trampoline_start:",
    // [0x8000] كود 16-bit real mode
    ".byte 0xFA",                         // cli
    ".byte 0xFC",                         // cld
    ".byte 0x31, 0xC0",                   // xor ax, ax
    ".byte 0x8E, 0xD8",                   // mov ds, ax
    ".byte 0x8E, 0xC0",                   // mov es, ax
    ".byte 0x8E, 0xD0",                   // mov ss, ax
    ".byte 0x0F, 0x01, 0x16, 0x20, 0x90", // lgdt [0x9020]
    ".byte 0x0F, 0x20, 0xC0",             // mov eax, cr0
    ".byte 0x0C, 0x01",                   // or al, 1
    ".byte 0x0F, 0x22, 0xC0",             // mov cr0, eax
    ".byte 0xEA, 0x20, 0x80, 0x08, 0x00", // jmp 0x08:0x8020
    // 28 بايت -> 4 بايت حشو للوصول لـ 0x8020
    ".byte 0x90, 0x90, 0x90, 0x90",

    ".code32",
    "trampoline32:",
    // [0x8020] كود 32-bit protected mode
    ".byte 0x66, 0xB8, 0x10, 0x00",       // mov ax, 0x10
    ".byte 0x8E, 0xD8",                   // mov ds, ax
    ".byte 0x8E, 0xC0",                   // mov es, ax
    ".byte 0x8E, 0xD0",                   // mov ss, ax
    ".byte 0x0F, 0x20, 0xE0",             // mov eax, cr4
    ".byte 0x0C, 0x20",                   // or al, 0x20 (CR4.PAE = 1)
    ".byte 0x0F, 0x22, 0xE0",             // mov cr4, eax
    ".byte 0xA1, 0x00, 0x90, 0x00, 0x00", // mov eax, [0x9000] (CR3)
    ".byte 0x0F, 0x22, 0xD8",             // mov cr3, eax
    ".byte 0xB9, 0x80, 0x00, 0x00, 0xC0", // mov ecx, 0xC0000080 (EFER)
    ".byte 0x0F, 0x32",                   // rdmsr
    ".byte 0x0B, 0x05, 0x88, 0x90, 0x00, 0x00", // or eax, [0x9088] (LME + NXE إن دعمها BSP)
    ".byte 0x0F, 0x30",                   // wrmsr
    ".byte 0x0F, 0x20, 0xC0",             // mov eax, cr0
    ".byte 0x0F, 0xBA, 0xE8, 0x1F",       // bts eax, 31 (CR0.PG = 1)
    ".byte 0x0F, 0x22, 0xC0",             // mov cr0, eax
    ".byte 0xEA, 0x60, 0x80, 0x00, 0x00, 0x18, 0x00", // jmp 0x18:0x00008060
    // 58 بايت -> 6 بايت حشو للوصول لـ 0x8060 بدقة
    ".byte 0x90, 0x90, 0x90, 0x90, 0x90, 0x90",

    ".code64",
    "trampoline64:",
    // [0x8060] كود 64-bit Long Mode
    // P138-fix: قراءة APIC ID من LAPIC (MMIO 0xFEE00020) لاختيار المكدس الصحيح
    // من جدول AP_STACK_TABLE[apic_id] بدلاً من 0x9008 المشترك بين جميع APs.
    // يمنع AP المتأخر من سرقة مكدس AP تالٍ لو استيقظ بعد انتهاء مهلة BSP.
    "mov eax, dword ptr [0xFEE00020]", // LAPIC ID register
    "shr eax, 24",                     // APIC ID في البتات [31:24]
    "and eax, 0xFF",                   // mask آمن
    "lea rcx, [rax * 8 + 0x9050]",     // AP_STACK_TABLE + apic_id * 8
    "mov rsp, [rcx]",                  // RSP الخاص بهذا AP تحديداً
    "mov rax, qword ptr [0x9018]",     // AP_ENTRY_PTR = عنوان ap_rust_entry الكامل (64-bit PIC)
    "call rax",
    "trampoline_halt:",
    "cli",
    "hlt",
    "jmp trampoline_halt",
    "trampoline_end:",
    ".code64",
);

// ── نقطة الدخول الصدئة للـ AP ─────────────────────────────────────────

/// يُستدعى من كل AP بعد انتقاله لـ 64-bit Long Mode.
///
/// # Safety
/// يعمل بدون Rust runtime — لا stack guard، لا panic handler جاهز.
#[no_mangle]
pub unsafe extern "C" fn ap_rust_entry() -> ! {
    // P139-fix: تحميل CR3 الحقيقي الكامل (64-bit) إذا كان الترامبولين استخدم PML4 مؤقتة.
    // 0x9080 يحتوي على CR3 الكامل الذي كتبه BSP قبل إطلاق APs.
    // على الأجهزة ذات RAM ≥ 16GB (UEFI CR3 > 4GB)، هذا يُعيد تحميل PML4 الحقيقية.
    // على الأجهزة العادية (CR3 < 4GB)، القيمة مطابقة للموجودة ← idempotent.
    let real_cr3 = core::ptr::read_volatile(0x9080u64 as *const u64);
    if real_cr3 != 0 {
        core::arch::asm!("mov cr3, {}", in(reg) real_cr3, options(nostack, nomem));
    }

    // ⑤ إصلاح TSS: نحصل على cpu_id من LAPIC ID أولاً
    // ثم init_ap يبني GDT+TSS مستقلين بدل الـ Shared BSP TSS
    let apic_id = apic::current_cpu_id();
    // P51-fix: استخدام logical_id (1..N) بدل APIC hardware ID.
    // يضمن أن المؤشر لا يتجاوز MAX_CPUS حتى لو كانت APIC IDs غير متسلسلة.
    let cpu_id = apic_id_to_logical(apic_id);

    // P93-fix: استدعاء cpu_preflight() على كل AP لضبط EFER.NXE + EFER.SCE + CR4.SMEP
    // بدون هذا: بت NX (63) في PTEs هو Reserved Bit (EFER.NXE=0) → #PF(RSVD) فور أول وصول لصفحة
    // مُعلَّمة NX (أي صفحة بيانات مستخدم أو مكدس). يُطلق النواة على جميع APs قبل أي شيء آخر.
    // cpu_preflight() آمنة للاستدعاء المتكرر (CPUID + wrmsr idempotent).
    super::cpu::cpu_preflight();

    // 1. تحميل GDT + TSS + Per-CPU GS مبكراً (ليصبح current_logical_cpu_id عبر GS صالحاً فوراً)
    super::gdt::init_ap(cpu_id, 0); // stack = 0 مؤقتاً، يُضبط في context switch
    super::percpu::init_ap(cpu_id);
    super::idt::reload();

    // 2. تهيئة Local APIC (مع رسم MMIO إذا لم يُرسم بعد)
    apic::init_local_apic();
    apic::init_apic_timer();

    // 3-B. تهيئة Syscall MSRs لهذا AP (إصلاح P11)
    // بدون هذا السطر: EFER.SCE=0 و LSTAR=0 → أي syscall من Ring 3 على هذا AP يُطلق #UD!
    // نفس ما يفعله BSP في arch/x86_64/mod.rs عبر syscall::init()
    super::syscall::init();

    // 4. إشارة "جاهز" للـ BSP
    let flag = AP_READY_FLAG as *mut u32;
    core::ptr::write_volatile(flag, 1);
    AP_ONLINE.fetch_add(1, Ordering::Release);

    // 5. تفعيل interrupts → دخول scheduler loop (Phase 38-B)
    crate::arch::irq_enable();

    // كل AP يدور في حلقة: ينتظر نبضة APIC Timer → يجدول مهمة Ready
    loop {
        unsafe { crate::sched::ap_schedule(); }
        crate::arch::halt(); // انتظر المقاطعة القادمة (APIC Timer)
    }
}

// ── تشغيل APs ─────────────────────────────────────────────────────────

/// مكدسات APs — كل AP يحصل على 16KB
const AP_STACK_SIZE: usize = 16 * 1024;
const MAX_APS: usize = MAX_CPUS - 1;

#[repr(align(16))]
struct ApStack([u8; AP_STACK_SIZE]);
static AP_STACKS: crate::sync::SyncCell<[ApStack; MAX_APS]> =
    crate::sync::SyncCell::new([
        ApStack([0; AP_STACK_SIZE]),
        ApStack([0; AP_STACK_SIZE]),
        ApStack([0; AP_STACK_SIZE]),
        ApStack([0; AP_STACK_SIZE]),
        ApStack([0; AP_STACK_SIZE]),
        ApStack([0; AP_STACK_SIZE]),
        ApStack([0; AP_STACK_SIZE]),
    ]);

/// تهيئة SMP — يُستدعى من kernel_main بعد PMM + GDT + IDT.
///
/// # Safety
/// يكتب على 0x8000 (يجب أن تكون معيَّنة) ويرسل SIPIs.
pub unsafe fn init_smp(rsdp_phys: u64) {
    // Req #9: معايرة TSC قبل INIT-SIPI-SIPI
    time::calibrate_tsc();
    // 1. قراءة MADT
    let madt = parse_madt(rsdp_phys);
    apic::set_lapic_base(madt.lapic_base);

    // 2. تهيئة BSP APIC
    apic::init_local_apic();
    apic::init_apic_timer();

    let bsp_apic_id = apic::current_cpu_id();

    // 3. جمع APIC IDs للـ APs (استبعاد BSP)
    let mut ap_count = 0usize;
    for i in 0..madt.count {
        let entry = madt.entries[i];
        if entry.apic_id == bsp_apic_id { continue; }
        if ap_count >= MAX_APS { break; }
        AP_APIC_IDS[ap_count].store(entry.apic_id, Ordering::Release);
        // P51-fix: تعيين logical_id = ap_count + 1 (BSP=0, AP0=1, AP1=2, ...)
        APIC_TO_LOGICAL[entry.apic_id as usize].store((ap_count + 1) as u8, Ordering::Release);
        ap_count += 1;
    }
    AP_COUNT.store(ap_count, Ordering::Relaxed);
    AP_APIC_COUNT.store(ap_count, Ordering::Relaxed);

    if ap_count == 0 {
        crate::serial_log!("[SMP] single-core — no APs found\n");
        return;
    }

    // 4. نسخ trampoline → 0x8000
    let src_start = &trampoline_start as *const u8;
    let src_end   = &trampoline_end   as *const u8;
    let size = src_end as usize - src_start as usize;
    if size > 0 && size <= 0x1000 {
        core::ptr::copy_nonoverlapping(
            src_start,
            TRAMPOLINE_PHYS as *mut u8,
            size,
        );
    }

    // 5. كتابة CR3 و مكدسات و GDT للـ APs
    let cr3: u64;
    core::arch::asm!("mov {}, cr3", out(reg) cr3);

    // P139-fix: الترامبولين يعمل في 32-bit Protected Mode ويقرأ CR3 كـ 32-bit فقط.
    // على UEFI مع RAM ≥ 16GB، قد تُخصَّص PML4 فوق 4GB → CR3 يُبتر → Triple Fault فوري.
    // الحل: نتحقق من CR3 ≥ 4GB ثم نُخصص Identity-Map PML4 مؤقتة مضمونة تحت 2GB.
    // بعد انتقال AP إلى Long Mode 64-bit، نضع CR3 الحقيقي في 0x9080 ليُحمَّله ap_rust_entry.
    let trampoline_cr3: u32 = if cr3 > u32::MAX as u64 {
        crate::serial_log!("[SMP] CR3=0x{:x} above 4GB — allocating low-memory trampoline PML4\n", cr3);
        // خصص إطاراً تحت 2GB لـ PML4 مؤقتة (Identity Map 0..2GB فقط)
        match crate::mm::alloc_frame() {
            Some(low_pml4) => {
                // صفّر الصفحة أولاً
                core::ptr::write_bytes(low_pml4 as *mut u8, 0, 4096);
                // انسخ من PML4 الحالية الإدخالات المطلوبة للـ Identity Map (entries 0 و 0x88)
                // نقرأ من CR3 الحالي (فوق 4GB لكن في Identity Map الكرنل الحالية)
                let src_pml4 = cr3 as *const u64;
                let dst_pml4 = low_pml4 as *mut u64;
                // entry 0: أول 1GB (0x0..0x4000_0000) — يغطي الـ Trampoline
                dst_pml4.write_volatile(src_pml4.read_volatile());
                // entry 1: 1-2GB — مطلوب للـ Identity Map الكامل
                dst_pml4.add(1).write_volatile(src_pml4.add(1).read_volatile());
                crate::serial_log!("[SMP] trampoline PML4 @ 0x{:x} (< 4GB)\n", low_pml4);
                low_pml4 as u32
            }
            None => {
                // PMM نفد — نطبع تحذيراً وننتقل للحل القديم (قد يفشل)
                crate::serial_log!("[SMP] WARN: CR3=0x{:x} above 4GB and no low frame — AP boot may fail\n", cr3);
                cr3 as u32 // بتر مع تحذير
            }
        }
    } else {
        cr3 as u32 // CR3 ضمن 4GB — آمن
    };
    // كتابة CR3 المؤمَّن (< 4GB) في موقع الـ trampoline
    let cr3_ptr = AP_CR3_ADDR as *mut u32;
    core::ptr::write_volatile(cr3_ptr, trampoline_cr3);
    // كتابة CR3 الحقيقي الكامل (64-bit) في 0x9080 ليُحمَّله ap_rust_entry بعد Long Mode
    let cr3_full_ptr = 0x9080u64 as *mut u64;
    core::ptr::write_volatile(cr3_full_ptr, cr3);
    // تمرير بتات EFER (LME | NXE إن دعمها المعالج) إلى 0x9088 قبل تفعيل CR0.PG
    let bsp_efer = super::cpu::rdmsr(0xC000_0080);
    let ap_efer_bits = ((bsp_efer & ((1 << 8) | (1 << 11))) as u32) | (1 << 8);
    core::ptr::write_volatile(0x9088u64 as *mut u32, ap_efer_bits);
    // كتابة عنوان ap_rust_entry الفعلي (يُحسب عبر RIP-relative → متوافق مع Virtual KASLR)
    core::ptr::write_volatile(AP_ENTRY_PTR as *mut u64, ap_rust_entry as *const () as u64);

    // إعداد GDTR مؤقت عند 0x9020 و Descriptors عند 0x9028
    let gdtr_low = (31u64) | ((AP_GDT_BASE as u32 as u64) << 16);
    core::ptr::write_volatile(AP_GDTR_PTR as *mut u64, gdtr_low);

    let gdt_ptr = AP_GDT_BASE as *mut u64;
    core::ptr::write_volatile(gdt_ptr.add(0), 0x0000000000000000); // [0x00] Null
    core::ptr::write_volatile(gdt_ptr.add(1), 0x00CF9A000000FFFF); // [0x08] KCode32
    core::ptr::write_volatile(gdt_ptr.add(2), 0x00CF92000000FFFF); // [0x10] KData32
    core::ptr::write_volatile(gdt_ptr.add(3), 0x00209A0000000000); // [0x18] KCode64

    // 6. تشغيل كل AP
    for i in 0..ap_count {
        let apic_id = AP_APIC_IDS[i].load(Ordering::Acquire);
        let stack_top = (*AP_STACKS.get())[i].0.as_ptr().add(AP_STACK_SIZE) as u64;

        let stack_entry_ptr = (AP_STACK_TABLE + (apic_id as u64) * 8) as *mut u64;
        core::ptr::write_volatile(stack_entry_ptr, stack_top);

        let sp_ptr = AP_STACK_PTR as *mut u64;
        core::ptr::write_volatile(sp_ptr, stack_top);

        let flag = AP_READY_FLAG as *mut u32;
        core::ptr::write_volatile(flag, 0);

        apic::send_init(apic_id);
        time::mdelay(10); // Req #9: Calibrated 10ms delay (INIT IPI)

        apic::send_sipi(apic_id, TRAMPOLINE_PHYS);
        time::udelay(200); // Req #9: Calibrated 200μs delay (SIPI gap)
        apic::send_sipi(apic_id, TRAMPOLINE_PHYS);

        // انتظار جهوز AP (حد أقصى 500ms مُعاير عبر TSC)
        let mut timed_out = true;
        for _ in 0..5_000u32 {
            if core::ptr::read_volatile(flag) != 0 {
                timed_out = false;
                break;
            }
            time::udelay(100);
        }
        if timed_out {
            crate::serial_log!("[SMP] AP {} timeout — skipping\n", apic_id);
        }

        if timed_out {
            // P138-fix: عند Timeout، صفّر مكدس هذا AP في الجدول.
            // إذا استيقظ AP المتأخر لاحقاً، سيجد RSP=0 ويصطدم بـ #PF بدلاً من سرقة مكدس AP آخر.
            // هذا أسلم من ترك قيمة صالحة قد تُشاركها APs.
            core::ptr::write_volatile(stack_entry_ptr, 0u64);
            crate::serial_log!("[SMP] AP {} stack invalidated (timeout)\n", apic_id);
        } else {
            crate::serial_log!("[SMP] AP {} online ✅\n", apic_id);
        }
    }

    // P161-fix: بعد انتهاء جميع الإطلاقات، نُصحح AP_COUNT ليعكس
    // الأنوية التي دخلت فعلياً (AP_ONLINE) لا ما قرأه MADT.
    // broadcast_tlb_flush تعتمد على cpu_count() → 1 + AP_COUNT.
    // إذا فشل AP في الإقلاع، AP_COUNT يظل أكبر → TLB_ACK_PENDING لا يصل الصفر → Livelock.
    let actually_online = AP_ONLINE.load(Ordering::Acquire);
    AP_COUNT.store(actually_online, Ordering::Release);

    crate::serial_log!("[SMP] {} cores online\n", 1 + AP_ONLINE.load(Ordering::Relaxed));
}
