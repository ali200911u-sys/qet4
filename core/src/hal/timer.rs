// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # hal/timer.rs — واجهة تجريد المؤقت (Phase 35-A)
///
/// تفصل النواة عن نوع المؤقت العتادي:
/// - `ApicTimer`: المؤقت الحديث (Phase 35-B — مُفعَّل)
/// - `PitTimer`: PIT 8254 (للأجهزة القديمة أو الـ fallback)
///
/// الكرنل يتكلم فقط مع `TimerHal` — لا يعرف نوع المؤقت.

/// واجهة تجريد المؤقت العتادي
pub trait TimerHal {
    /// تهيئة المؤقت بتردد معيّن بالهرتز
    ///
    /// # Safety: يعدّل سجلات عتادية مباشرة
    unsafe fn init(freq_hz: u32);

    /// قراءة عداد ticks منذ الإقلاع (monotonic)
    fn ticks() -> u64;

    /// اسم المؤقت (للـ serial log)
    fn name() -> &'static str;
}

// ── APIC Timer (المفعّل في Phase 35-B) ──────────────────────────────

/// مُنفِّذ TimerHal لـ APIC Timer (Local APIC)
pub struct ApicTimer;

impl TimerHal for ApicTimer {
    unsafe fn init(freq_hz: u32) {
        // APIC Timer مُهيَّأ بالفعل عبر calibrate_apic_timer_ticks()
        // يمكن إعادة البرمجة بـ freq_hz مختلف هنا مستقبلاً
        let _ = freq_hz; // حالياً: 1kHz ثابت من init_apic_timer()
        crate::arch::x86_64::apic::init_apic_timer();
    }

    fn ticks() -> u64 {
        // نستخدم TICK_COUNT من sched — يُحدَّث كل timer IRQ
        crate::sched::tick_count()
    }

    fn name() -> &'static str { "APIC Timer (Local APIC, 1kHz)" }
}

// ── PIT Timer (fallback للأجهزة القديمة) ────────────────────────────

/// مُنفِّذ TimerHal لـ PIT 8254 (8086-era)
pub struct PitTimer;

impl TimerHal for PitTimer {
    unsafe fn init(freq_hz: u32) {
        let divisor = (1_193_182u32 / freq_hz.max(1)) as u16;
        use crate::arch::x86_64::io::outb;
        outb(0x43, 0x36); // Channel 0, lobyte/hibyte, Mode 3
        outb(0x40, (divisor & 0xFF) as u8);
        outb(0x40, (divisor >> 8) as u8);
    }

    fn ticks() -> u64 {
        crate::sched::tick_count()
    }

    fn name() -> &'static str { "PIT 8254 (Legacy)" }
}

// ── نوع المؤقت النشط (compile-time selection) ───────────────────────

/// المؤقت النشط حالياً — APIC Timer (Phase 35-B)
pub type ActiveTimer = ApicTimer;

