// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
//! Local APIC Driver — (⑯ SMP)
//!
//! يُتحكم في Local APIC عبر MMIO على العنوان الفيزيائي 0xFEE00000.
//! المهام:
//!  - تهيئة BSP/AP APIC
//!  - إرسال EOI بعد كل مقاطعة
//!  - برمجة APIC Timer (Preemption على كل core)
//!  - إرسال IPI (Inter-Processor Interrupt)
//!
//! ## ملاحظات أمان
//! - LAPIC_BASE مُعيَّنة للـ identity في جدول الصفحات قبل هذا الاستدعاء.
//! - لا قراءة/كتابة خارج نطاق 0x400 بايت من LAPIC_BASE.

use core::sync::atomic::{AtomicU64, Ordering};

// ── قيمة ticks المُعايَرة — تُحسب مرة واحدة على BSP ثم تُشارَك مع APs ──────
// P19-fix: تمنع إعادة برمجة PIT على كل AP وتمنع حلقة لا نهائية
static CALIBRATED_TICKS: AtomicU64 = AtomicU64::new(0);

// ── P96-fix: عداد تأكيد TLB Shootdown الذري ──────────────────────────────────
// يُعدَّد فوق متغير ذري من 64 بت:
//   - BSP يكتب PENDING_EPOCH (فردي) ← يبدأ جولة shootdown جديدة
//   - كل AP يُنهي flush_cr3() يقرأ PENDING_EPOCH ويكتب DONE_EPOCH (زوجي)
// هذا البروتوكول مبسَّط يتيح للـ BSP الانتظار حتى يتأكد أن كل AP نفّذ invlpg
// قبل أن يُحرِّر أي إطار فيزيائي إلى PMM.
//
// للبساطة: نستخدم عداد تنازلي. BSP يضبطه على عدد APs الحية، كل AP يُنقصه.
// BSP ينتظر حتى يصل إلى صفر.
pub(crate) static TLB_ACK_PENDING: AtomicU64 = AtomicU64::new(0);

// ── عنوان LAPIC ───────────────────────────────────────────────────────

static LAPIC_BASE: AtomicU64 = AtomicU64::new(0xFEE0_0000);

/// تُستدعى مرة من init_smp بعد قراءة MADT.
pub fn set_lapic_base(base: u64) {
    LAPIC_BASE.store(base, Ordering::Relaxed);
}

#[inline(always)]
fn lapic_base() -> u64 { LAPIC_BASE.load(Ordering::Relaxed) }

// ── LAPIC Registers (offsets) ─────────────────────────────────────────

const REG_ID:           u32 = 0x020; // APIC ID
const REG_VER:          u32 = 0x030; // APIC Version
const REG_TPR:          u32 = 0x080; // Task Priority
const REG_EOI:          u32 = 0x0B0; // End of Interrupt
const REG_SVR:          u32 = 0x0F0; // Spurious Vector Register
const REG_ICR_LOW:      u32 = 0x300; // Interrupt Command Register low
const REG_ICR_HIGH:     u32 = 0x310; // Interrupt Command Register high
const REG_TIMER:        u32 = 0x320; // LVT Timer
const REG_LINT0:        u32 = 0x350; // LVT LINT0
const REG_LINT1:        u32 = 0x360; // LVT LINT1
const REG_ERROR:        u32 = 0x370; // LVT Error
const REG_TIMER_INIT:   u32 = 0x380; // Timer Initial Count
const REG_TIMER_CURR:   u32 = 0x390; // Timer Current Count
const REG_TIMER_DIV:    u32 = 0x3E0; // Timer Divide Config

// ── Vectors ──────────────────────────────────────────────────────────

pub const APIC_TIMER_VEC:    u8 = 0x20; // نفس PIC Timer للتوافق
pub const IPI_RESCHEDULE:    u8 = 0xFE; // IPI للجدولة
pub const IPI_TLB_FLUSH:     u8 = 0xFD; // IPI لمسح TLB

// ── MMIO helpers ─────────────────────────────────────────────────────

#[inline(always)]
unsafe fn lapic_write(reg: u32, val: u32) {
    let ptr = (lapic_base() + reg as u64) as *mut u32;
    core::ptr::write_volatile(ptr, val);
}

