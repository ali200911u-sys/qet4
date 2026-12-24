// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! syscall/port_connect.rs — SYS_PORT_CONNECT (⑱ Name Server)

use crate::sched;
use crate::cap::{CapType, CAP_WRITE};

/// sys_port_connect(target_pid: u64) → port_index | u64::MAX
pub fn sys_port_connect(target_pid: u64) -> u64 {
    let caller_slot = sched::current_slot();
    let port_idx = sched::with_sched(|st| {
        let ts = st.find_slot(target_pid)?;
        if ts >= sched::task::MAX_TASKS || ts == caller_slot {
            return None;
        }
        // التحقق من CapType::Endpoint + CAP_WRITE للـ PID الدائم ومن حياة الهدف تحت القفل
        if !st.check_cap_target(caller_slot, CapType::Endpoint, target_pid, CAP_WRITE) {
            return None;
        }
        if !st.is_alive(ts) {
            return None;
        }
        // إعادة استخدام منفذ فعّال قائم إن وجد، وإلا تخصيص منفذ جديد
        let caller = st.task_mut(caller_slot)?;
        if let Some(existing) = caller.ports.iter().position(|p| p.active && p.target_slot == ts) {
            Some(existing)
        } else {
            for (i, port) in caller.ports.iter_mut().enumerate() {
                if !port.active {
                    *port = sched::task::IpcPort { target_slot: ts, active: true };
                    return Some(i);
                }
            }
            None
        }
    });

    match port_idx {
        Some(idx) => idx as u64,
        None => u64::MAX,
    }
}
