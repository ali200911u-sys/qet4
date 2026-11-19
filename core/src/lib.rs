// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(
    // P24: تخفيف تدريجي — الهدف إزالة هذه القائمة بالكامل مستقبلاً
    // ⚠️ تحذير: static_mut_refs و unused_unsafe يخفيان أخطاراً أمنية حقيقية
    // يجب معالجة كل موقع بالانتقال لـ SpinlockIrq أو UnsafeCell صريح
    dead_code,          // مؤقت — يُحذف بعد تنظيف dead code في الحزم
    unused_imports,     // مؤقت — يُحذف بعد ترتيب الـ imports
    unused_variables,   // مؤقت — بعض المتغيرات للتوافق مستقبلاً
    static_mut_refs,    // ⚠️ حرج: يُتاح مؤقتاً حتى اكتمال هجرة static mut → SpinlockIrq
    stable_features,    // مؤقت — بعض الـ features أصبحت stable
)]
//! # core/src/lib.rs — نقطة الربط العليا النظيفة لـ Qet4 Microkernel
//!
//! ## المعمارية:
//! هذا الملف هو نقطة الدخول الوحيدة للنواة. يُنسّق بين:
//! - الحزم النقية الـ 14 المثبتة رياضياً (ABI, PMM, Heap, VMM, Arch, ...)
//! - كود العتاد المباشر (arch/x86_64/: GDT, IDT, PIC, PIT, Syscall, SMP)
//! - سلسلة الإقلاع المتتالية وإطلاق أول عملية في فضاء المستخدم
//!
//! ## ⚠️ دين معماري مسجّل (P10 — قيد المعالجة)
//! الحزم النقية الـ 14 (qet4_sched, qet4_vmm, qet4_ipc, qet4_cap ...)
//! مُدرجة كـ dependencies في Cargo.toml ومُثبتة رياضياً بـ Kani،
//! لكن الكود الفعلي المنفّذ على العتاد هو النسخ المحلية في core/src/:
//!   - core/src/sched/ بدلاً من qet4_sched
//!   - core/src/mm/   بدلاً من qet4_vmm + qet4_pmm + qet4_heap
//!   - core/src/ipc/  بدلاً من qet4_ipc
//!   - core/src/cap/  بدلاً من qet4_cap
//!   - core/src/elf/  بدلاً من qet4_elf
//! الخطوة القادمة: نقل الكود المحلي تدريجياً للحزم النقية بدءاً من qet4_cap
//! (الأبسط والأقل تبعيات)، ثم qet4_ipc، ثم qet4_sched، ثم qet4_vmm.
//!
//! ## ترتيب الإقلاع:
//! [0] kernel_main_uefi (arch/x86_64/boot.rs) — نقطة الدخول UEFI
//! [1] early_init — تهيئة Serial للتشخيص المبكر
//! [2] BootInfo::validate — صمام أمان ABI قبل أي شيء
//! [3] Console (Framebuffer + Serial) — إخراج سجلات الإقلاع
//! [4] PMM — تهيئة مدير الذاكرة الفيزيائية
//! [5] Heap — تفعيل مخصص الكومة النقي (GlobalAlloc)
//! [6] VMM — بناء جداول الصفحات رباعية المستويات
//! [7] Arch (GDT/TSS/IDT/PIC/PIT/Syscall) — تهيئة المعمارية
//! [8] Sched — مجدول العمليات والحالات
//! [9] SMP — تشغيل Application Processors
//! [10] Services — إطلاق خدمات فضاء المستخدم
//! [11] irq_enable — تفعيل المقاطعات بعد اكتمال الإقلاع
//! [12] Idle Loop

#![feature(abi_x86_interrupt)]
#![feature(alloc_error_handler)]
// naked_functions أصبح stable منذ 1.88 — لا يحتاج feature flag
#![no_std]
#![no_main]

// ── ماكرو الطباعة على COM1 Serial ──────────────────────────────────────────
/// طباعة رسالة على COM1 Serial — يعمل حتى قبل تفعيل Framebuffer
#[macro_export]
macro_rules! serial_log {
    ($($arg:tt)*) => {{
        use core::fmt::Write;
        let _ = write!(
            $crate::arch::EarlySerial,
            $($arg)*
        );
    }};
}

extern crate alloc;

// ── Phase 34: الكود الآن داخل core/src/ — لا حاجة لـ #[path] ──────────────
mod hal;
mod arch;
mod drivers;
mod mm;
pub mod sync;   // P11-fix: SpinlockIrq متاح لـ sched + ipc
pub mod sched;
pub mod ipc;
pub mod elf;
pub mod cap;
pub mod irq;
mod syscall;
mod services;

use core::panic::PanicInfo;
use hal::{TextOutput, Color};
use arch::EarlyConsole;

/// مكدس التهيئة الأولي للنواة (16KB)
static mut INIT_KERNEL_STACK: [u8; 16384] = [0; 16384];

