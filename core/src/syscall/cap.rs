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
/// SYS_CAP_GRANT(target_pid, cap_type, target_val, rights) → 0 | u64::MAX
pub fn sys_cap_grant(target_pid: u64, cap_type_raw: u64, target_val: u64, rights_raw: u64) -> u64 {
    let caller_slot = sched::current_slot();
    let rights = rights_raw as u8;

    let cap_type = match cap_type_raw {
        0 => CapType::Spawn,
        1 => CapType::Irq,
        2 => CapType::Io,
        3 => CapType::ShmHandle,
        4 => CapType::Endpoint,
        5 => CapType::DeviceMap,
        6 => CapType::Untyped,
        7 => CapType::EndpointObj,
        _ => return u64::MAX,
    };

    let granted_ep = sched::with_sched(|st| {
        let target_slot = match st.find_slot(target_pid) {
            Some(s) if s < sched::task::MAX_TASKS => s,
            _ => return None,
        };
        if target_slot == caller_slot || !st.is_alive(target_slot) {
            return None;
        }

        let caller_cap_owned: Capability = match st.task(caller_slot) {
            Some(t) => match t.caps.lookup_target(cap_type, target_val, CAP_GRANT) {
                Ok(cap) => *cap,
                Err(_) => return None,
            },
            None => return None,
        };

        let derived = match caller_cap_owned.derive_with_target(rights, target_val) {
            Ok(d) => d,
            Err(_) => return None,
        };

        let parent_idx: u16 = match st.task(caller_slot) {
            Some(t) => t.caps.find_index(cap_type, target_val).unwrap_or(0),
            None => 0,
        };

        match st.task_mut(target_slot) {
            Some(t) => match t.caps.grant_derived(derived, parent_idx) {
                Ok(new_cap_idx) => {
                    qet4_cap::cdt::cdt_link_child(
                        qet4_cap::cdt::CapRef { task_slot: caller_slot, cap_slot: parent_idx as usize },
                        qet4_cap::cdt::CapRef { task_slot: target_slot, cap_slot: new_cap_idx },
                    );
                    Some((derived.cap_type, derived.target, derived.rights))
                }
                Err(_) => None,
            },
            None => None,
        }
    });
    match granted_ep {
        Some((CapType::EndpointObj, target, r)) => {
            crate::ipc::endpoint::on_cap_added(target as usize, r);
            0
        }
        Some(_) => 0,
        None => u64::MAX,
    }
}

/// SYS_CAP_REVOKE(target_pid, cap_type, target_val) → 0 | u64::MAX
pub fn sys_cap_revoke(target_pid: u64, cap_type_raw: u64, target_val: u64) -> u64 {
    let caller_slot = sched::current_slot();

    let cap_type = match cap_type_raw {
        0 => CapType::Spawn,
        1 => CapType::Irq,
        2 => CapType::Io,
        3 => CapType::ShmHandle,
        4 => CapType::Endpoint,
        5 => CapType::DeviceMap,
        6 => CapType::Untyped,
        7 => CapType::EndpointObj,
        _ => return u64::MAX,
    };

    let revoked = sched::with_sched(|st| {
        let target_slot = match st.find_slot(target_pid) {
            Some(s) if s < sched::task::MAX_TASKS => s,
            _ => return None,
        };
        if target_slot == 0 { return None; }

        let caller_pid = match st.task(caller_slot) {
            Some(t) if t.caps.lookup_target(cap_type, target_val, CAP_GRANT).is_ok() => t.pid,
            _ => return None,
        };
        let (target_parent_pid, child_cap_slot) = match st.task(target_slot) {
            Some(t) => (t.parent_pid, t.caps.find_index(cap_type, target_val).map(|i| i as usize)),
            None => return None,
        };
        if target_parent_pid != caller_pid {
            return None;
        }

        if let Some(cap_slot) = child_cap_slot {
            let target_ref = qet4_cap::cdt::CapRef { task_slot: target_slot, cap_slot };
            qet4_cap::cdt::revoke_capability_recursive(target_ref);
        }

        match st.task_mut(target_slot) {
            Some(t) => {
                let removed_rights = child_cap_slot
                    .and_then(|s| t.caps.get(s))
                    .map(|c| (c.cap_type, c.target, c.rights));
                t.caps.revoke(cap_type, target_val).ok();
                Some(removed_rights)
            }
            None => None,
        }
    });
    match revoked {
        Some(Some((CapType::EndpointObj, target, r))) => {
            crate::ipc::endpoint::on_cap_removed(target as usize, r);
            0
        }
        Some(_) => 0,
        None => u64::MAX,
    }
}
