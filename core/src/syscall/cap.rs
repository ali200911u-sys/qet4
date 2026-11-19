// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # syscall/cap.rs — Capability Delegation Syscalls
///
/// P55-fix: نداء `SYS_CAP_GRANT` لتفويض الصلاحيات ديناميكياً بين العمليات.
///
/// ## الفلسفة
/// في Microkernel الحقيقي، كل صلاحية يجب أن تكون قابلة للتفويض ديناميكياً.
/// هذا الملف يُحوّل CSpace من جدول ثابت مبرمج في النواة إلى محرك أمني حيّ
/// يدعم دورة حياة كاملة: منح → اشتقاق → إلغاء.
///
/// ## `SYS_CAP_GRANT(target_slot, cap_type, target_val, rights) → 0 | u64::MAX`
///
/// - المانح يجب أن يملك الصلاحية بحق CAP_GRANT على الكائن المستهدف.
/// - الاشتقاق (derive) لا يمكن أن يُعطي حقوقاً أعلى من الصلاحية الأصل (Right Attenuation).
/// - يمنع تصعيد الصلاحيات: عملية بحق READ لا تمنح حق WRITE.
///
/// ## `SYS_CAP_REVOKE(target_slot, cap_type, target_val) → 0 | u64::MAX`
///
/// - المانح الأصلي (يملك CAP_GRANT) يستطيع إلغاء صلاحية مُفوَّضة مسبقاً.
/// - الإلغاء لا يرث — لا يُزيل صلاحيات فرعية منحها المُفوَّض لغيره.

use crate::sched;
use crate::cap::{Capability, CapType, CAP_GRANT};

/// SYS_CAP_GRANT(target_slot, cap_type, target_val, rights) → 0 | u64::MAX
///
/// # المعاملات
/// - `target_slot`: slot العملية التي ستستقبل الصلاحية
/// - `cap_type_raw`: رقم CapType (يُحوَّل من u64)
/// - `target_val`: القيمة المستهدفة للصلاحية (رقم IRQ / PID / handle ...)
/// - `rights_raw`: بتات الحقوق المطلوبة (CAP_READ=1, CAP_WRITE=2, CAP_GRANT=4)
///
/// # قواعد الأمان
/// 1. يجب أن يملك المانح الصلاحية مع حق CAP_GRANT على نفس الكائن
/// 2. الحقوق الممنوحة يجب أن تكون مجموعة فرعية من حقوق المانح (Right Attenuation)
/// 3. العملية المستقبِلة يجب أن تكون حيّة وصالحة
pub fn sys_cap_grant(target_slot_raw: u64, cap_type_raw: u64, target_val: u64, rights_raw: u64) -> u64 {
    let caller_slot = sched::current_slot();
    let target_slot = target_slot_raw as usize;
    let rights = rights_raw as u8;

    if target_slot >= sched::task::MAX_TASKS { return u64::MAX; }
    if target_slot == caller_slot { return u64::MAX; } // لا يمكن منح نفسك (لا معنى له)

    // تحويل cap_type_raw → CapType
    let cap_type = match cap_type_raw {
        0 => CapType::Spawn,
        1 => CapType::Irq,
        2 => CapType::Io,
        3 => CapType::ShmHandle,
        4 => CapType::Endpoint,
        5 => CapType::DeviceMap,
        _ => return u64::MAX,
    };

    unsafe {
        let tasks = sched::tasks_ptr();

        // P141-fix: قفل SCHED_LOCK لحماية CSpace من سباق البيانات في SMP
        // يمنع تعديل t.caps أثناء قراءتها من نواة أخرى تُشغّل نفس العملية
        let _sched_guard = sched::acquire_sched_lock();

        // تحقق من حياة العملية المستقبِلة
        match &(*tasks)[target_slot] {
            Some(t) if t.state == crate::sched::task::TaskState::Exited
                    || t.state == crate::sched::task::TaskState::Dead => return u64::MAX,
            None => return u64::MAX,
            _ => {}
        }

        // استخرج CSpace المانح للتحقق من صلاحيته
        // نُنهي الـ borrow على (*tasks) قبل أن نُعدّل target_slot
        let caller_cap_owned: Capability = {
            match &(*tasks)[caller_slot] {
                Some(t) => {
                    match t.caps.lookup_target(cap_type, target_val, CAP_GRANT) {
                        Ok(cap) => *cap, // copy قبل إطلاق المستعير
                        Err(_) => return u64::MAX,
                    }
                }
                None => return u64::MAX,
            }
        };

        // اشتقاق صلاحية بحقوق جزئية (Right Attenuation — لا تصعيد ممكن)
        // P173-fix: Target Attenuation — إذا كان المانح يملك Wildcard (target=u64::MAX)،
        // يجب أن تكون الصلاحية المشتقة مقيدة بالهدف المحدد صراحةً (target_val).
        // بدون هذا: derive تحتفظ بـ target=u64::MAX → الهدف يحصل على Wildcard كاملة
        // بدلاً من تقييده بجهاز واحد فقط (انهيار Least Privilege).
        let derived = match caller_cap_owned.derive_with_target(rights, target_val) {
            Ok(d) => d,
            Err(_) => return u64::MAX,
        };

        // منح الصلاحية المشتقة للعملية المستقبِلة
        match &mut (*tasks)[target_slot] {
            Some(t) => {
                if t.caps.grant(derived).is_ok() { 0 } else { u64::MAX }
            }
            None => u64::MAX,
        }
    }
}

