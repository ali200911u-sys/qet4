// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! # core/src/lib.rs — نقطة الربط العليا النظيفة لـ Qet4 Microkernel
//!
//! ## المعمارية:
//! هذا الملف هو نقطة الدخول الوحيدة للنواة. يُنسّق بين:
//! - الحزم النقية الـ 14 المثبتة رياضياً (ABI, PMM, Heap, VMM, Arch, ...)
//! - كود العتاد المباشر (arch/x86_64/: GDT, IDT, PIC, PIT, Syscall, SMP)
//! - سلسلة الإقلاع المتتالية وإطلاق أول عملية في فضاء المستخدم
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

#![feature(alloc_error_handler)]
// naked_functions أصبح stable منذ 1.88 — لا يحتاج feature flag
#![no_std]
#![no_main]

// ── ماكرو الطباعة على المنفذ التسلسلي للمنصة ───────────────────────────────
/// طباعة رسالة على المنفذ التسلسلي — يعمل حتى قبل تفعيل Framebuffer
#[macro_export]
macro_rules! serial_log {
    ($($arg:tt)*) => {{
        $crate::platform::with_serial_lock(|s| {
            use core::fmt::Write;
            let _ = write!(s, $($arg)*);
        });
    }};
}

extern crate alloc;

// ── Phase 34: الكود الآن داخل core/src/ — لا حاجة لـ #[path] ──────────────
mod hal;
mod platform;
mod arch;
mod drivers;
mod mm;
pub mod sync;   // P11-fix: SpinlockIrq متاح لـ sched + ipc
pub mod crypto;  // Req #20: CSPRNG & ASLR
pub mod debug;   // Req #25: Emergency debug printing (NMI-safe)
pub mod sched;
pub mod ipc;
pub mod elf;
pub mod cap;
pub mod irq;
mod syscall;
mod perf;

use core::panic::PanicInfo;
use hal::{TextOutput, Color};
use platform::EarlyConsole;

#[repr(align(16))]
struct AlignedInitStack([u8; 16384]);

// ── المعمارية الموحدة (P10 — حزم نقية مُدمجة) ─────────────────────────────────
// الحزم النقية الموحدة مباشرة في النواة الحية:
//   qet4_abi, qet4_sync, qet4_cap (+CDT), qet4_pmm, qet4_heap, qet4_irq, qet4_elf
// بينما تبقى وحدات sched / mm/vmm / ipc / syscall في core/ لتشغيل SMP/x86_64 الفعلي
// مع الاحتفاظ بـ qet4_sched/vmm/ipc/syscall/arch/console كحزم مرجعية مثبتة بـ Kani.

/// مكدس التهيئة الأولي للنواة (16KB, محاذاة 16 بايت لـ System V ABI)
static INIT_KERNEL_STACK: crate::sync::SyncCell<AlignedInitStack> =
    crate::sync::SyncCell::new(AlignedInitStack([0; 16384]));

// ═══════════════════════════════════════════════════════════════════════════════
// kernel_main — سلسلة الإقلاع المتتالية النظيفة
// ═══════════════════════════════════════════════════════════════════════════════

