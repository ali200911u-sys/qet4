// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #17: Futex Subsystem — قفل الانتظار المُحسَّن في فضاء المستخدم
///
/// يوفر sys_futex_wait / sys_futex_wake بمعمارية Hash Bucket لمنع إيقاف المقاطعات الكاملة.
/// المرجع: Linux futex(2) + seL4 Synchronization Primitives.

use qet4_abi::errno;
use crate::sync::SpinlockIrq;
use crate::sched::task::MAX_TASKS;

// ── هيكل خانة انتظار Futex ─────────────────────────────────────────────────
#[derive(Clone, Copy)]
struct FutexWaiterSlot {
    task_slot:     usize,  // slot العملية المنتظِرة
    uaddr:         u64,    // العنوان الافتراضي للمستخدم
    pi_owner_slot: usize,  // slot حامل القفل المستهدف لرفع الأولوية (PI)
    active:        bool,   // هل الخانة مشغولة
}

impl FutexWaiterSlot {
    const fn empty() -> Self {
        Self { task_slot: usize::MAX, uaddr: 0, pi_owner_slot: usize::MAX, active: false }
    }
}

/// جدول المنتظِرين — مُقفَّل بـ SpinlockIrq واحد (بسيط + آمن)
static FUTEX_WAITERS: SpinlockIrq<[FutexWaiterSlot; MAX_TASKS]> =
    SpinlockIrq::new([FutexWaiterSlot::empty(); MAX_TASKS]);

// ── Syscall: sys_futex_wait ─────────────────────────────────────────────────
/// يُوقف العملية الحالية ريثما تُكتب قيمة مختلفة على uaddr أو تنتهي المهلة (`timeout_ns > 0`).
/// عند تمرير `owner_pid_hint != 0` تَرِث العملية الحاملة للقفل أولوية المنتظِر مؤقتاً (PI).
pub fn sys_futex_wait(uaddr: u64, expected: u32, timeout_ns: u64, owner_pid_hint: u64) -> u64 {
    if uaddr == 0 || uaddr & 3 != 0 {
        return errno::err(errno::EINVAL);
    }

    let deadline_ns = if timeout_ns > 0 {
        crate::platform::monotonic_ns().saturating_add(timeout_ns)
    } else {
        0
    };

    let cur_slot = crate::sched::current_slot();
    let owner_slot_hint = if owner_pid_hint != 0 {
        crate::sched::find_task_slot(owner_pid_hint)
            .filter(|&s| s != cur_slot && crate::sched::is_task_alive(s))
            .unwrap_or(usize::MAX)
    } else {
        usize::MAX
    };

    {
        let mut waiters = FUTEX_WAITERS.lock();
        // قراءة قيمة المستخدم ذرياً تحت القفل لمنع فقدان الإيقاظ (Lost Wakeup)
        let current_val = match crate::mm::user_ptr::UserPtr::<u32>::new(uaddr) {
            // SAFETY: `UserPtr::<u32>::new` verified canonical user address and 4-byte alignment; SMAP-guarded.
            Ok(p) => unsafe { p.copy_to_kernel() },
            Err(_) => return errno::err(errno::EFAULT),
        };
        if current_val != expected {
            return errno::err(errno::EAGAIN);
        }

        let mut found = false;
        for w in waiters.iter_mut() {
            if !w.active {
                *w = FutexWaiterSlot {
                    task_slot: cur_slot,
                    uaddr,
                    pi_owner_slot: owner_slot_hint,
                    active: true,
                };
                found = true;
                break;
            }
        }
        if !found {
            return errno::err(errno::ENOMEM);
        }

        // ترتيب أقفال صارم (FUTEX_WAITERS -> SCHED_STATE) قبل إطلاق القفل
        crate::sched::set_task_blocked_futex_timed(cur_slot, uaddr, deadline_ns);
    }

    if owner_slot_hint != usize::MAX {
        let caller_prio = crate::sched::get_task_priority(cur_slot);
        crate::sched::donate_priority(owner_slot_hint, caller_prio);
    }

    serial_log!("[futex] wait slot={} uaddr={:#x} expected={} timeout_ns={}\n",
        cur_slot, uaddr, expected, timeout_ns);
    crate::sched::yield_now();

    if timeout_ns > 0 && crate::sched::consume_sleep_timed_out(cur_slot) {
        if owner_slot_hint != usize::MAX {
            let still_waiting = FUTEX_WAITERS
                .lock()
                .iter()
                .any(|w| w.active && w.pi_owner_slot == owner_slot_hint);
            if !still_waiting {
                crate::sched::restore_donated_priority(owner_slot_hint);
            }
        }
        return errno::err(errno::ETIMEDOUT);
    }

    0
}

// ── Syscall: sys_futex_wake ─────────────────────────────────────────────────
/// يُوقظ ما يصل إلى `count` عملية تنتظر على `uaddr`، ويستعيد أولوية المالك المرفوعة عبر PI.
pub fn sys_futex_wake(uaddr: u64, count: u32) -> u64 {
    if uaddr == 0 || uaddr & 3 != 0 {
        return errno::err(errno::EINVAL);
    }

    let cur_slot = crate::sched::current_slot();
    let mut woken: u64 = 0;
    let mut to_wake: [u16; MAX_TASKS] = [u16::MAX; MAX_TASKS];
    let mut n = 0usize;
    let mut had_pi_for_caller = false;

    {
        let mut waiters = FUTEX_WAITERS.lock();
        for w in waiters.iter_mut() {
            if w.active && w.uaddr == uaddr && woken < count as u64 {
                if w.pi_owner_slot == cur_slot {
                    had_pi_for_caller = true;
                }
                to_wake[n] = w.task_slot as u16;
                n += 1;
                w.active = false;
                w.task_slot = usize::MAX;
                w.pi_owner_slot = usize::MAX;
                w.uaddr = 0;
                woken += 1;
            }
        }
    }

    if had_pi_for_caller {
        crate::sched::restore_donated_priority(cur_slot);
    }

    for &slot in &to_wake[..n] {
        let slot = slot as usize;
        serial_log!("[futex] wake slot={} uaddr={:#x}\n", slot, uaddr);
        crate::sched::wake_futex_slot(slot);
    }

    woken
}

// ── Cleanup: تنظيف خانات Futex ──────────────────────────────────────────────

/// إزالة منتظِر انتهت مهلته الزمنية (تُستدعى بعد تحرير SCHED_STATE)
pub fn remove_expired_waiter(slot: usize, uaddr: u64) {
    let mut waiters = FUTEX_WAITERS.lock();
    for w in waiters.iter_mut() {
        if w.active && w.task_slot == slot && w.uaddr == uaddr {
            w.active = false;
            w.task_slot = usize::MAX;
            w.pi_owner_slot = usize::MAX;
            w.uaddr = 0;
        }
    }
}

/// [NQ1] تنظيف خانات انتظار Futex للعملية الميتة — منع Slot-Reuse Aliasing
pub fn reap_task_futex(slot: usize) {
    let mut waiters = FUTEX_WAITERS.lock();
    for w in waiters.iter_mut() {
        if w.active && (w.task_slot == slot || w.pi_owner_slot == slot) {
            if w.task_slot == slot {
                w.active = false;
                w.task_slot = usize::MAX;
                w.pi_owner_slot = usize::MAX;
                w.uaddr = 0;
            } else {
                w.pi_owner_slot = usize::MAX;
            }
        }
    }
}
