// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! I/O APIC Driver — Phase 35-B
//!
//! يستبدل PIC 8259 كمتحكم بمقاطعات الأجهزة.
//! يقرأ عنوان I/O APIC من MADT (ACPI) ثم يبرمج Redirection Table.
//!
//! ## خريطة Vectors:
//! - IRQ0  (Timer)   → Vector 0x20  [محجوز للنواة - APIC Timer]
//! - IRQ1  (Keyboard)→ Vector 0x21
//! - IRQ2-15         → Vectors 0x22-0x2F
//!
//! ## Safety:
//! - كل الوصول MMIO — يتطلب identity mapping للعنوان
//! - يُستدعى بعد LAPIC init وقبل sti

use core::sync::atomic::{AtomicU64, Ordering};
use crate::sync::SpinlockIrq;

/// عنوان I/O APIC الافتراضي (Intel spec)
const IOAPIC_DEFAULT_BASE: u64 = 0xFEC0_0000;

/// عنوان MMIO لـ I/O APIC (يُحدَّث من MADT)
static IOAPIC_BASE: AtomicU64 = AtomicU64::new(IOAPIC_DEFAULT_BASE);

/// P39-fix: قفل يحمي الزوج IOREGSEL/IOWIN من السباق في SMP
/// بدونه: نواة A تكتب IOREGSEL، نواة B تكتب IOREGSEL فوقها، نواة A تكتب IOWIN على register خاطئ
static IOAPIC_LOCK: SpinlockIrq<()> = SpinlockIrq::new(());

/// أعلى vector للـ IRQs في Redirection Table
pub const IOAPIC_IRQS: u8 = 24;

/// بداية vectors الـ IRQ في IDT
pub const IRQ_VECTOR_BASE: u8 = 0x20;

// ── IOREGSEL / IOWIN offsets ─────────────────────────────────────────

const IOREGSEL: u32 = 0x00; // Index register (write)
const IOWIN:    u32 = 0x10; // Data window (read/write)

// ── I/O APIC Registers ───────────────────────────────────────────────

const IOAPICVER: u32 = 0x01; // Version register
const IOREDTBL:  u32 = 0x10; // Redirection Table (0x10..0x3F، 2 u32 لكل IRQ)

// ── Redirection Entry Flags ───────────────────────────────────────────

/// Delivery Mode: Fixed
const DELIV_FIXED:    u64 = 0 << 8;
/// Destination Mode: Physical (APIC ID)
const DEST_PHYSICAL:  u64 = 0 << 11;
/// Polarity: Active High
const POL_ACTIVE_HI:  u64 = 0 << 13;
/// Trigger Mode: Edge
const TRIG_EDGE:      u64 = 0 << 15;
/// Mask bit (bit 16) = 1 → masked
const MASKED:         u64 = 1 << 16;

// ── MMIO helpers ─────────────────────────────────────────────────────

#[inline(always)]
unsafe fn ioapic_read(reg: u32) -> u32 {
    // P39-fix: القفل يضمن atomicity للزوج IOREGSEL→IOWIN في SMP
    let _guard = IOAPIC_LOCK.lock();
    let base = IOAPIC_BASE.load(Ordering::Relaxed) as usize;
    let sel = (base + IOREGSEL as usize) as *mut u32;
    let win = (base + IOWIN    as usize) as *mut u32;
    core::ptr::write_volatile(sel, reg);
    core::ptr::read_volatile(win)
    // _guard مُحرَّر هنا — المقاطعات تُعاد تلقائياً
}

/// P78-fix: عملية Read-Modify-Write ذرية تحت قفل موحد
///
/// ioapic_read + ioapic_write كل منهما يأخذ القفل ويحرره بشكل مستقل، مما يفتح
/// نافذة سباق بين القراءة والكتابة في نظام SMP. هذه الدالة تحتفظ بالقفل طوال
/// العملية الثلاثية (Read → Modify → Write) لضمان الذرية الكاملة.
#[inline(always)]
unsafe fn ioapic_rmw(reg: u32, f: impl Fn(u32) -> u32) {
    // حيازة القفل مرة واحدة لكل الـ RMW
    let _guard = IOAPIC_LOCK.lock();
    let base = IOAPIC_BASE.load(Ordering::Relaxed) as usize;
    let sel = (base + IOREGSEL as usize) as *mut u32;
    let win = (base + IOWIN    as usize) as *mut u32;
    // Read
    core::ptr::write_volatile(sel, reg);
    let old = core::ptr::read_volatile(win);
    // Modify (بدون تحرير القفل)
    let new = f(old);
    // Write
    core::ptr::write_volatile(sel, reg);
    core::ptr::write_volatile(win, new);
    // _guard مُحرَّر هنا — ذرية كاملة
}

