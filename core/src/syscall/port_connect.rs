// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
//! syscall/port_connect.rs — SYS_PORT_CONNECT (⑱ Name Server)
//!
//! يمنح العملية الحالية منفذاً جديداً يشير لـ target_slot.
//! هذا يحل معضلة "Client يعرف slot الـ target لكن لا يملك منفذاً للإرسال".
//!
//! ## التوقيع
//! ```
//! sys_port_connect(target_slot: u64) → port_index | u64::MAX
//! ```
//!
//! ## فحوصات الأمان
//! 1. target_slot موجود وعملية حية
//! 2. target_slot ≠ caller_slot (لا اتصال بالنفس)
//! 3. العملية الحالية لها منفذ فارغ في ports[]
//!
//! ## ملاحظة
//! في مرحلة لاحقة: يُضاف فحص CapType::Endpoint + موافقة الـ target.
//! حالياً: يسمح للجميع (Name Server يوثّق الطلبات بدلاً من النواة).

use crate::sched;
use crate::sched::task::MAX_PORTS;
use crate::cap::{CapType, CAP_WRITE};

/// sys_port_connect(target_slot: u64) → port_index | u64::MAX
pub fn sys_port_connect(target_slot: u64) -> u64 {
    let ts = target_slot as usize;

    // P38-fix: فحص الحدود أولاً قبل أي وصول للمصفوفة
    // target_slot من المستخدم — قد يكون أي قيمة حتى u64::MAX
    if ts >= crate::sched::task::MAX_TASKS { return u64::MAX; }

    let caller_slot = sched::current_slot();

    // 0. فحص القدرة — CapType::Endpoint + CAP_WRITE + target يطابق ts إلزامي (P108-fix)
    //    يمنع أي عملية من فتح منافذ لـ slot عشوائي بمجرد امتلاكها Endpoint cap لأي slot آخر.
    //    check_cap (أعمى) → lookup_cap_target (يفحص cap.target == ts).
    let has_endpoint = unsafe {
        let tasks = sched::tasks_ptr();
        match &(*tasks)[caller_slot] {
            Some(t) => crate::cap::lookup_cap_target(
                &t.caps,
                CapType::Endpoint,
                ts as u64,   // target يجب أن يطابق الـ slot الذي نتصل به
                CAP_WRITE,
            ),
            None => false,
        }
    };
    if !has_endpoint { return u64::MAX; } // EACCES — لا صلاحية Endpoint لـ ts

    // 1. لا اتصال بالنفس
    if ts == caller_slot { return u64::MAX; }

    // 2. تحقق أن target حيّ (ليس Zombie/Exited/Dead)
    // P159-fix: (*tasks)[ts].is_some() يعيد true حتى للعمليات الميتة (Exited/Dead)
    // → يتيح الاتصال بـ Zombie Slot والإرسال إلى فراغ → رسائل مفقودة وDeadlock
    // الإصلاح: نفحص state صريحاً
    let target_alive = unsafe {
        let tasks = sched::tasks_ptr();
        match &(*tasks)[ts] {
            Some(t) => t.state != crate::sched::task::TaskState::Exited
                    && t.state != crate::sched::task::TaskState::Dead,
            None => false,
        }
    };
    if !target_alive { return u64::MAX; }

    // 3. أضف منفذاً فارغاً في ports[] للعملية الحالية
    let port_idx = unsafe {
        let tasks = sched::tasks_ptr();
        if let Some(ref mut t) = (*tasks)[caller_slot] {
            let mut found = None;
            for (i, port) in t.ports.iter_mut().enumerate() {
                if !port.active {
                    *port = sched::task::IpcPort { target_slot: ts, active: true };
                    found = Some(i);
                    break;
                }
            }
            found
        } else {
            None
        }
    };

    match port_idx {
        Some(idx) => idx as u64,
        None => u64::MAX, // لا منافذ فارغة
    }
}