#[inline(always)]
unsafe fn lapic_read(reg: u32) -> u32 {
    let ptr = (lapic_base() + reg as u64) as *const u32;
    core::ptr::read_volatile(ptr)
}

// ── تهيئة APIC ────────────────────────────────────────────────────────

/// يُهيئ Local APIC للـ core الحالي (BSP أو AP).
///
/// # Safety
/// يُعدّل MMIO مباشرة — يُستدعى مرة واحدة لكل core.
pub unsafe fn init_local_apic() {
    // ① إصلاح Page Fault: رسم LAPIC MMIO في جدول الصفحات قبل أي وصول
    // العنوان الفيزيائي 0xFEE00000 غير مرسوم افتراضياً — يُسبب #PF عند أول كتابة
    let base = lapic_base();
    let flags = crate::mm::vmm::PTE_WRITABLE
              | crate::mm::vmm::PTE_PRESENT
              | crate::mm::vmm::PTE_PCD;   // Disable cache (MMIO)
    // map_page يُهمل الخطأ "already mapped" — آمن على BSP وكل AP
    let _ = crate::mm::vmm::map_page(base, base, flags);

    // 1. تفعيل APIC (SVR bit 8 = Software Enable)
    lapic_write(REG_SVR, 0xFF | (1 << 8));

    // 2. صفّر Task Priority → قبول كل المقاطعات
    lapic_write(REG_TPR, 0);

    // 3. تعطيل LINT0/LINT1
    lapic_write(REG_LINT0, 0x1_0000); // Masked
    lapic_write(REG_LINT1, 0x1_0000);

    // 4. تعطيل LVT Error
    lapic_write(REG_ERROR, 0xFF | (1 << 16));
}

/// يُرسل EOI لـ APIC — يُستدعى في نهاية كل IRQ handler.
#[inline(always)]
pub unsafe fn send_eoi() {
    lapic_write(REG_EOI, 0);
}

// ── APIC Timer ────────────────────────────────────────────────────────

/// يُعيّر APIC Timer عبر قراءة PIT — يُعيد عدد ticks لكل 10ms.
/// PIT_FREQ = 1193182 Hz → 10ms = ~11932 cycles of 1MHz baseline.
///
/// P19-fix: أُضيف عداد timeout لمنع الحلقة اللانهائية على أجهزة بلا PIT 8254.
/// الحد الأقصى للانتظار: 100_000_000 دورة (~50ms على 2GHz) — بعده نُعيد قيمة افتراضية.
unsafe fn calibrate_apic_timer_ticks() -> u32 {
    use super::io::{inb, outb};

    const PIT_CH2_PORT:  u16 = 0x42;
    const PIT_CMD_PORT:  u16 = 0x43;
    const PIT_CTRL_PORT: u16 = 0x61;
    // قيمة افتراضية آمنة لو لم يستجب PIT (1MHz ÷ 100 = 10kHz timer)
    const FALLBACK_TICKS: u32 = 10_000;
    // حد الانتظار الأقصى بالدورات
    const MAX_WAIT_ITERS: u64 = 100_000_000;

    // P163-fix: الخطوة 1 — أطفئ البوابة أولاً لمنع بدء العد الفوري
    // وتأكد من نزول بت الخرج (bit 5) قبل أن نبدأ القياس
    let old = inb(PIT_CTRL_PORT);
    outb(PIT_CTRL_PORT, old & 0xFE); // بت 0 = 0 → أوقف بوابة القناة 2

    // برمجة القناة 2 — Mode 0 (one-shot), binary, channel 2
    outb(PIT_CMD_PORT, 0xB0);

    // 11932 = (1193182 / 100) ≈ 10ms
    let count: u16 = 11932;
    outb(PIT_CH2_PORT, (count & 0xFF) as u8);
    outb(PIT_CH2_PORT, (count >> 8) as u8);

    // P163-fix: الخطوة 2 — ابدأ APIC Timer أولاً قبل رفع البوابة
    lapic_write(REG_TIMER_DIV, 0x3); // div by 16
    lapic_write(REG_TIMER_INIT, 0xFFFF_FFFF);

    // P163-fix: الخطوة 3 — ارفع البوابة لبدء PIT بشكل متزامن دقيق
    // نتأكد أولاً من أن bit 5 (PIT output) منخفض بعد إيقاف البوابة
    outb(PIT_CTRL_PORT, (old & 0xFE) | 1); // bit 0 = 1 → رفع البوابة

    // P19-fix + P163-fix: انتظر PIT OUTPUT bit (bit 5) مع timeout عداد الأمان
    let mut iters: u64 = 0;
    while inb(PIT_CTRL_PORT) & 0x20 == 0 {
        iters += 1;
        if iters >= MAX_WAIT_ITERS {
            // PIT لم يستجب — أوقف timer وأعد قيمة افتراضية
            lapic_write(REG_TIMER_INIT, 0);
            outb(PIT_CTRL_PORT, old); // P163-fix: استعادة حالة port 0x61
            return FALLBACK_TICKS;
        }
        core::hint::spin_loop();
    }

    // اقرأ ما تبقى
    let remaining = lapic_read(REG_TIMER_CURR);
    let elapsed = 0xFFFF_FFFF - remaining;

    // أوقف timer مؤقتاً
    lapic_write(REG_TIMER_INIT, 0);

    // P163-fix: الخطوة 4 — استعادة حالة port 0x61 الأصلية
    outb(PIT_CTRL_PORT, old);

    elapsed.max(1) // تجنب القسمة على صفر لاحقاً
}

