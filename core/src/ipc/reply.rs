// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #10 — One-Shot Ephemeral Reply Tokens & Clean RPC
///
/// ## المبدأ (seL4 Call/Reply)
/// لا حفظ لحالة الرد في بنية العملية (`expected_reply_from` محذوف → Req #10).
/// النواة تُنشئ رمزاً مؤقتاً غير قابل للتزوير يُسلَّم للخادم.
/// الرمز يُستهلك ذرياً عند الرد — يستحيل إعادة استخدامه.
///
/// ## دورة RPC النظيفة
/// 1. العميل: `sys_call_reply(endpoint, msg)` → ينام + يُنشئ ReplyToken
/// 2. الخادم: `sys_recv2` → يستقبل msg + reply_token_id
/// 3. الخادم: `sys_reply_recv(token_id, reply_msg, next_endpoint)` →
///            يرد على العميل + ينام منتظراً طلب جديد
///
/// ## الميزة
/// - لا `expected_reply_from` في Task → لا تسميم العمليات
/// - يدعم Reentrant RPC: خادم يستدعي خادماً آخر أثناء المعالجة
/// - رمز أحادي الاستخدام → يستحيل Double-Reply Attack

use crate::sched;
use crate::ipc::{MAILBOXES, IpcMessage};
use crate::mm::vmm;

// ── ReplyToken Pool ──────────────────────────────────────────────────────────

/// الحد الأقصى لعدد رموز الرد المتزامنة
pub const MAX_REPLY_TOKENS: usize = 64;

#[derive(Clone, Copy)]
struct ReplyToken {
    /// PID العميل الذي ينتظر الرد
    caller_slot: usize,
    /// PID الخادم المصرّح له وحده بالرد
    server_slot: usize,
    /// هل هذا الرمز نشط (لم يُستهلك بعد)؟
    active:      bool,
}

use crate::sync::SpinlockIrq;
static REPLY_POOL: SpinlockIrq<[ReplyToken; MAX_REPLY_TOKENS]> = SpinlockIrq::new(
    [const { ReplyToken { caller_slot: 0, server_slot: 0, active: false } }; MAX_REPLY_TOKENS],
);

/// تخصيص رمز رد جديد → Some(token_id) أو None عند امتلاء المجمع
fn alloc_reply_token(caller_slot: usize, server_slot: usize) -> Option<u32> {
    let mut pool = REPLY_POOL.lock();
    for (i, tok) in pool.iter_mut().enumerate() {
        if !tok.active {
            *tok = ReplyToken { caller_slot, server_slot, active: true };
            return Some(i as u32);
        }
    }
    None
}

/// استهلاك رمز رد (أحادي الاستخدام) → Some(caller_slot) عند النجاح
pub(crate) fn consume_reply_token(token_id: u32, consuming_slot: usize) -> Option<usize> {
    let mut pool = REPLY_POOL.lock();
    let idx = token_id as usize;
    if idx >= MAX_REPLY_TOKENS { return None; }
    let tok = &mut pool[idx];
    if !tok.active { return None; } // رمز فاسد أو مُستهلك مسبقاً
    if tok.server_slot != consuming_slot { return None; } // غير مصرّح
    tok.active = false; // إتلاف الرمز ذرياً
    Some(tok.caller_slot)
}

/// [3] تنظيف رموز الرد المحجوزة لعملية ميتة — يُستدعى من reap_dead_task
pub fn reap_task_reply_tokens(slot: usize) {
    let mut to_wake = [usize::MAX; MAX_REPLY_TOKENS];
    let mut wake_count = 0usize;
    {
        let mut pool = REPLY_POOL.lock();
        for tok in pool.iter_mut() {
            if !tok.active { continue; }
            if tok.caller_slot == slot || tok.server_slot == slot {
                let waiting_slot = if tok.caller_slot == slot {
                    tok.server_slot
                } else {
                    tok.caller_slot
                };
                tok.active = false;
                tok.caller_slot = 0;
                tok.server_slot = 0;
                let mut err_msg = IpcMessage::empty();
                err_msg.len = 8;
                // u64::MAX - 4 = EPIPE — العملية الأخرى ماتت
                err_msg.data[..8].copy_from_slice(&(u64::MAX - 4).to_le_bytes());
                let _ = MAILBOXES[waiting_slot].push(err_msg);
                to_wake[wake_count] = waiting_slot;
                wake_count += 1;
            }
        }
    }
    for idx in 0..wake_count {
        crate::sched::wake_task(to_wake[idx]);
    }
}