/// كتابة Redirection Table Entry (64-bit = خانتان 32-bit)
///
/// P216-fix: دمج الكتابة كلها تحت قفل واحد — منع Split-View في SMP
/// البروتوكول الصحيح (Intel I/O APIC Spec §3.2.4):
///   1. اكتب lo_reg أولاً مع Mask bit مضبوط (تأمين الخط)
///   2. اكتب hi_reg (تعيين الوجهة)
///   3. اكتب lo_reg النهائي (رفع الوجهة + خيارات delivery)
/// بدون هذا: نافذة بين كتابة hi_reg وlo_reg → I/O APIC يرى entry جزئية → Spurious IRQ
unsafe fn write_redir(irq: u8, entry: u64) {
    let lo_reg = IOREDTBL + (irq as u32) * 2;
    let hi_reg = lo_reg + 1;

    // P216-fix: قفل واحد يغطي التسلسل كله (mask_lo → hi → lo_final)
    let _guard = IOAPIC_LOCK.lock();
    let base = IOAPIC_BASE.load(Ordering::Relaxed) as usize;
    let sel = (base + IOREGSEL as usize) as *mut u32;
    let win = (base + IOWIN    as usize) as *mut u32;

    // الخطوة 1: كتابة lo مع Mask مضبوط أولاً → تأمين خط المقاطعة
    core::ptr::write_volatile(sel, lo_reg);
    core::ptr::write_volatile(win, (entry as u32) | (MASKED as u32));

    // الخطوة 2: كتابة hi (عنوان الوجهة APIC ID)
    core::ptr::write_volatile(sel, hi_reg);
    core::ptr::write_volatile(win, (entry >> 32) as u32);

    // الخطوة 3: كتابة lo النهائية (تُثبّت delivery + vector + polarity)
    core::ptr::write_volatile(sel, lo_reg);
    core::ptr::write_volatile(win, entry as u32);
    // _guard مُحرَّر هنا — entry مكتوبة ذرياً
}

// ── Public API ────────────────────────────────────────────────────────

/// تعيين عنوان I/O APIC من MADT
pub fn set_ioapic_base(base: u64) {
    IOAPIC_BASE.store(base, Ordering::Relaxed);
}

/// تهيئة I/O APIC مع دعم Interrupt Source Overrides (Phase 37-B):
/// 1. P223-fix: حجب 8259 PIC صراحةً لمنع التداخل مع I/O APIC
/// 2. Identity-map الـ MMIO
/// 3. Mask كل دبابيس الـ APIC الفيزيائية (0..max_redir) — P115-fix
/// 4. تعيين vector = IRQ_VECTOR_BASE + pin لكل دبوس، dest = BSP الحقيقي — P116-fix
/// 5. تطبيق تحويلات ISA IRQ (MADT ISOs) على الدبابيس الصحيحة دون تكرار أو مسح
///
/// # Safety
/// يتطلب: LAPIC مُهيَّأ، VMM جاهز لـ map_page
pub unsafe fn init() {
    // P223-fix: حجب جميع مقاطعات 8259 PIC عتادياً قبل أي تهيئة لـ I/O APIC
    // السبب: خطوط ISA IRQ متصلة بكلا المتحكمَين (PIC و I/O APIC).
    // إذا بقي PIC نشطاً → يُولّد IRQs وهمية مزدوجة على نفس الخطوط → تجميد النظام.
    // Intel MP Spec §5: يجب حجب PIC بالكامل (0xFF) قبل الانتقال لـ APIC mode.
    super::io::outb(0x21, 0xFF); // Master PIC IMR — حجب كل IRQs (0-7)
    super::io::outb(0xA1, 0xFF); // Slave  PIC IMR — حجب كل IRQs (8-15)

    let base = IOAPIC_BASE.load(Ordering::Relaxed);

    // map MMIO page
    let flags = crate::mm::vmm::PTE_WRITABLE
              | crate::mm::vmm::PTE_PRESENT
              | crate::mm::vmm::PTE_PCD;
    let _ = crate::mm::vmm::map_page(base, base, flags);

    let ver = ioapic_read(IOAPICVER);
    let max_redir = ((ver >> 16) & 0xFF) as u8;

    // P116-fix: قراءة APIC ID الحقيقي لـ BSP ديناميكياً بدل الثابت DEST_BSP=0.
    // على خوادم AMD/Intel حديثة BSP قد يكون APIC ID = 2, 4, 32, ... وليس صفراً حتماً.
    // بدون هذا الإصلاح: كل المقاطعات العتادية تُرسل لـ APIC ID 0 غير الموجود → شلل تام.
    let bsp_apic_id = super::apic::current_cpu_id() as u64;
    let dest_field: u64 = bsp_apic_id << 56;

    let madt_guard = super::acpi::CACHED_MADT.lock();
    let madt_info = madt_guard.as_ref();

    // ═══════════════════════════════════════════════════════════════════
    // P115-fix: الخطوة 1 — حجب جميع الدبابيس الفيزيائية (0..=max_redir)
    //
    // المشكلة القديمة: الحلقة كانت تدور على أرقام ISA IRQ (0..15)، فتعيد كتابة
    // الدبوس 2 مرتين (IRQ0→GSI2 ثم IRQ2→GSI2) وتترك الدبوس 0 عائماً بلا برمجة.
    // الحل: نحجب الدبابيس الفيزيائية كلها أولاً بحلقة مستقلة (safe baseline).
    // ═══════════════════════════════════════════════════════════════════
    for pin in 0..=max_redir {
        // vector آمن مؤقت = IRQ_VECTOR_BASE + pin (سيُكتب فوقه في الخطوة 2 إن احتجنا)
        let safe_vector = IRQ_VECTOR_BASE + pin.min(IOAPIC_IRQS - 1);
        let masked_entry = MASKED | dest_field | DEST_PHYSICAL | POL_ACTIVE_HI
                         | TRIG_EDGE | DELIV_FIXED | (safe_vector as u64);
        write_redir(pin, masked_entry);
    }

    // ═══════════════════════════════════════════════════════════════════
    // P115-fix: الخطوة 2 — تطبيق تحويلات ISA IRQ على الدبابيس الصحيحة
    //
    // ندور على أرقام ISA IRQ (0..15 فقط)، نحوّل كل irq إلى GSI عبر MADT،
    // ونكتب في الدبوس الفيزيائي gsi مرة واحدة فقط.
    // يمنع الكتابة المزدوجة على نفس الدبوس (سحق إعدادات المؤقت).
    // ═══════════════════════════════════════════════════════════════════
    for irq in 0u8..16u8 {
        let (gsi, ov_flags) = if let Some(madt) = madt_info {
            madt.resolve_irq(irq)
        } else {
            (irq as u32, 0)
        };

        if gsi as u8 > max_redir { continue; } // خارج نطاق I/O APIC هذا

        // P162-fix: Vector يُحسب من ISA IRQ المنطقي (irq) لا من GSI الفيزيائي (gsi).
        // مثال: IRQ 0 → GSI 2 (ISO). الـ IDT يسجّل irq0_entry على Vector 0x20.
        // إذا برمجنا Redirection Entry للـ gsi=2 بـ Vector=(0x20+gsi=0x22)،
        // يستلم IDT المقاطعة ويستدعي dispatch_irq(2) → IRQ_TABLE[2] فارغ → تُسقط.
        // الصحيح: Vector=(0x20+irq=0x20) → يستدعي irq0_entry → IRQ_TABLE[0] = handler.
        let vector = IRQ_VECTOR_BASE + irq.min(IOAPIC_IRQS - 1);

        // قطبية: 0=default(active-high), 3=active-low
        let polarity = ov_flags & 0x3;
        let pol_flag: u64 = if polarity == 3 { 1 << 13 } else { POL_ACTIVE_HI };

        // trigger mode: 0=default(edge), 3=level
        let trigger = (ov_flags >> 2) & 0x3;
        let trig_flag: u64 = if trigger == 3 { 1 << 15 } else { TRIG_EDGE };

        // P116-fix: dest_field ديناميكي (BSP APIC ID الحقيقي) بدل DEST_BSP=0 الثابت
        let entry = MASKED | dest_field | DEST_PHYSICAL | pol_flag | trig_flag
                  | DELIV_FIXED | (vector as u64);
        write_redir(gsi as u8, entry);
    }
}

