// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.


/// # Req #27: Hot-Swap Service Migration
///
/// يتيح للنواة تجميد منفذ IPC (Freeze)، ووضع رسائله الواردة في طابور مؤقت،
/// ثم نقل الخدمة لخادم جديد وإعادة إرسال الرسائل المجمدة (Migrate + Unfreeze).
/// المرجع: seL4 Checkpoint/Migration & L4Re Service Migration Protocol.

use crate::sync::SpinlockIrq;

// ── ثوابت ───────────────────────────────────────────────────────────────────

/// الحد الأقصى للمنافذ القابلة للتبديل الحار
pub const MAX_HOT_ENDPOINTS: usize = 8;

/// الحد الأقصى للرسائل المحجوزة أثناء التجميد
pub const HOT_QUEUE_SIZE: usize = 16;

// ── أنواع البيانات ───────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PortState {
    /// المنفذ نشط — الرسائل تُوصَّل فوراً
    Active,
    /// المنفذ مجمد — الرسائل تُخزَّن في الطابور المؤقت
    Frozen,
    /// المنفذ في طور النقل — ينتظر الانتقال للخادم الجديد
    Migrating,
}

/// رسالة محجوزة أثناء تجميد المنفذ
#[derive(Clone, Copy)]
pub struct HeldMessage {
    pub sender_pid:  u64,
    pub msg_a:       u64,
    pub msg_b:       u64,
    pub valid:       bool,
}

impl HeldMessage {
    const fn empty() -> Self {
        HeldMessage { sender_pid: 0, msg_a: 0, msg_b: 0, valid: false }
    }
}

/// منفذ IPC قابل للتبديل الحار
#[derive(Clone, Copy)]
pub struct HotSwappableEndpoint {
    /// معرّف المنفذ الفريد
    pub id: u64,
    /// حالة المنفذ الحالية
    pub state: PortState,
    /// طابور الرسائل المحجوزة
    pub holding_queue: [HeldMessage; HOT_QUEUE_SIZE],
    /// عدد الرسائل المحجوزة حالياً
    pub queue_len: usize,
    /// slot الخادم الحالي في جدول المهام
    pub current_server_slot: usize,
    /// هل هذا السجل مستخدم
    pub active: bool,
}

impl HotSwappableEndpoint {
    const fn empty() -> Self {
        HotSwappableEndpoint {
            id: 0,
            state: PortState::Active,
            holding_queue: [HeldMessage::empty(); HOT_QUEUE_SIZE],
            queue_len: 0,
            current_server_slot: 0,
            active: false,
        }
    }
}

// ── جدول المنافذ العالمي ─────────────────────────────────────────────────────

static HOT_ENDPOINTS: SpinlockIrq<[HotSwappableEndpoint; MAX_HOT_ENDPOINTS]> =
    SpinlockIrq::new([HotSwappableEndpoint::empty(); MAX_HOT_ENDPOINTS]);

static NEXT_EP_ID: core::sync::atomic::AtomicU64 =
    core::sync::atomic::AtomicU64::new(1);

// ── Syscalls ─────────────────────────────────────────────────────────────────

/// sys_port_freeze(ep_id) → 0=ok, u64::MAX=err
/// يجمد المنفذ: الرسائل الواردة بعد الآن تُخزَّن في الطابور
pub fn sys_port_freeze(ep_id: u64) -> u64 {
    let mut eps = HOT_ENDPOINTS.lock();
    for ep in eps.iter_mut() {
        if ep.active && ep.id == ep_id {
            if ep.state != PortState::Active {
                serial_log!("[hot_swap] freeze: ep {} already not Active\n", ep_id);
                return u64::MAX;
            }
            ep.state = PortState::Frozen;
            serial_log!("[hot_swap] ep {} FROZEN\n", ep_id);
            return 0;
        }
    }
    serial_log!("[hot_swap] freeze: ep {} not found\n", ep_id);
    u64::MAX
}

/// sys_port_migrate(ep_id, new_server_slot, shm_id) → 0=ok, u64::MAX=err
/// ينقل المنفذ لخادم جديد ثم يعيد إرسال الرسائل المحجوزة
pub fn sys_port_migrate(ep_id: u64, new_slot: usize, _shm_id: u64) -> u64 {
    // التحقق من أن new_slot ضمن نطاق جدول المهام
    if new_slot >= crate::sched::task::MAX_TASKS {
        serial_log!("[hot_swap] migrate: new_slot {} out of range\n", new_slot);
        return u64::MAX;
    }

    // التحقق من أن الخادم الجديد حي وليس ميتاً
    if !crate::sched::is_task_alive(new_slot) {
        serial_log!("[hot_swap] migrate: new_slot {} is dead/empty\n", new_slot);
        return u64::MAX;
    }

    let mut eps = HOT_ENDPOINTS.lock();
    for ep in eps.iter_mut() {
        if ep.active && ep.id == ep_id {
            if ep.state != PortState::Frozen {
                serial_log!("[hot_swap] migrate: ep {} not Frozen\n", ep_id);
                return u64::MAX;
            }
            ep.state = PortState::Migrating;
            ep.current_server_slot = new_slot;
            serial_log!("[hot_swap] ep {} MIGRATING → slot {}\n", ep_id, new_slot);
            return 0;
        }
    }
    u64::MAX
}