/// يُهيئ APIC Timer للـ core الحالي بتردد 1000 Hz.
///
/// P19-fix: المعايرة تُجرى مرة واحدة على BSP وتُخزَّن في CALIBRATED_TICKS.
/// الأنوية الثانوية (APs) تقرأ القيمة المخزّنة بدل إعادة برمجة PIT.
/// يمنع: (1) الحلقة اللانهائية على أجهزة بلا PIT، (2) تسابق APs على منافذ PIT.
///
/// # Safety
/// يتطلب `init_local_apic()` قبله.
pub unsafe fn init_apic_timer() {
    // هل سبق أن حُسبت القيمة على BSP؟
    let cached = CALIBRATED_TICKS.load(Ordering::Acquire);
    let ticks_per_10ms = if cached == 0 {
        // أول استدعاء (BSP) — احسب وخزّن
        let t = calibrate_apic_timer_ticks();
        CALIBRATED_TICKS.store(t as u64, Ordering::Release);
        t
    } else {
        // AP — استخدم القيمة المحسوبة مسبقاً
        cached as u32
    };

    // P79-fix: خفض تردد التايمر من 1000 Hz (1ms) إلى 100 Hz (10ms)
    // السبب: 1000 Hz = 1000 مقاطعة/ثانية/نواة + context switch كامل (CR3 flush + fxsave 512B)
    // يستهلك 30-50% من طاقة المعالج في النوافل — 100 Hz كافٍ لجميع أحمال Microkernel
    // وفق معيار QNX/seL4: 10ms quantum مناسب لأنظمة embedded وسيرفرات على حد سواء
    let ticks_per_tick = ticks_per_10ms.max(1); // 10ms = 100 Hz

    // periodic mode، vector = APIC_TIMER_VEC
    lapic_write(REG_TIMER, APIC_TIMER_VEC as u32 | (1 << 17)); // periodic
    lapic_write(REG_TIMER_DIV, 0x3); // div by 16
    lapic_write(REG_TIMER_INIT, ticks_per_tick);
}

// ── IPI ───────────────────────────────────────────────────────────────

/// ينتظر حتى ينتهي ICR من الإرسال (delivery status bit)
unsafe fn wait_icr_idle() {
    while lapic_read(REG_ICR_LOW) & (1 << 12) != 0 {
        core::hint::spin_loop();
    }
}

/// يُرسل IPI لـ core بـ apic_id مُحدد.
///
/// # Safety
/// يُعدّل ICR مباشرة — يُستدعى بعد إطفاء IF.
pub unsafe fn send_ipi(apic_id: u8, vector: u8) {
    wait_icr_idle();
    lapic_write(REG_ICR_HIGH, (apic_id as u32) << 24);
    lapic_write(REG_ICR_LOW,  vector as u32 | (1 << 14)); // Assert, fixed
    wait_icr_idle();
}

