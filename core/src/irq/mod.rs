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
pub mod direct;  // Req #8: Direct IRQ to Driver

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
pub(crate) unsafe fn arch_mask_irq(irq: u8) {
    // SAFETY: Caller ensures controller masking occurs safely during IRQ setup/dispatch/teardown.
    unsafe { crate::platform::mask_irq(irq); }
}

#[inline]
pub(crate) unsafe fn arch_unmask_irq(irq: u8) {
    // SAFETY: Caller ensures controller unmasking follows valid IRQ registration/ACK.
    unsafe { crate::platform::unmask_irq(irq); }
}

// ── API العام ────────────────────────────────────────────────────────

pub fn register_listener(irq: u8, slot: usize, signal_bit: u64) -> u64 {
    let mut table = IRQ_TABLE.lock();
    match table.register(irq as usize, slot, signal_bit) {
        Ok(()) => {
            // SAFETY: Validated listener registered for `irq`; enabling line at PIC/IOAPIC.
            unsafe { arch_unmask_irq(irq); }
            0
        }
        Err(_) => u64::MAX,
    }
}

pub fn unregister_slot(slot: usize) {
    let result = {
        let mut table = IRQ_TABLE.lock();
        table.unregister_slot(slot)
    };
    for &irq in result.affected() {
        // SAFETY: Dead owner slot detached; masking affected legacy IRQ line at controller.
        unsafe { arch_mask_irq(irq); }
    }
    crate::irq::direct::unregister_fast_irq_slot(slot);
}

pub fn ack_irq(irq: u8) -> u64 {
    let mut table = IRQ_TABLE.lock();
    match table.ack(irq as usize) {
        Ok(()) => {
            // SAFETY: Validated ACK from registered listener; re-enabling IRQ line.
            unsafe { arch_unmask_irq(irq); }
            0
        }
        Err(_) => u64::MAX,
    }
}

pub fn dispatch_irq(irq: u8) {
    {
        let b = &crate::irq::direct::FAST_IRQ_TABLE[irq as usize];
        let fast_active = b.active.load(Ordering::Acquire);
        let ws_id = b.waitset_id.load(Ordering::Acquire);
        if fast_active || ws_id != u16::MAX {
            // SAFETY: Executing in interrupt context (IF=0) for an active fast-IRQ or Waitset IRQ binding.
            unsafe {
                crate::platform::send_eoi();
                if !b.is_msi.load(Ordering::Relaxed) {
                    arch_mask_irq(irq);
                }
            }
            if fast_active {
                let slot = b.target_task_slot.load(Ordering::Relaxed);
                let bit  = b.notification_bit.load(Ordering::Relaxed);
                crate::sched::notify_and_wake(slot, bit);
            }
            if ws_id != u16::MAX {
                let key = b.waitset_key.load(Ordering::Relaxed);
                crate::ipc::waitset::notify_irq_event(ws_id as usize, key, irq);
            }
            return;
        }
    }

    // SAFETY: Executing in interrupt context (IF=0); masking level-triggered IRQ and sending EOI.
    unsafe {
        arch_mask_irq(irq);
        crate::platform::send_eoi();
    }

    let fired: IrqFired = {
        let mut table = IRQ_TABLE.lock();
        match table.on_interrupt(irq as usize) {
            Ok(f)  => f,
            Err(_) => return,
        }
    };

    let is_interactive = crate::platform::is_interactive_irq(irq);
    crate::sched::notify_legacy_irq(fired.slot, fired.signal_bit, is_interactive);
}
