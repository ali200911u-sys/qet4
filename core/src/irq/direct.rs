// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #8 — Direct-to-Driver Asynchronous IRQ Endpoints & MSI-X
///
/// ## المبدأ
/// بدلاً من المسار القديم: IRQ → IRQ_TABLE.lock() → scan → signal_bit:
///   IRQ → `FastIrqBinding[vector]` → fetch_or(badge) ذرياً → wake_task مباشر
///
/// ## الميزة
/// - لا قفل في مسار المقاطعة الساخن
/// - يدعم MSI/MSI-X: الجهاز يكتب مباشرة لـ LAPIC بدون I/O APIC
/// - يدعم Legacy ISA IRQs عبر نفس الجدول

use core::sync::atomic::{AtomicBool, AtomicU16, AtomicU64, AtomicUsize, Ordering};
use crate::sched;
use crate::cap::{CapType, CAP_READ};

// ── FastIrqBinding ───────────────────────────────────────────────────────────

/// ربط سريع بين رقم الـ vector وعملية المشغل
#[repr(C)]
pub struct FastIrqBinding {
    /// هل هذا الربط نشط؟
    pub active:           AtomicBool,
    /// slot عملية المشغل
    pub target_task_slot: AtomicUsize,
    /// البت الذي يُشعل في `task.notifications`
    pub notification_bit: AtomicU64,
    /// هل MSI (true) أو Legacy IRQ (false)؟
    pub is_msi:           AtomicBool,
    /// معرف Waitset المرتبط بهذا المتجه (u16::MAX = غير مرتبط)
    pub waitset_id:       AtomicU16,
    /// المفتاح المعرّف من المستخدم عند حدوث المقاطعة في Waitset
    pub waitset_key:      AtomicU64,
}

impl FastIrqBinding {
    pub const fn empty() -> Self {
        FastIrqBinding {
            active:           AtomicBool::new(false),
            target_task_slot: AtomicUsize::new(usize::MAX),
            notification_bit: AtomicU64::new(0),
            is_msi:           AtomicBool::new(false),
            waitset_id:       AtomicU16::new(u16::MAX),
            waitset_key:      AtomicU64::new(0),
        }
    }
}

/// جدول الروابط السريعة — 256 vector (IDT كاملاً)
pub static FAST_IRQ_TABLE: [FastIrqBinding; 256] =
    [const { FastIrqBinding::empty() }; 256];

// ── معالج المقاطعة السريع ────────────────────────────────────────────────────

/// يُستدعى من معالج IDT عند وصول مقاطعة عتادية — O(1) بلا قفل
#[inline(always)]
pub fn handle_irq_fast(vector: u8) {
    let b = &FAST_IRQ_TABLE[vector as usize];
    let fast_active = b.active.load(Ordering::Relaxed);
    let ws_id = b.waitset_id.load(Ordering::Acquire);
    if !fast_active && ws_id == u16::MAX {
        return; // لا ربط — استمر بالمعالجة القديمة
    }

    // 1. EOI لمتحكم المقاطعات فوراً
    // SAFETY: Called from hardware IRQ context (IF=0) before unmask/wake.
    unsafe { crate::platform::send_eoi(); }

    // 2. حجب Legacy IRQ عتادياً (غير MSI فقط)
    if !b.is_msi.load(Ordering::Relaxed) {
        // SAFETY: Masking legacy IRQ line at interrupt controller until driver ACK.
        unsafe { crate::irq::arch_mask_irq(vector); }
    }

    // 3. إشعال البت ذرياً وإيقاظ المشغل O(1)
    if fast_active {
        let slot = b.target_task_slot.load(Ordering::Relaxed);
        let bit  = b.notification_bit.load(Ordering::Relaxed);
        sched::notify_and_wake(slot, bit);
    }

    // 4. إيقاظ Waitset المشترك في WAIT_KIND_IRQ (إن وُجد)
    if ws_id != u16::MAX {
        let key = b.waitset_key.load(Ordering::Relaxed);
        crate::ipc::waitset::notify_irq_event(ws_id as usize, key, vector);
    }
}

// ── SYS_IRQ_BIND_FAST ────────────────────────────────────────────────────────

/// sys_irq_bind_fast(irq_vector, notification_bit, is_msi) → 0 | u64::MAX
///
/// يربط مقاطعة بعملية المستدعي الحالية مباشرة عبر `FAST_IRQ_TABLE`.
///
/// # الصلاحيات
/// يتطلب `CapType::Irq` مع `CAP_READ` على هذا الـ vector تحديداً.
pub fn sys_irq_bind_fast(irq_vector: u64, notification_bit: u64, is_msi_raw: u64) -> u64 {
    if irq_vector > 255 { return u64::MAX; }
    let vector = irq_vector as u8;

    let caller_slot = sched::current_slot();
    // [NQ3] فحص الصلاحية على irq_vector تحديداً تحت SCHED_STATE
    if !sched::check_cap_target(caller_slot, CapType::Irq, irq_vector, CAP_READ) {
        return u64::MAX;
    }

    let b = &FAST_IRQ_TABLE[vector as usize];

    // [NQ3] منع استيلاء مشغل على مقاطعة محجوزة لمشغل آخر
    if b.active.load(Ordering::Acquire)
        && b.target_task_slot.load(Ordering::Relaxed) != caller_slot
    {
        return u64::MAX; // EBUSY
    }

    b.target_task_slot.store(caller_slot, Ordering::Relaxed);
    b.notification_bit.store(notification_bit, Ordering::Relaxed);
    b.is_msi.store(is_msi_raw != 0, Ordering::Relaxed);
    // Release: يضمن مرئية الحقول قبل تفعيل الربط
    b.active.store(true, Ordering::Release);

    crate::serial_log!(
        "[irq_bind_fast] vector={} slot={} bit=0x{:x} msi={}\n",
        vector, caller_slot, notification_bit, is_msi_raw != 0
    );
    0
}