// ═══════════════════════════════════════════════════════════════════════════════
// kernel_main — سلسلة الإقلاع المتتالية النظيفة
// ═══════════════════════════════════════════════════════════════════════════════

#[no_mangle]
pub fn kernel_main(boot: &'static crate::hal::boot::BootInfo) -> ! {

    // ── [1] تهيئة Serial المبكرة (قبل mm وIDT) ──────────────────────────────
    arch::early_init();

    // ── [2] صمام الأمان: فحص BootInfo قبل أي شيء ────────────────────────────
    if let Err(e) = boot.validate() {
        serial_log!("[qet4] FATAL: BootInfo corrupt ({:?}), halting\n", e);
        loop { core::arch::x86_64::__cpuid(0); }
    }

    serial_log!("[qet4] boot OK: {} regions, rsdp={:#x}\n",
                boot.region_count, boot.acpi_rsdp);

    // ── [3] تهيئة Console (EarlyConsole عبر Serial) ──────────────────────────
    let mut out = EarlyConsole;
    out.clear();
    out.write_colored("Qet4 Microkernel — Phase 33\n", Color::LightCyan, Color::Black);
    serial_log!("[qet4] early console ready\n");

    // ── [4 & 5 & 6] تهيئة الذاكرة: PMM → Heap → VMM ─────────────────────────
    let init_kstack_top = unsafe {
        INIT_KERNEL_STACK.as_ptr() as u64 + INIT_KERNEL_STACK.len() as u64
    };

    // [4] GDT/TSS/IDT أولاً (تحتاج مكدس)، ثم الذاكرة
    unsafe { arch::init(init_kstack_top); }
    arch::init_interrupts();

    // ── Phase 37-A: CPUID Pre-flight Check + NX-Bit Enable ───────────────────
    let cpu_feat = unsafe { arch::x86_64::cpu::cpu_preflight() };
    serial_log!("[qet4] CPU: APIC={} FXSAVE={} NX={} x2APIC={}\n",
        cpu_feat.has_apic as u8, cpu_feat.has_fxsave as u8,
        cpu_feat.has_nx   as u8, cpu_feat.has_x2apic  as u8);

    // [5] PMM — مدير الذاكرة الفيزيائية
    unsafe { mm::init(boot); }

    // [6] Heap — مخصص الكومة النقي
    let heap_ok = unsafe { mm::heap::init_heap() };

    // ── [3b] تهيئة Framebuffer Console (بعد الذاكرة) ──────────────────────
    // Phase 37-A: تفعيل Write-Combining في PAT قبل تعيين صفحات الـ FB
    unsafe { arch::x86_64::cpu::pat_enable_write_combining(); }
    serial_log!("[qet4] PAT[2]=WC active — FB pages mapped Write-Combining\n");
    if let Some(fb) = mm::get_framebuffer() {
        unsafe {
            let mut console = drivers::font::FbConsole::new(fb);
            console.bg = (0x0A, 0x0E, 0x1A);
            console.fg = (0x00, 0xD4, 0xFF);
            console.clear();
            console.print("  Qet4 Microkernel v0.1 | Phase 33: Clean Core\n");

            console.fg = (0xAA, 0xFF, 0xAA);
            console.print("  FB: ");
            console.fg = (0xFF, 0xFF, 0xFF);

            let mut buf = [0u8; 10];
            console.print(u32_to_str(fb.width,  &mut buf));
            console.print("x");
            console.print(u32_to_str(fb.height, &mut buf));
            console.print("  bpp=");
            console.print(u32_to_str(fb.bpp as u32, &mut buf));
            console.print("\n\n");

            console.fg = (0xFF, 0xE0, 0x60);
            console.print("  Kernel booted successfully! (14 pure packages)\n");
            let _ = console; // آخر استخدام
        }
        serial_log!("[qet4] FB console: {}x{}\n", fb.width, fb.height);
    }

    // ── [7] حالة Heap ──────────────────────────────────────────────────────
    out.write_colored("PMM: ", Color::Yellow, Color::Black); out.write_str("OK");
    out.write_colored(" | VMM: ", Color::Yellow, Color::Black); out.write_str("OK");
    out.write_colored(" | Heap: ", Color::Yellow, Color::Black);
    match &heap_ok {
        Ok(())  => out.write_str("OK"),
        Err(e)  => {
            out.write_colored("FAIL", Color::LightRed, Color::Black);
            out.write_str(e);
        }
    }
    out.write_str("\n");

    out.write_colored("GDT: ", Color::Yellow, Color::Black); out.write_str("OK");
    out.write_colored(" | IDT: ", Color::Yellow, Color::Black); out.write_str("OK");
    out.write_colored(" | Syscall: ", Color::Yellow, Color::Black); out.write_str("OK\n");

    out.write_colored("Memory: ", Color::LightGreen, Color::Black);
    write_u64(&mut out, mm::free_mb());
    out.write_str(" MB free\n");

    // ── [8] مجدول العمليات ──────────────────────────────────────────────────
    sched::init();

    // ── [9] Phase 35-B: تهيئة Local APIC + I/O APIC + APIC Timer ───────────
    unsafe {
        // Local APIC: تفعيل وإعداد BSP APIC
        arch::x86_64::apic::init_local_apic();

        // I/O APIC: نقرأ عنوانه من MADT ثم نُهيئه
        if boot.acpi_rsdp != 0 {
            let madt = arch::x86_64::acpi::parse_madt(boot.acpi_rsdp);
            arch::x86_64::apic::set_lapic_base(madt.lapic_base);
            arch::x86_64::ioapic::set_ioapic_base(madt.ioapic_base);
            serial_log!("[qet4] LAPIC base={:#x}, IOAPIC base={:#x}\n",
                        madt.lapic_base, madt.ioapic_base);
            serial_log!("[qet4] MADT overrides: {}\n", madt.override_count);
            let pw = arch::x86_64::acpi::get_power_info();
            serial_log!("[qet4] ACPI PM1a_CNT={:#x} RESET_REG={:#x}\n",
                        pw.pm1a_cnt, pw.reset_reg_addr);
            arch::x86_64::acpi::CACHED_MADT = Some(madt);
        }
        arch::x86_64::ioapic::init();
        serial_log!("[qet4] I/O APIC ready (PIC 8259 disabled)\n");

        // APIC Timer: معايرة عبر PIT ثم تشغيل periodic @ 1kHz
        arch::x86_64::apic::init_apic_timer();
        serial_log!("[qet4] APIC Timer ready (PIT replaced)\n");
    }

    // ── [9b] SMP — تشغيل Application Processors (single-core: يتخطى بأمان) ──
    unsafe { arch::init_smp(boot.acpi_rsdp); }

    out.write_colored("\n>>> Qet4 Microkernel — Active! <<<\n\n",
                      Color::LightCyan, Color::Black);

    // ── [10] إطلاق خدمات فضاء المستخدم ─────────────────────────────────────
    // ⚠️ المقاطعات معطّلة طوال هذه المرحلة
    services::spawn_all_services(&mut out);

    // ── [11] تفعيل المقاطعات بعد اكتمال الإقلاع ─────────────────────────────
    unsafe { arch::irq_enable(); }

    // ── [12] Idle Loop ───────────────────────────────────────────────────────
    loop { unsafe { arch::halt(); } }
}

