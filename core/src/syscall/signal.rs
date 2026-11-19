// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # syscall/signal.rs — الإشعارات السريعة غير المحظورة (المرحلة ⑦)
///
/// `sys_signal`: O(1) non-blocking — يُطبّق fetch_or على قناع العملية المستهدفة.
/// `sys_wait_signal`: ينام لو لا بتات مطابقة، أو يقرأ ويمسح فوراً.

use core::sync::atomic::Ordering;
use crate::sched;
use crate::sched::task::{MAX_TASKS, TaskState};
use crate::cap::CapType;

/// sys_signal(target_slot: u64, bits: u64) → 0 نجاح | u64::MAX خطأ
///
/// P29-fix: أضيف فحص صلاحية Endpoint بحقوق CAP_WRITE.
/// المرسل يجب أن يملك قدرة Endpoint تُصرِّح صراحة بالتواصل مع target_slot.
/// هذا يمنع أي عملية عشوائية من إرسال إشعارات لعمليات لا علاقة لها بها.
///
/// يُطبّق `fetch_or(bits)` على قناع الإشعارات للعملية المستهدفة.
/// لو كانت العملية نائمة على `sys_wait_signal` وتطابقت بتة → تُوقَظ فوراً.
/// لا يحظر المُستدعي أبداً.
pub fn sys_signal(target_slot: u64, bits: u64) -> u64 {
    if bits == 0 { return 0; }
    let slot = target_slot as usize;
    if slot >= MAX_TASKS { return u64::MAX; }

    // P29-fix: تحقق من صلاحية Endpoint مع حقوق CAP_WRITE
    // P68-fix: استبدال check_cap (فحص عام أعمى) بـ lookup_cap_target (فحص مقيّد بالهدف)
    // P148-fix: حذف fallback lookup_cap العام الذي أُضيف في P92-fix.
    // lookup_cap العام يسمح لأي عملية تملك *أي* Endpoint بإرسال إشارة لأي slot مطلقاً،
    // مما يُبطل عزل الصلاحيات بالكامل (Capability Confinement Breakdown).
    // الحل الصحيح لـ init: منحها صلاحية Endpoint(target=slot) لكل خدمة تحتاج مخاطبتها،
    // أو إعطاء init معاملة صريحة (caller_slot == 0) دون التأثير على العمليات الأخرى.
    let caller_slot = sched::current_slot();
    let has_cap = unsafe {
        let tasks = sched::tasks_ptr();
        match &(*tasks)[caller_slot] {
            Some(t) => {
                // P168-fix: الخانة 0 هي idle task للنواة، وليست init.
                // init تأخذ slot 1 (أول عملية مستخدم تُنشَئها spawn_from_elf).
                // الفحص caller_slot == 0 كان يُعفي idle task (التي لا ترسل إشارات أبداً)
                // بينما يخضع init الحقيقي (slot 1) لفحص lookup_cap_target الذي يرفضه
                // لأن صلاحية Endpoint الممنوحة لـ init تحمل target=0 لا target=slot_هدف.
                // الإصلاح: نعفي init بالاعتماد على PID (1) لا Slot Index (0).
                let caller_pid = t.pid;
                if caller_pid == 1 {
                    // init (PID 1) مُعفاة ضمنياً — تملك صلاحيات Wildcard شرعية
                    true
                } else {
                    // جميع العمليات الأخرى: فحص مقيّد بالهدف حصراً
                    crate::cap::lookup_cap_target(
                        &t.caps,
                        CapType::Endpoint,
                        slot as u64,
                        crate::cap::CAP_WRITE,
                    )
                }
            }
            None => false,
        }
    };
    if !has_cap {
        return u64::MAX; // EPERM: لا صلاحية Endpoint بحقوق CAP_WRITE
    }

    unsafe {
        let tasks = sched::tasks_ptr();
        if let Some(ref mut task) = (*tasks)[slot] {
            // ① ضع البتات ذرياً
            task.notifications.fetch_or(bits, Ordering::Release);

            // ② لو العملية نائمة وتطابقت بتة → أوقظها
            if task.state == TaskState::Blocked && (task.wait_mask & bits) != 0 {
                task.state = TaskState::Ready;
                // P118-fix: بث IPI للأنوية الخاملة لتلتقط المهمة المُيقظة فوراً
                // بدون هذا: الأنوية التي تنفّذ hlt تنتظر 10ms حتى timer tick التالي
                if crate::arch::x86_64::smp::online_count() > 0 {
                    crate::arch::x86_64::apic::broadcast_reschedule();
                }
            }
            0
        } else {
            u64::MAX // slot فارغ
        }
    }
}

/// sys_wait_signal(mask: u64) → bitmask البتات التي أُشعلت
///
/// لو `(notifications & mask) != 0`:
///   يمسح البتات المطابقة ذرياً ويعيدها فوراً
/// وإلا:
///   يضبط wait_mask ويوقف العملية ويتنازل للجدولة
///   عند الإيقاظ: يُكرر للقراءة
///
/// P44-fix: إصلاح Lost-Wakeup Race Condition
/// الخلل القديم: بين فحص notifications وضبط state=Blocked توجد نافذة زمنية:
///   لو وصل sys_signal أثناء النافذة وجد state=Running → لا يُيقظ → تنام الأبد.
/// الحل: بعد ضبط state=Blocked، نُعيد فحص notifications فوراً:
///   لو وُجدت بتة مطابقة → نُلغي النوم ونقرأ فوراً (فحص ثانٍ يُغلق النافذة).
pub fn sys_wait_signal(mask: u64) -> u64 {
    if mask == 0 { return 0; }

    loop {
        let slot = sched::current_slot();

        unsafe {
            let tasks = sched::tasks_ptr();
            if let Some(ref mut task) = (*tasks)[slot] {
                // ① فحص أولي: هل البتات موجودة مسبقاً؟
                let current = task.notifications.load(Ordering::Acquire);
                let matched = current & mask;

                if matched != 0 {
                    // مسح البتات المطابقة ذرياً
                    task.notifications.fetch_and(!matched, Ordering::AcqRel);
                    task.wait_mask = 0;
                    return matched;
                }

                // ② نضبط النوم — sys_signal قد يصل هنا بالتزامن
                task.wait_mask = mask;
                task.state = TaskState::Blocked;

                // P44-fix: ③ فحص ثانٍ بعد ضبط state=Blocked مباشرة
                // يُغلق نافذة السباق: لو وصل sys_signal بين ① و ②
                // وجد state=Running فلم يُيقظ → لكن البتة مسجّلة في notifications
                // نلتقطها هنا قبل yield_now ونُلغي النوم فوراً
                let after = task.notifications.load(Ordering::Acquire);
                let matched_after = after & mask;
                if matched_after != 0 {
                    // إلغاء النوم — جاءت الإشارة في النافذة
                    task.state = TaskState::Running;
                    task.wait_mask = 0;
                    task.notifications.fetch_and(!matched_after, Ordering::AcqRel);
                    return matched_after;
                }
            }
        }

        // تنازل عن المعالج — sys_signal سيُوقظنا
        unsafe { sched::yield_now(); }
        // بعد الإيقاظ: نُكرر لقراءة البتات
    }
}
