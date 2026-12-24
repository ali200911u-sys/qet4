// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # syscall/signal.rs — الإشعارات السريعة غير المحظورة (المرحلة ⑦)
///
/// `sys_signal`: O(1) non-blocking — يُطبّق fetch_or على قناع العملية المستهدفة.
/// `sys_wait_signal`: ينام لو لا بتات مطابقة، أو يقرأ ويمسح فوراً.

use crate::sched;
use crate::sched::task::MAX_TASKS;

/// sys_signal(target_slot: u64, bits: u64) → 0 نجاح | u64::MAX خطأ
pub fn sys_signal(target_slot: u64, bits: u64) -> u64 {
    if bits == 0 { return 0; }
    let slot = target_slot as usize;
    if slot >= MAX_TASKS { return u64::MAX; }

    let caller_slot = sched::current_slot();
    sched::send_signal_to_slot(caller_slot, slot, bits)
}

/// sys_wait_signal(mask: u64) → bitmask البتات التي أُشعلت
pub fn sys_wait_signal(mask: u64) -> u64 {
    if mask == 0 { return 0; }

    loop {
        let slot = sched::current_slot();

        // ① فحص سريع ذري بدون قفل
        let matched = sched::try_consume_notifications(slot, mask);
        if matched != 0 {
            return matched;
        }

        // ② P44-fix + P203-fix: ضبط wait_mask + Blocked تحت SCHED_STATE وإعادة الفحص ذرياً
        if let Some(matched_after) = sched::arm_wait_signal(slot, mask) {
            return matched_after;
        }

        // تنازل عن المعالج — sys_signal سيُوقظنا
        sched::yield_now();
    }
}