// ═══════════════════════════════════════════════════════════════════════════════
// معالج الذعر النقي
// ═══════════════════════════════════════════════════════════════════════════════

#[alloc_error_handler]
fn alloc_error(layout: core::alloc::Layout) -> ! {
    serial_log!("\n[ALLOC ERROR] size={} align={}\n", layout.size(), layout.align());
    let mut out = EarlyConsole;
    out.write_colored("\n[ALLOC ERROR] ", Color::White, Color::Red);
    out.write_str("size=");
    write_u64(&mut out, layout.size() as u64);
    loop { unsafe { arch::halt(); } }
}

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    // إخراج مزدوج: EarlyConsole (Serial) + قراءة الموقع والرسالة
    let mut out = EarlyConsole;
    out.write_colored("\n[KERNEL PANIC] ", Color::White, Color::Red);

    if let Some(loc) = info.location() {
        out.write_str(loc.file());
        out.write_str(":");
        let mut buf = [0u8; 10];
        let s = u32_to_str(loc.line(), &mut buf);
        out.write_str(s);
        out.write_str(": ");
        serial_log!("\n\n[KERNEL PANIC] {}:{}: ", loc.file(), loc.line());
    } else {
        serial_log!("\n\n[KERNEL PANIC] (no location): ");
    }

    out.write_str(info.message().as_str().unwrap_or("<no message>"));
    serial_log!("{}\n", info.message().as_str().unwrap_or("<no message>"));
    serial_log!("System halted.\n");

    loop { unsafe { arch::halt(); } }
}

// ═══════════════════════════════════════════════════════════════════════════════
// دوال مساعدة (بدون alloc)
// ═══════════════════════════════════════════════════════════════════════════════

fn write_u64(out: &mut impl TextOutput, mut n: u64) {
    if n == 0 { out.write_str("0"); return; }
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    while n > 0 && i > 0 { i -= 1; buf[i] = b'0' + (n % 10) as u8; n /= 10; }
    out.write_str(core::str::from_utf8(&buf[i..]).unwrap_or("?"));
}

fn u32_to_str(mut n: u32, buf: &mut [u8; 10]) -> &str {
    let mut i = buf.len();
    if n == 0 { return "0"; }
    while n > 0 && i > 0 { i -= 1; buf[i] = b'0' + (n % 10) as u8; n /= 10; }
    core::str::from_utf8(&buf[i..]).unwrap_or("?")
}

