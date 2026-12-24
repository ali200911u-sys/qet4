// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #9 — Calibrated Invariant TSC & High-Resolution Timer
///
/// ## المبدأ (Intel SDM Vol 3B §17.17)
/// حظر استخدام حلقات `pause` العشوائية للتوقيت.
/// معايرة TSC مقابل PIT 8254 (10ms) ثم استخدامه في جميع تأخيرات النواة.
///
/// ## الخطوات
/// 1. `calibrate_tsc()` — تُستدعى مرة واحدة عند الإقلاع قبل SMP init
/// 2. `udelay(us)` — تأخير بالميكروثانية (مضمون ≥ us)
/// 3. `mdelay(ms)` — تأخير بالمللي ثانية

use core::sync::atomic::{AtomicU64, Ordering};
use super::io::{inb, outb};

// ── TSC Frequency ────────────────────────────────────────────────────────────

/// تردد TSC بالكيلو هرتز — يُضبط مرة واحدة عند الإقلاع
static TSC_KHZ: AtomicU64 = AtomicU64::new(3_000_000); // 3GHz افتراضي (محافظ)

/// PIT 8254 — ثوابت معايرة TSC
const PIT_CHANNEL2: u16 = 0x42;
const PIT_COMMAND:  u16 = 0x43;
const PIT_CTRL_B:   u16 = 0x61; // Port 61h — Gate + Speaker
const PIT_FREQ:     u64 = 1_193_182; // تردد PIT الأساسي بالهرتز
const CALIB_MS:     u64 = 10;        // مدة المعايرة: 10ms
const CALIB_TICKS:  u64 = PIT_FREQ * CALIB_MS / 1000; // ~11931 نبضة

// ── calibrate_tsc ─────────────────────────────────────────────────────────

#[inline(always)]
unsafe fn read_tsc() -> u64 {
    let (lo, hi): (u32, u32);
    core::arch::asm!(
        "rdtsc",
        out("eax") lo,
        out("edx") hi,
        options(nomem, nostack, preserves_flags)
    );
    ((hi as u64) << 32) | (lo as u64)
}

/// معايرة تردد TSC مقابل PIT 8254 (Channel 2 — لا يؤثر على IRQ0)
///
/// يُستدعى مرة واحدة عند الإقلاع، قبل `smp::init()`.
/// النتيجة تُخزَّن في `TSC_KHZ` وتُستخدم من `udelay`/`mdelay`.
///
/// # Safety: IF يمكن أن يكون 0 أو 1 — PIT Channel 2 لا يُولّد IRQ
pub unsafe fn calibrate_tsc() {
    // ── إعداد PIT Channel 2 في وضع one-shot (Mode 0) ─────────────────
    // Channel 2, Lo/Hi byte, Mode 0 (Interrupt on Terminal Count), Binary
    outb(PIT_COMMAND, 0xB0);
    // كتابة عدد نبضات المعايرة (Lo ثم Hi)
    let ticks = CALIB_TICKS as u16;
    outb(PIT_CHANNEL2, (ticks & 0xFF) as u8);
    outb(PIT_CHANNEL2, (ticks >> 8) as u8);

    // ── تفعيل Gate Channel 2 (Bit 0 من Port 61h) ─────────────────────
    // Bit 0 = PIT Gate، Bit 1 = Speaker (نُبقيه كما هو)
    let ctrl = inb(PIT_CTRL_B);
    // أطفئ أولاً (Gate=0) ثم أشعل (Gate=1) لإعادة ضبط العداد
    outb(PIT_CTRL_B, ctrl & 0xFE);       // Gate=0 → reset
    outb(PIT_CTRL_B, (ctrl & 0xFE) | 1); // Gate=1 → بدء العد

    // ── قياس دورات TSC ───────────────────────────────────────────────
    let start = read_tsc();

    // انتظر حتى يصل Channel 2 إلى الصفر (OUT2 = Bit 5 من Port 61h يصبح 1)
    // OUT2 = 1 عند اكتمال العد (Mode 0)
    loop {
        let status = inb(PIT_CTRL_B);
        if status & 0x20 != 0 { break; } // OUT2 ارتفع → انتهى العد
        core::hint::spin_loop();
    }

    let end = read_tsc();

    // ── حساب التردد ───────────────────────────────────────────────────
    // delta_tsc = دورات TSC خلال CALIB_MS مللي ثانية
    let delta = end.wrapping_sub(start);
    let khz = delta / CALIB_MS; // delta / 10 = khz (10ms → kHz مباشرة)

    // تجنب قيمة صفر أو غير معقولة (< 100MHz أو > 10GHz)
    let safe_khz = if khz < 100_000 || khz > 10_000_000 {
        3_000_000 // fallback: 3GHz
    } else {
        khz
    };

    TSC_KHZ.store(safe_khz, Ordering::Release);

    // أطفئ Gate Channel 2 بعد المعايرة
    outb(PIT_CTRL_B, ctrl & 0xFE);

    crate::serial_log!(
        "[time] TSC calibrated: {} MHz (delta={} cycles / {}ms)\n",
        safe_khz / 1000, delta, CALIB_MS
    );
}

// ── udelay / mdelay ───────────────────────────────────────────────────────

/// تأخير حقيقي بالميكروثانية — مضمون ≥ `us`
#[inline(always)]
pub fn udelay(us: u64) {
    if us == 0 { return; }
    let khz = TSC_KHZ.load(Ordering::Relaxed);
    // cycles = us * khz / 1000  (khz = kHz = cycles/ms = cycles/1000us)
    let cycles = us.saturating_mul(khz) / 1_000;
    let start = unsafe { read_tsc() };
    let target = start.wrapping_add(cycles);
    loop {
        let now = unsafe { read_tsc() };
        if now.wrapping_sub(start) >= target.wrapping_sub(start) { break; }
        core::hint::spin_loop();
    }
}

/// تأخير حقيقي بالمللي ثانية — مضمون ≥ `ms`
#[inline(always)]
pub fn mdelay(ms: u64) {
    udelay(ms * 1_000);
}

/// قيمة تردد TSC المُعايَرة بالكيلو هرتز
pub fn tsc_khz() -> u64 {
    TSC_KHZ.load(Ordering::Relaxed)
}