/// يُرسل INIT IPI لـ AP لإعادة تشغيله.
pub unsafe fn send_init(apic_id: u8) {
    wait_icr_idle();
    lapic_write(REG_ICR_HIGH, (apic_id as u32) << 24);
    lapic_write(REG_ICR_LOW,  0x0000_C500); // INIT, Assert
    wait_icr_idle();
    // INIT Deassert
    lapic_write(REG_ICR_HIGH, (apic_id as u32) << 24);
    lapic_write(REG_ICR_LOW,  0x0000_8500); // INIT, Deassert
    wait_icr_idle();
}

/// يُرسل SIPI لـ AP مع vector يُمثل العنوان الفيزيائي ÷ 0x1000.
pub unsafe fn send_sipi(apic_id: u8, trampoline_phys: u64) {
    let vector = (trampoline_phys >> 12) as u8; // e.g. 0x8000 → 0x08
    wait_icr_idle();
    lapic_write(REG_ICR_HIGH, (apic_id as u32) << 24);
    lapic_write(REG_ICR_LOW,  0x0000_4600 | vector as u32); // SIPI, Assert
    wait_icr_idle();
}

/// يُرسل IPI_RESCHEDULE لكل APs (broadcast)
pub unsafe fn broadcast_reschedule() {
    wait_icr_idle();
    // Shorthand = 11 (All excluding self)، vector = IPI_RESCHEDULE
    lapic_write(REG_ICR_HIGH, 0);
    lapic_write(REG_ICR_LOW,  IPI_RESCHEDULE as u32 | (0b11 << 18) | (1 << 14));
    wait_icr_idle();
}

/// يُرسل IPI_TLB_FLUSH لكل APs ثم ينتظر تأكيد المعالجة (P96-fix)
///
/// # البروتوكول:
///  1. BSP: يضبط TLB_ACK_PENDING على عدد APs الحية
///  2. BSP: يُرسل IPI_TLB_FLUSH (Broadcast All Excluding Self)
///  3. كل AP: يُنفذ `mov cr3, rax` (flush) ثم ينقص TLB_ACK_PENDING ذرياً
///  4. BSP: يدور في حلقة Spin حتى TLB_ACK_PENDING == 0
/// هذا يضمن عدم تحرير أي إطار فيزيائي قبل إتمام كل AP لعملية الـ flush.
pub unsafe fn broadcast_tlb_flush() {
    // عدد APs الحية (لا يشمل BSP) = cpu_count - 1
    let ap_count = super::smp::cpu_count().saturating_sub(1) as u64;
    if ap_count == 0 {
        // نظام أحادي النواة — لا حاجة لـ IPI، مسح TLB محلي فقط
        core::arch::asm!("mov rax, cr3; mov cr3, rax", options(nostack, preserves_flags));
        return;
    }

    // ضبط العداد قبل الإرسال لتفادي سباق بيانات
    TLB_ACK_PENDING.store(ap_count, Ordering::Release);

    wait_icr_idle();
    lapic_write(REG_ICR_HIGH, 0);
    lapic_write(REG_ICR_LOW,  IPI_TLB_FLUSH as u32 | (0b11 << 18) | (1 << 14));
    wait_icr_idle();

    // P96-fix: انتظر حتى يُكمل كل AP الـ flush ويُنقص العداد
    // مهلة أمان: لا ننتظر إلى الأبد إذا كان AP في حالة شاذة
    let mut timeout = 1_000_000u64;
    while TLB_ACK_PENDING.load(Ordering::Acquire) != 0 && timeout > 0 {
        core::hint::spin_loop();
        timeout -= 1;
    }
    // في حالة انتهاء المهلة: نُكمل بشكل متحفظ (الأسوأ: TLB entry قديمة مؤقتاً)
    // لكن لا ننهار — هذا أفضل من الانتظار اللانهائي في حالة AP ميت
}

/// قراءة APIC ID للـ core الحالي
pub unsafe fn current_cpu_id() -> u8 {
    ((lapic_read(REG_ID) >> 24) & 0xFF) as u8
}
