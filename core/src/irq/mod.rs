// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # kernel/irq/mod.rs — جدول توجيه مقاطعات العتاد
///
/// Phase 35-A (دمج حقيقي): يستخدم `qet4_irq::IrqTable` المثبتة رياضياً
/// مُغلَّفة داخل `qet4_sync::SpinlockIrq` — صفر `static mut`.
///
/// عند حدوث IRQ n:
///   1. LAPIC EOI (Phase 35-B)
///   2. table.on_interrupt(n) → mask + إعادة IrqFired
///   3. wake_task(slot) + notifications |= signal_bit (Phase 35-C)

use qet4_irq::{IrqTable, IrqFired};
use qet4_sync::SpinlockIrq;
use core::sync::atomic::{AtomicBool, Ordering};

pub use qet4_irq::table::MAX_IRQS;

// ── الجدول النقي مُغلَّف بقفل IRQ-safe ──────────────────────────────

pub(crate) static IRQ_TABLE: SpinlockIrq<IrqTable> = SpinlockIrq::new(IrqTable::empty());

/// هل الجدول جاهز؟
static IRQ_TABLE_READY: AtomicBool = AtomicBool::new(false);

/// تهيئة — يُستدعى مرة واحدة من kernel_main بعد sched::init
pub fn init() {
    IRQ_TABLE_READY.store(true, Ordering::Release);
}

// ── helpers للـ mask/unmask عتادياً (Phase 35-B: I/O APIC) ──────────

#[inline]
unsafe fn arch_mask_irq(irq: u8) {
    crate::arch::x86_64::ioapic::mask_irq(irq);
}

#[inline]
unsafe fn arch_unmask_irq(irq: u8) {
    crate::arch::x86_64::ioapic::unmask_irq(irq);
}

// ── API العام ────────────────────────────────────────────────────────

/// تسجيل عملية لاستقبال إشعار عند IRQ n
///
/// IRQ 0 (Timer) محمي — `qet4_irq::IrqTable::register` ترفضه بـ `TimerProtected`
/// يُعيد: 0 نجاح | u64::MAX خطأ
pub unsafe fn register_listener(irq: u8, slot: usize, signal_bit: u64) -> u64 {
    let mut table = IRQ_TABLE.lock();
    match table.register(irq as usize, slot, signal_bit) {
        Ok(()) => {
            // unmask في I/O APIC بعد التسجيل
            arch_unmask_irq(irq);
            0
        }
        Err(_) => u64::MAX,
    }
}

/// إلغاء تسجيل كل مقاطعات عملية — يُستدعى عند موتها
pub unsafe fn unregister_slot(slot: usize) {
    let result = {
        let mut table = IRQ_TABLE.lock();
        table.unregister_slot(slot)
    };
    // mask عتادي لكل IRQ أُزيل (بعد تحرير القفل)
    for &irq in result.affected() {
        arch_mask_irq(irq);
    }
}

/// تأكيد معالجة IRQ n (SYS_IRQ_ACK) — unmask
pub unsafe fn ack_irq(irq: u8) -> u64 {
    let mut table = IRQ_TABLE.lock();
    match table.ack(irq as usize) {
        Ok(()) => {
            arch_unmask_irq(irq);
            0
        }
        Err(_) => u64::MAX,
    }
}

/// معالجة IRQ n — يُستدعى من IRQ handler في idt.rs
///
/// Phase 35-C: يوقظ المهمة المُعلَّقة فوراً عبر wake_task
/// Phase 36-خطوة 3: Interactive Boost لـ IRQ1 (keyboard) و IRQ12 (mouse)
pub unsafe fn dispatch_irq(irq: u8) {
    // LAPIC EOI أولاً — إلزامي
    crate::arch::x86_64::apic::send_eoi();

    // استشارة الجدول النقي
    let fired: IrqFired = {
        let mut table = IRQ_TABLE.lock();
        match table.on_interrupt(irq as usize) {
            Ok(f)  => f,
            Err(_) => return, // لا مستمع → تجاهل
        }
    }; // القفل يُحرَر هنا

    // mask عتادي (IrqTable حجبت منطقياً، نحجب عتادياً)
    arch_mask_irq(irq);

    // ── Phase 36: Interactive Boost ──────────────────────────────────
    // IRQ1 = Keyboard | IRQ12 = PS/2 Mouse → تفاعل بشري مباشر
    let is_interactive = irq == 1 || irq == 12;

    // إيقاظ المهمة (Phase 35-C) + Boost إن كانت مقاطعة إدخالية
    let tasks = crate::sched::tasks_ptr();
    if let Some(ref mut task) = (*tasks)[fired.slot] {
        task.notifications.fetch_or(fired.signal_bit, Ordering::Release);
        if task.state == crate::sched::task::TaskState::Blocked
            && (task.wait_mask & fired.signal_bit) != 0
        {
            // P118-fix: استخدام wake_task() بدل التعديل المباشر لـ task.state.
            // wake_task() تُرسل broadcast_reschedule() IPI لجميع APs الخاملة (hlt).
            // بدونه: APs تبقى نائمة حتى tick التالي (10ms) → كمون هائل لمشغلات Ring3.
            task.state = crate::sched::task::TaskState::Ready; // الحالة أولاً
            // IPI للأنوية الخاملة
            if crate::arch::x86_64::smp::online_count() > 0 {
                crate::arch::x86_64::apic::broadcast_reschedule();
            }
        }
        // Interactive Boost: أولوية 1 (أعلى تفاعلي) مؤقتاً
        if is_interactive {
            crate::sched::boost_task_priority(fired.slot);
        }
    }
}