/// SYS_CAP_REVOKE(target_slot, cap_type, target_val) → 0 | u64::MAX
///
/// يُلغي صلاحية مُفوَّضة من العملية الحالية إلى `target_slot`.
/// يتطلب امتلاك المانح الأصلي لـ CAP_GRANT على نفس الكائن.
pub fn sys_cap_revoke(target_slot_raw: u64, cap_type_raw: u64, target_val: u64) -> u64 {
    let caller_slot = sched::current_slot();
    let target_slot = target_slot_raw as usize;

    if target_slot >= sched::task::MAX_TASKS { return u64::MAX; }

    let cap_type = match cap_type_raw {
        0 => CapType::Spawn,
        1 => CapType::Irq,
        2 => CapType::Io,
        3 => CapType::ShmHandle,
        4 => CapType::Endpoint,
        5 => CapType::DeviceMap,
        _ => return u64::MAX,
    };

    unsafe {
        let tasks = sched::tasks_ptr();

        // P141-fix: قفل SCHED_LOCK لحماية CSpace من سباق البيانات في SMP
        let _sched_guard = sched::acquire_sched_lock();

        // P140-fix: حماية slot 0 (init) من الإلغاء المطلق
        if target_slot == 0 { return u64::MAX; }

        // تحقق من امتلاك المانح لـ CAP_GRANT (يُثبت أنه المانح الأصلي)
        let has_grant = match &(*tasks)[caller_slot] {
            Some(t) => t.caps.lookup_target(cap_type, target_val, CAP_GRANT).is_ok(),
            None => return u64::MAX,
        };
        if !has_grant { return u64::MAX; }

        // P140-fix: تحقق من علاقة الأبوة — فقط الأب يستطيع إلغاء صلاحية ابنه
        // يمنع الـ Peer-to-Peer Revocation: عملية A لا تلغي من عملية B لم تُولِدها
        let caller_pid = match &(*tasks)[caller_slot] {
            Some(t) => t.pid,
            None => return u64::MAX,
        };
        let target_parent_pid = match &(*tasks)[target_slot] {
            Some(t) => t.parent_pid,
            None => return u64::MAX,
        };
        // العملية المستهدفة يجب أن يكون أبوها هو المستدعي نفسه
        if target_parent_pid != caller_pid { return u64::MAX; }

        // إلغاء الصلاحية من CSpace العملية الهدف
        match &mut (*tasks)[target_slot] {
            Some(t) => {
                t.caps.revoke(cap_type, target_val).ok();
                0
            }
            None => u64::MAX,
        }
    }
}