// ── Waitset IRQ Binding (`SYS_WAITSET_CTL` with `WAIT_KIND_IRQ`) ────────────

pub(crate) fn attach_waitset_irq(vector: u8, owner_slot: usize, ws_id: usize, key: u64) -> Result<(), u64> {
    let b = &FAST_IRQ_TABLE[vector as usize];
    let fast_active = b.active.load(Ordering::Acquire);
    let existing_owner = b.target_task_slot.load(Ordering::Acquire);
    let existing_ws = b.waitset_id.load(Ordering::Acquire);
    if (fast_active || existing_ws != u16::MAX) && existing_owner != owner_slot {
        return Err(qet4_abi::errno::err(qet4_abi::errno::EBUSY));
    }
    if !fast_active && vector < 32 {
        b.is_msi.store(false, Ordering::Relaxed);
    }
    b.target_task_slot.store(owner_slot, Ordering::Release);
    b.waitset_key.store(key, Ordering::Relaxed);
    b.waitset_id.store(ws_id as u16, Ordering::Release);
    if !b.is_msi.load(Ordering::Relaxed) {
        // SAFETY: Caller verified `CapType::Irq(CAP_READ)` on `vector`; unmasking legacy line for Waitset delivery.
        unsafe { crate::irq::arch_unmask_irq(vector); }
    }
    Ok(())
}

pub(crate) fn detach_waitset_irq(vector: u8, ws_id: usize) {
    let b = &FAST_IRQ_TABLE[vector as usize];
    if b.waitset_id.load(Ordering::Acquire) == ws_id as u16 {
        b.waitset_id.store(u16::MAX, Ordering::Release);
        b.waitset_key.store(0, Ordering::Relaxed);
        if !b.active.load(Ordering::Acquire) {
            b.target_task_slot.store(usize::MAX, Ordering::Release);
            if !b.is_msi.load(Ordering::Relaxed) {
                // SAFETY: Waitset detached and no fast-IRQ listener remains; mask legacy IRQ line.
                unsafe { crate::irq::arch_mask_irq(vector); }
            }
        }
    }
}

// ── Req #40: User IRQ Endpoint Binding ───────────────────────────────────────

/// ربط خط IRQ بمنفذ Waitset الخاص بمشغل المستخدم (Req #40)
pub fn register_user_irq_endpoint(irq: u8, task_slot: usize, waitset_slot: usize) -> bool {
    if irq as usize >= 240 { return false; }
    const IRQ_VECTOR_BASE: u64 = 0x20;
    let vector = IRQ_VECTOR_BASE + irq as u64;
    if vector >= 256 { return false; }

    let b = &FAST_IRQ_TABLE[vector as usize];

    if (b.active.load(Ordering::Acquire) || b.waitset_id.load(Ordering::Acquire) != u16::MAX)
        && b.target_task_slot.load(Ordering::Relaxed) != task_slot
    {
        return false; // محجوز لمشغل آخر
    }

    b.target_task_slot.store(task_slot, Ordering::Release);
    b.notification_bit.store(1u64 << (irq % 64), Ordering::Release);
    if waitset_slot < crate::ipc::waitset::MAX_WAITSETS {
        b.waitset_key.store(irq as u64, Ordering::Relaxed);
        b.waitset_id.store(waitset_slot as u16, Ordering::Release);
    }
    b.active.store(true, Ordering::Release);
    true
}

// ── [NQ5] تنظيف FAST_IRQ_TABLE عند موت العملية ───────────────────────────────

/// تعطيل روابط FAST_IRQ_TABLE للعملية الميتة — منع حقن المقاطعات في العمليات البديلة
pub fn unregister_fast_irq_slot(slot: usize) {
    for i in 0..256usize {
        let b = &FAST_IRQ_TABLE[i];
        let fast_owned = b.active.load(Ordering::Acquire)
            && b.target_task_slot.load(Ordering::Relaxed) == slot;
        let ws_owned = b.waitset_id.load(Ordering::Acquire) != u16::MAX
            && b.target_task_slot.load(Ordering::Relaxed) == slot;
        if fast_owned || ws_owned {
            b.active.store(false, Ordering::Release);
            b.waitset_id.store(u16::MAX, Ordering::Release);
            b.waitset_key.store(0, Ordering::Relaxed);
            b.notification_bit.store(0, Ordering::Relaxed);
            b.target_task_slot.store(usize::MAX, Ordering::Relaxed);
            if !b.is_msi.load(Ordering::Relaxed) {
                // SAFETY: Reaping dead owner slot; mask legacy IRQ line at hardware controller.
                unsafe { crate::irq::arch_mask_irq(i as u8); }
            }
        }
    }
}