/// sys_port_unfreeze(ep_id) → 0=ok, u64::MAX=err
/// يرفع التجميد: يُرسل الرسائل المحجوزة ثم يعود للحالة Active
pub fn sys_port_unfreeze(ep_id: u64) -> u64 {
    let mut wake_slot: Option<usize> = None;
    {
        let mut eps = HOT_ENDPOINTS.lock();
        let mut found = false;
        for ep in eps.iter_mut() {
            if ep.active && ep.id == ep_id {
                let len = ep.queue_len;
                serial_log!("[hot_swap] ep {} UNFREEZE — draining {} messages\n", ep_id, len);
                let server_slot = ep.current_server_slot;
                ep.state = PortState::Active;
                let mut delivered = 0usize;
                for held in ep.holding_queue[..ep.queue_len].iter_mut() {
                    if held.valid {
                        let mut ipc_msg = crate::ipc::IpcMessage::empty();
                        ipc_msg.sender_pid = held.sender_pid;
                        ipc_msg.len = 16; // msg_a + msg_b = 8+8 بايت
                        ipc_msg.data[..8].copy_from_slice(&held.msg_a.to_le_bytes());
                        ipc_msg.data[8..16].copy_from_slice(&held.msg_b.to_le_bytes());
                        if crate::ipc::MAILBOXES[server_slot].push(ipc_msg) {
                            delivered += 1;
                        }
                        held.valid = false;
                    }
                }
                ep.queue_len = 0;
                serial_log!(
                    "[hot_swap] ep {} ACTIVE (server slot={}) — delivered {} msgs\n",
                    ep_id, server_slot, delivered
                );
                if delivered > 0 {
                    wake_slot = Some(server_slot);
                }
                found = true;
                break;
            }
        }
        if !found { return u64::MAX; }
    }
    if let Some(server_slot) = wake_slot {
        crate::sched::wake_task(server_slot);
    }
    0
}

/// تسجيل منفذ جديد قابل للتبديل — يُستدعى من sys_port_connect
pub fn register_hot_endpoint(server_slot: usize) -> Option<u64> {
    let mut eps = HOT_ENDPOINTS.lock();
    for ep in eps.iter_mut() {
        if !ep.active {
            let id = NEXT_EP_ID.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            *ep = HotSwappableEndpoint::empty();
            ep.id = id;
            ep.active = true;
            ep.current_server_slot = server_slot;
            ep.state = PortState::Active;
            return Some(id);
        }
    }
    None
}

/// حجز رسالة في طابور منفذ مجمد — يُستدعى من ipc dispatch
pub fn enqueue_frozen(ep_id: u64, sender_pid: u64, msg_a: u64, msg_b: u64) -> bool {
    let mut eps = HOT_ENDPOINTS.lock();
    for ep in eps.iter_mut() {
        if ep.active && ep.id == ep_id && ep.state == PortState::Frozen {
            if ep.queue_len < HOT_QUEUE_SIZE {
                let slot = ep.queue_len;
                ep.holding_queue[slot] = HeldMessage { sender_pid, msg_a, msg_b, valid: true };
                ep.queue_len += 1;
                return true;
            }
            serial_log!("[hot_swap] ep {} queue FULL — message dropped\n", ep_id);
            return false;
        }
    }
    false
}

/// نتيجة استعلام حالة منفذ Hot-Swap
#[derive(Clone, Copy, Debug)]
pub struct HotEndpointInfo {
    pub id:           u64,
    pub state:        PortState,
    pub server_slot:  usize,
    pub queued_msgs:  usize,
}

/// الاستعلام عن حالة منفذ Hot-Swap بمعرّفه — للاستخدام من syscall layer أو debug.
/// يُعيد `None` إذا لم يُعثر على المنفذ أو كان غير نشط.
pub fn query_hot_endpoint(ep_id: u64) -> Option<HotEndpointInfo> {
    let eps = HOT_ENDPOINTS.lock();
    for ep in eps.iter() {
        if ep.active && ep.id == ep_id {
            return Some(HotEndpointInfo {
                id:          ep.id,
                state:       ep.state,
                server_slot: ep.current_server_slot,
                queued_msgs: ep.queue_len,
            });
        }
    }
    None
}

/// إلغاء تسجيل منفذ Hot-Swap عند موت الخادم — يُستدعى من reap_task.
/// يُبطل السجل ويُفرّغ الطابور.
pub fn deregister_hot_endpoint(server_slot: usize) {
    let mut eps = HOT_ENDPOINTS.lock();
    for ep in eps.iter_mut() {
        if ep.active && ep.current_server_slot == server_slot {
            serial_log!(
                "[hot_swap] deregister ep {} (server slot={} died), {} msgs dropped\n",
                ep.id, server_slot, ep.queue_len
            );
            *ep = HotSwappableEndpoint::empty();
        }
    }
}