/// تفعيل IRQ معين في I/O APIC (clear Mask bit)
///
/// P78-fix (1): استخدام ioapic_rmw بدلاً من read+write منفصلَين
///   → يمنع سباق البيانات في SMP عند تعديل نفس السجل من نواتَين مختلفتَين
/// P78-fix (2): تحويل irq إلى GSI عبر MADT resolve_irq قبل حساب IOREDTBL
///   → يمنع تفعيل خط عتادي خاطئ على لوحات ACPI الحديثة (IRQ 9 ≠ GSI 9)
pub unsafe fn unmask_irq(irq: u8) {
    if irq as usize >= IOAPIC_IRQS as usize { return; }
    // P78-fix: تحويل ISA IRQ → GSI عبر MADT overrides
    let gsi = if let Some(madt) = super::acpi::CACHED_MADT.lock().as_ref() {
        madt.resolve_irq(irq).0 as u8
    } else {
        irq
    };
    if gsi as usize >= IOAPIC_IRQS as usize { return; }
    let lo_reg = IOREDTBL + (gsi as u32) * 2;
    // P78-fix: RMW ذري تحت قفل موحد
    ioapic_rmw(lo_reg, |lo| lo & !(MASKED as u32));
}

/// تعطيل IRQ معين في I/O APIC (set Mask bit)
///
/// P78-fix (1): استخدام ioapic_rmw لضمان ذرية RMW في SMP
/// P78-fix (2): تحويل irq إلى GSI الصحيح عبر MADT
pub unsafe fn mask_irq(irq: u8) {
    if irq as usize >= IOAPIC_IRQS as usize { return; }
    // P78-fix: تحويل ISA IRQ → GSI عبر MADT overrides
    let gsi = if let Some(madt) = super::acpi::CACHED_MADT.lock().as_ref() {
        madt.resolve_irq(irq).0 as u8
    } else {
        irq
    };
    if gsi as usize >= IOAPIC_IRQS as usize { return; }
    let lo_reg = IOREDTBL + (gsi as u32) * 2;
    // P78-fix: RMW ذري تحت قفل موحد
    ioapic_rmw(lo_reg, |lo| lo | MASKED as u32);
}