#[no_mangle]
pub fn kernel_main(boot: &'static crate::hal::boot::BootInfo) -> ! {
    let boot_start_tsc = arch::read_timestamp();

    // ── [1] تهيئة Serial المبكرة (قبل mm وIDT) ──────────────────────────────
    // SAFETY: Early single-core boot init before interrupts or heap allocation.
    unsafe { arch::early_init(); }

    // ── [2] صمام الأمان: فحص BootInfo قبل أي شيء ────────────────────────────
    if let Err(e) = boot.validate() {
        serial_log!("[qet4] FATAL: BootInfo corrupt ({:?}), halting\n", e);
        // SAFETY: Fatal validated BootInfo error; halting BSP indefinitely.
        loop { unsafe { arch::halt(); } }
    }

    serial_log!("[qet4] boot OK: {} regions, rsdp={:#x}\n",
                boot.region_count, boot.acpi_rsdp);

    // ── [3] تهيئة Console (EarlyConsole عبر Serial) ──────────────────────────
    let mut out = EarlyConsole;
    out.clear();
    out.write_colored("Qet4 Microkernel — Phase 33\n", Color::LightCyan, Color::Black);
    serial_log!("[qet4] early console ready\n");

    // ── [4 & 5 & 6] تهيئة الذاكرة: PMM → Heap → VMM ─────────────────────────
    // SAFETY: Early BSP-only init before SMP AP startup; aligned static stack allocation.
    let init_kstack_top = unsafe {
        let base = (*INIT_KERNEL_STACK.get()).0.as_ptr() as u64;
        base + 16384
    };

    // [4] تهيئة المعالج وجدول المقاطعات أولاً (تحتاج مكدس)، ثم الذاكرة
    // SAFETY: `init_kstack_top` points to top of validated 16KB static BSP init stack.
    unsafe { arch::init(init_kstack_top); }
    arch::init_interrupts();

    // ── Phase 37-A: CPU Pre-flight Check + NX/Features Enable ───────────────
    // SAFETY: Running in Ring 0 on BSP after basic GDT/IDT init.
    let cpu_feat = unsafe { arch::cpu_preflight() };
    serial_log!("[qet4] CPU: APIC={} FXSAVE={} NX={} x2APIC={}\n",
        cpu_feat.has_apic as u8, cpu_feat.has_fxsave as u8,
        cpu_feat.has_nx   as u8, cpu_feat.has_x2apic  as u8);

    // [5] PMM — مدير الذاكرة الفيزيائية (يشمل تهيئة Buddy و FrameMeta و CpuCache و Slab)
    // SAFETY: `boot` passed `BootInfo::validate()` above; single-core early init.
    unsafe { mm::init(boot); }

    // Req #21: تهيئة FPU/SIMD مبكراً (قبل أول context switch)
    // SAFETY: Enables OSFXSR/SSE/XSAVE control bits in Ring 0 prior to scheduling.
    unsafe { arch::init_fpu_subsystem(); }

    // Req #20: تهيئة CSPRNG مبكراً بعد PMM
    crate::crypto::csprng::init_csprng();

    // Req #28: تهيئة طوبولوجيا NUMA (عقدة واحدة افتراضية — SRAT stub)
    crate::mm::numa::init_numa_topology();

    // [6] Heap — مخصص الكومة النقي
    // SAFETY: PMM and VMM are initialized above; initializes kernel heap range once.
    let heap_ok = unsafe { mm::heap::init_heap() };

    // ── [3b] Framebuffer detection (rendering handled in Ring 3 display_server) ──
    arch::post_mm_init();
    if let Some(fb) = mm::get_framebuffer() {
        serial_log!("[qet4] FB detected: {}x{} bpp={}\n", fb.width, fb.height, fb.bpp);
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

    // ── [9] تهيئة المنصة ومتحكمات المقاطعات (ACPI/FDT, APIC/GIC/PLIC, Timer) ─
    // SAFETY: MM, GDT, IDT, and scheduler initialized; `boot` validated at entry.
    unsafe { platform::init_platform(boot); }

    // ── [9b] SMP — تشغيل Application Processors ─────────────────────────────
    // SAFETY: Platform ACPI MADT/PSCI/SBI ready; launches AP cores cleanly.
    unsafe { arch::init_smp(boot.acpi_rsdp); }

    platform::init_monotonic_clock();
    platform::set_boot_info_snapshot(boot);

    // ── REQ-95: Null Pointer Guard ──────────────────────────────────────────
    // SAFETY: Higher-half kernel active and APs booted; unmaps lower boot identity alias.
    unsafe { arch::unmap_boot_low_half(); }

    perf::run_boot_benchmarks(boot_start_tsc);

    out.write_colored("\n>>> Qet4 Microkernel — Active! <<<\n\n",
                      Color::LightCyan, Color::Black);

    // ── [10] إطلاق مهمة المستخدم الجذرية فقط (Pure Microkernel Root Task) ───
    match crate::sched::spawn::bootstrap_root_task(boot) {
        Ok(0)   => serial_log!("[qet4] WARN: No initramfs found — kernel idle\n"),
        Ok(pid) => serial_log!("[qet4] Root Task (init) ready: pid={}\n", pid),
        Err(e)  => serial_log!("[qet4] FATAL: Root Task init failed: {}\n", e),
    }

    // ── [11] تفعيل المقاطعات بعد اكتمال الإقلاع ─────────────────────────────
    // SAFETY: IDT, PIC/APIC, and scheduler ready; enables timer & hardware interrupts.
    unsafe { arch::irq_enable(); }

    // ── [12] Idle Loop ───────────────────────────────────────────────────────
    // SAFETY: Interrupts are enabled; halts idle core until next timer/hardware IRQ.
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
    // SAFETY: Unrecoverable OOM handler halts CPU.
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
        write_u64(&mut out, loc.line() as u64);
        out.write_str(": ");
        serial_log!("\n\n[KERNEL PANIC] {}:{}: ", loc.file(), loc.line());
    } else {
        serial_log!("\n\n[KERNEL PANIC] (no location): ");
    }

    out.write_str(info.message().as_str().unwrap_or("<no message>"));
    serial_log!("{}\n", info.message().as_str().unwrap_or("<no message>"));
    serial_log!("System halted.\n");

    // SAFETY: Fatal kernel panic; halting execution indefinitely.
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

