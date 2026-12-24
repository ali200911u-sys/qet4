// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Syscall — IPC syscalls
/// SYS_SEND, SYS_RECV, SYS_RECV2, SYS_GET_SENDER
///
/// Phase 36 — خطوة 2: Direct IPC Handoff
/// sys_send يُسلّم المعالج فوراً للمستقبل إن كان Blocked (waiting).
/// النتيجة: تأخير IPC = دورات المعالج لا مللي ثانية.

use crate::mm::vmm;
use crate::ipc::{MAILBOXES, IpcMessage, MAX_MSG_LEN};

pub fn sys_send(port_index: usize, msg_ptr: u64, msg_len: usize) -> u64 {
    if msg_len > MAX_MSG_LEN { return u64::MAX; }
    if !vmm::validate_user_buffer(msg_ptr, msg_len, false) { return u64::MAX; }

    let sender_slot = crate::sched::current_slot();
    let dest_slot = match crate::sched::resolve_port(sender_slot, port_index) {
        Some(d) => d,
        None    => return u64::MAX - 1,
    };

    let sender_pid = crate::sched::current_pid();

    // P178-fix + [NQ4]: التحقق من حياة الوجهة واستخراج badge تحت قفل واحد
    let (dest_alive, badge) = crate::sched::with_sched(|st| {
        let dest_pid = st.task(dest_slot).map(|d| d.pid).unwrap_or(0);
        let alive = st.is_alive(dest_slot);
        let b = if dest_pid != 0 {
            st.task(sender_slot)
                .and_then(|t| {
                    t.caps
                        .lookup_target(crate::cap::CapType::Endpoint, dest_pid, 0)
                        .ok()
                        .map(|c| c.badge)
                })
                .unwrap_or(0)
        } else {
            0
        };
        (alive, b)
    });
    if !dest_alive { return u64::MAX - 5; } // ESRCH / EPIPE — الوجهة ميتة

    // P22-fix: نسخ رسالة المستخدم إلى kernel snapshot أولاً قبل أي معالجة
    let mut msg = IpcMessage::empty();
    {
        let copy_len = msg_len.min(crate::ipc::MAX_MSG_LEN);
        // SAFETY: `vmm::validate_user_buffer` verified readable user buffer `[msg_ptr..msg_ptr + copy_len)`.
        unsafe {
            crate::mm::user_ptr::copy_from_user_slice(msg_ptr, &mut msg.data[..copy_len]);
        }
        msg.len = copy_len;
    }
    msg.sender_pid = sender_pid;
    msg.badge = badge;

    // P89-fix: Backpressure — تعليق المرسل عند امتلاء الصندوق
    loop {
        if MAILBOXES[dest_slot].push(msg) {
            break; // نجح الإرسال
        }

        if !crate::sched::is_task_alive(dest_slot) {
            return u64::MAX - 4; // الوجهة ماتت
        }

        crate::sched::wake_task(dest_slot);
        let cur = crate::sched::current_slot();
        crate::sched::with_task_mut(cur, |me| {
            me.ipc_blocked_dest = dest_slot;
        });

        crate::sched::block_current_task();
        // P214-fix: فحص الصندوق تحت القفل بعد block_current_task لإغلاق Lost-Wakeup
        let still_full = MAILBOXES[dest_slot].is_full();
        if !still_full {
            crate::sched::wake_task(cur);
        } else {
            crate::sched::yield_now();
        }

        crate::sched::with_task_mut(cur, |me| {
            me.ipc_blocked_dest = usize::MAX;
        });
    }

    // ── Phase 36: Direct IPC Handoff O(1) ────────────────────────
    if crate::sched::is_task_blocked(dest_slot) {
        crate::sched::switch_to_task(dest_slot);
    } else {
        crate::sched::wake_task(dest_slot);
    }
    0
}