/// sys_call_reply(dest_port_idx, msg_ptr, msg_len) → (token_id<<32)|recv_len | u64::MAX
pub fn sys_call_reply(port_index: usize, msg_ptr: u64, msg_len: usize) -> u64 {
    if msg_len > crate::ipc::MAX_MSG_LEN { return u64::MAX; }
    if !vmm::validate_user_buffer(msg_ptr, msg_len, false) { return u64::MAX; }

    let caller_slot = sched::current_slot();
    let sender_pid  = sched::current_pid();
    let dest_slot = match sched::resolve_port(caller_slot, port_index) {
        Some(s) => s,
        None    => return u64::MAX,
    };

    if !sched::is_task_alive(dest_slot) {
        return u64::MAX - 1;
    }

    // بناء الرسالة
    let mut msg = IpcMessage::empty();
    {
        let copy_len = msg_len.min(crate::ipc::MAX_MSG_LEN);
        // SAFETY: `vmm::validate_user_buffer` verified readable user slice `[msg_ptr..msg_ptr + copy_len)`.
        unsafe {
            crate::mm::user_ptr::copy_from_user_slice(msg_ptr, &mut msg.data[..copy_len]);
        }
        msg.len = copy_len;
        msg.sender_pid = sender_pid;
    }

    // تخصيص ReplyToken قبل الإرسال
    let token_id = match alloc_reply_token(caller_slot, dest_slot) {
        Some(id) => id,
        None     => return u64::MAX - 2, // مجمع الرموز ممتلئ
    };

    msg.sender_pid = sender_pid | ((token_id as u64) << 32);

    if !MAILBOXES[dest_slot].push(msg) {
        consume_reply_token(token_id, dest_slot);
        return u64::MAX - 3;
    }

    // إيقاظ الخادم + تعليق العميل
    sched::block_current_task();
    // نافذة Lost-Wakeup: إن استيقظنا قبل switch_to_task، فالرد وصل بالفعل
    let already_replied = !MAILBOXES[caller_slot].is_empty();
    if already_replied {
        sched::wake_task(caller_slot);
    } else {
        sched::switch_to_task(dest_slot);
    }

    // قراءة الرد بعد الاستيقاظ
    if let Some(reply) = MAILBOXES[caller_slot].pop() {
        let w0 = if reply.len >= 8 {
            u64::from_le_bytes(reply.data[0..8].try_into().unwrap_or([0u8; 8]))
        } else { 0 };
        (reply.len as u64) | (w0 << 32)
    } else {
        0 // استيقظنا لكن لا رد — نُعيد 0 (شائع مع wakeup خارجي)
    }
}

// ── SYS_REPLY_RECV ───────────────────────────────────────────────────────────

/// sys_reply_recv(token_id, reply_ptr, reply_len) → (sender_pid<<32)|recv_len | u64::MAX
pub fn sys_reply_recv(token_id_raw: u64, reply_ptr: u64, reply_len: usize) -> u64 {
    let server_slot = sched::current_slot();

    // ── الخطوة 1: إرسال الرد إن طُلب ───────────────────────────────────
    if token_id_raw != u64::MAX && reply_ptr != 0 {
        if reply_len <= crate::ipc::MAX_MSG_LEN
        && vmm::validate_user_buffer(reply_ptr, reply_len, false) {
            let token_id = (token_id_raw >> 32) as u32;
            if let Some(caller_slot) = consume_reply_token(token_id, server_slot) {
                let server_pid = sched::current_pid();
                let mut reply_msg = IpcMessage::empty();
                reply_msg.sender_pid = server_pid;
                reply_msg.len = reply_len.min(crate::ipc::MAX_MSG_LEN);
                // SAFETY: `vmm::validate_user_buffer` verified readable user slice `[reply_ptr..reply_ptr + len)`.
                unsafe {
                    crate::mm::user_ptr::copy_from_user_slice(reply_ptr, &mut reply_msg.data[..reply_msg.len]);
                }
                let _ = MAILBOXES[caller_slot].push(reply_msg);
                sched::wake_task(caller_slot);
            }
        }
    }

    // ── الخطوة 2: انتظار طلب جديد (نفس منطق sys_recv) ──────────────────
    loop {
        if let Some(msg) = MAILBOXES[server_slot].pop() {
            let raw_sender = msg.sender_pid;
            let token_embedded = (raw_sender >> 32) as u32;
            return ((token_embedded as u64) << 32)
                | (msg.len as u64 & 0xFFFF_FFFF);
        }
        // لا رسائل — انتظر
        sched::block_current_task();
        let still_empty = MAILBOXES[server_slot].is_empty();
        if still_empty {
            sched::yield_now();
        } else {
            sched::wake_task(server_slot);
        }
    }
}