pub fn sys_recv(buf_ptr: u64, buf_len: usize) -> u64 {
    if !vmm::validate_user_buffer(buf_ptr, buf_len, true) { return u64::MAX; }

    let my_slot = crate::sched::current_slot();
    loop {
        if let Some(msg) = MAILBOXES[my_slot].pop() {
            let copy_len = msg.len.min(buf_len);
            // SAFETY: `vmm::validate_user_buffer` verified writable user buffer `[buf_ptr..buf_ptr + buf_len)` and `copy_len <= buf_len`.
            unsafe {
                crate::mm::user_ptr::copy_to_user_slice(buf_ptr, &msg.data[..copy_len]);
            }
            crate::sched::set_last_sender(my_slot, msg.sender_pid);
            crate::sched::set_last_badge(my_slot, msg.badge);
            crate::sched::wake_sender_for(my_slot);
            return copy_len as u64;
        }
        crate::sched::block_current_task();
        let still_empty = MAILBOXES[my_slot].is_empty();
        if !still_empty {
            crate::sched::wake_task(my_slot);
        } else {
            crate::sched::yield_now();
        }
    }
}

pub fn sys_recv2(buf_ptr: u64, buf_len: usize) -> u64 {
    if !vmm::validate_user_buffer(buf_ptr, buf_len, true) { return u64::MAX; }

    let my_slot = crate::sched::current_slot();
    loop {
        if let Some(msg) = MAILBOXES[my_slot].pop() {
            let copy_len = msg.len.min(buf_len);
            // SAFETY: `vmm::validate_user_buffer` verified writable user buffer `[buf_ptr..buf_ptr + buf_len)` and `copy_len <= buf_len`.
            unsafe {
                crate::mm::user_ptr::copy_to_user_slice(buf_ptr, &msg.data[..copy_len]);
            }
            crate::sched::set_last_sender(my_slot, msg.sender_pid);
            crate::sched::set_last_badge(my_slot, msg.badge);
            let reply_token: u32 = crate::sched::with_sched(|st| {
                st.find_slot(msg.sender_pid)
                    .filter(|&s| st.is_alive(s))
                    .map(|s| s as u32)
                    .unwrap_or(u32::MAX)
            });
            return ((reply_token as u64) << 32) | (copy_len as u64);
        }
        crate::sched::block_current_task();
        let still_empty = MAILBOXES[my_slot].is_empty();
        if !still_empty {
            crate::sched::wake_task(my_slot);
        } else {
            crate::sched::yield_now();
        }
    }
}

pub fn sys_get_sender() -> u64 {
    let my_slot = crate::sched::current_slot();
    crate::sched::get_last_sender(my_slot)
}

/// P86-fix: sys_reply(reply_token, msg_ptr, msg_len) → 0 عند النجاح أو u64::MAX عند الفشل
pub fn sys_reply(reply_token: usize, msg_ptr: u64, msg_len: usize) -> u64 {
    if msg_len > crate::ipc::MAX_MSG_LEN { return u64::MAX; }
    if !vmm::validate_user_buffer(msg_ptr, msg_len, false) { return u64::MAX; }

    let caller_slot = crate::sched::current_slot();

    let token_id = reply_token as u32;
    let dest_slot = match crate::ipc::reply::consume_reply_token(token_id, caller_slot) {
        Some(ds) => ds,
        None => return u64::MAX - 4, // EPERM
    };

    let sender_pid = crate::sched::current_pid();
    let mut msg = IpcMessage::empty();
    {
        let copy_len = msg_len.min(crate::ipc::MAX_MSG_LEN);
        // SAFETY: `vmm::validate_user_buffer` verified readable user buffer `[msg_ptr..msg_ptr + copy_len)`.
        unsafe {
            crate::mm::user_ptr::copy_from_user_slice(msg_ptr, &mut msg.data[..copy_len]);
        }
        msg.len = copy_len;
    }
    msg.sender_pid = sender_pid;

    if !MAILBOXES[dest_slot].push(msg) {
        return u64::MAX - 3;
    }

    if crate::sched::is_task_blocked(dest_slot) {
        crate::sched::switch_to_task(dest_slot);
    } else {
        crate::sched::wake_task(dest_slot);
    }
    0
}
