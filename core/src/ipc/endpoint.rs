// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! # First-Class Kernel IPC Endpoint Objects (`EndpointObj`)
//!
//! يوفر هذا المحرك كائنات اتصال مستقلة عن العمليات (`EndpointObj`) بنمط seL4 / Fuchsia Zircon:
//! - مراجع مرجعية مستقلة (`send_refs` للكتابة، `recv_refs` للقراءة) مع كشف `-EPIPE` عند إغلاق النظير.
//! - وسوم قدرات غير قابلة للتزوير (`badge`) تُحقن من النواة عبر `SYS_CAP_MINT`.
//! - تمرير حتى `4` قدرات + حتى `4096` بايت لكل رسالة مع إسناد على الكومة (`Vec<u8>`) دون تضخيم المكدس.
//! - رموز رد ديناميكية أحادية الاستخدام (`REPLY_TABLE` غير مقيدة بـ 64 خانة) مع وراثة الأولوية (Priority Inheritance).

use alloc::{collections::VecDeque, vec::Vec};
use core::sync::atomic::{AtomicU64, Ordering};

use qet4_abi::errno;
use qet4_abi::syscall::{
    EVT_PEER_CLOSED, EVT_READABLE, IPC_OP_CALL, IPC_OP_RECV, IPC_OP_REPLY, IPC_OP_REPLY_RECV,
    IPC_OP_SEND, MAX_IPC_CAPS, MAX_IPC_DATA_BYTES, UserIpcMsg,
};
use qet4_cap::{
    CAP_GRANT, CAP_READ, CAP_WRITE, CSPACE_SIZE, CapType, Capability,
    cdt::{CapRef, cdt_close_slot, cdt_link_child, cdt_register_root},
};

use crate::mm::user_ptr::{copy_from_user_slice, copy_to_user_slice};
use crate::mm::vmm;
use crate::sched;
use crate::sync::SpinlockIrq;

/// الحد الأقصى لكائنات نقاط النهاية المستقلة في النواة
pub const MAX_ENDPOINTS: usize = 256;

/// عمق طابور الرسائل لكل نقطة نهاية قبل تطبيق الضغط الخلفي (Backpressure)
const MAX_EP_QUEUE: usize = 64;

/// الحد الأقصى للرموز النشطة المتزامنة للرد
const MAX_DYNAMIC_REPLY_TOKENS: usize = 4096;

#[derive(Clone, Copy)]
struct QueuedCap {
    cap: Capability,
    sender_slot: u16,
    sender_cap_idx: u16,
    moved: bool,
}

struct EndpointMsg {
    data: Vec<u8>,
    caps: [Option<QueuedCap>; MAX_IPC_CAPS],
    cap_count: u8,
    badge: u64,
    sender_pid: u64,
    reply_token: u64,
}

impl EndpointMsg {
    fn empty() -> Self {
        Self {
            data: Vec::new(),
            caps: [None; MAX_IPC_CAPS],
            cap_count: 0,
            badge: 0,
            sender_pid: 0,
            reply_token: 0,
        }
    }
}

struct EndpointState {
    active: bool,
    send_refs: u32,
    recv_refs: u32,
    queue: VecDeque<EndpointMsg>,
    recv_waiters: VecDeque<u16>,
    send_waiters: VecDeque<u16>,
    waitsets: Vec<(u16, u64)>,
}

impl EndpointState {
    const fn new() -> Self {
        Self {
            active: false,
            send_refs: 0,
            recv_refs: 0,
            queue: VecDeque::new(),
            recv_waiters: VecDeque::new(),
            send_waiters: VecDeque::new(),
            waitsets: Vec::new(),
        }
    }

    fn reset(&mut self) {
        self.active = false;
        self.send_refs = 0;
        self.recv_refs = 0;
        self.queue.clear();
        self.recv_waiters.clear();
        self.send_waiters.clear();
        self.waitsets.clear();
    }

    fn push_waiter(q: &mut VecDeque<u16>, slot: usize) {
        let s = slot as u16;
        if !q.contains(&s) {
            q.push_back(s);
        }
    }

    fn remove_waiter(q: &mut VecDeque<u16>, slot: usize) {
        let s = slot as u16;
        if let Some(pos) = q.iter().position(|&v| v == s) {
            q.remove(pos);
        }
    }

    fn snapshot_waitsets(&self, out: &mut [(u16, u64); 16]) -> usize {
        let mut n = 0usize;
        for &(ws_id, key) in self.waitsets.iter() {
            if n < out.len() {
                out[n] = (ws_id, key);
                n += 1;
            }
        }
        n
    }
}

static ENDPOINTS: [SpinlockIrq<EndpointState>; MAX_ENDPOINTS] = {
    const INIT: SpinlockIrq<EndpointState> = SpinlockIrq::new(EndpointState::new());
    [INIT; MAX_ENDPOINTS]
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReplyState {
    Free,
    Waiting,
    Replied,
    PeerClosed,
}

struct ReplySlot {
    id: u64,
    caller_slot: usize,
    server_slot: usize,
    ep_id: usize,
    caller_prio: u8,
    state: ReplyState,
    reply: Option<EndpointMsg>,
}

impl ReplySlot {
    fn free_slot() -> Self {
        Self {
            id: 0,
            caller_slot: usize::MAX,
            server_slot: usize::MAX,
            ep_id: usize::MAX,
            caller_prio: 8,
            state: ReplyState::Free,
            reply: None,
        }
    }
}

struct ReplyTable {
    slots: Vec<ReplySlot>,
    next_gen: u64,
}

impl ReplyTable {
    const fn new() -> Self {
        Self {
            slots: Vec::new(),
            next_gen: 1,
        }
    }

    fn find_by_id_mut(&mut self, token_id: u64) -> Option<usize> {
        if token_id == 0 {
            return None;
        }
        let idx = (token_id & 0xFFFF_FFFF) as usize;
        let slot = self.slots.get(idx)?;
        if slot.state != ReplyState::Free && slot.id == token_id {
            Some(idx)
        } else {
            None
        }
    }
}

static REPLY_TABLE: SpinlockIrq<ReplyTable> = SpinlockIrq::new(ReplyTable::new());
static NEXT_TOKEN_GEN: AtomicU64 = AtomicU64::new(1);

fn alloc_reply_token(caller_slot: usize, caller_prio: u8, ep_id: usize) -> Option<u64> {
    let gen = NEXT_TOKEN_GEN.fetch_add(1, Ordering::Relaxed);
    let mut tbl = REPLY_TABLE.lock();
    let idx = if let Some(pos) = tbl.slots.iter().position(|s| s.state == ReplyState::Free) {
        pos
    } else {
        if tbl.slots.len() >= MAX_DYNAMIC_REPLY_TOKENS {
            return None;
        }
        let pos = tbl.slots.len();
        tbl.slots.push(ReplySlot::free_slot());
        pos
    };
    let gen_nonzero = (gen | 1).wrapping_add(tbl.next_gen);
    tbl.next_gen = tbl.next_gen.wrapping_add(1);
    let token_id = ((gen_nonzero & 0xFFFF_FFFF) << 32) | (idx as u64 & 0xFFFF_FFFF);
    let entry = &mut tbl.slots[idx];
    entry.id = token_id;
    entry.caller_slot = caller_slot;
    entry.server_slot = usize::MAX;
    entry.ep_id = ep_id;
    entry.caller_prio = caller_prio;
    entry.state = ReplyState::Waiting;
    entry.reply = None;
    Some(token_id)
}

fn abort_reply_token(token_id: u64) {
    let dropped_reply = {
        let mut tbl = REPLY_TABLE.lock();
        if let Some(idx) = tbl.find_by_id_mut(token_id) {
            let old = tbl.slots[idx].reply.take();
            tbl.slots[idx] = ReplySlot::free_slot();
            old
        } else {
            None
        }
    };
    if let Some(msg) = dropped_reply {
        cleanup_dropped_msg(msg);
    }
}

fn claim_reply_on_recv(token_id: u64, server_slot: usize) -> u8 {
    let mut tbl = REPLY_TABLE.lock();
    if let Some(idx) = tbl.find_by_id_mut(token_id) {
        let entry = &mut tbl.slots[idx];
        if entry.state == ReplyState::Waiting {
            entry.server_slot = server_slot;
            return entry.caller_prio;
        }
    }
    14
}

enum ReplyPoll {
    StillWaiting,
    Replied(EndpointMsg),
    PeerClosed,
}

fn poll_reply_token(token_id: u64) -> ReplyPoll {
    let mut tbl = REPLY_TABLE.lock();
    let Some(idx) = tbl.find_by_id_mut(token_id) else {
        return ReplyPoll::PeerClosed;
    };
    let entry = &mut tbl.slots[idx];
    match entry.state {
        ReplyState::Waiting => ReplyPoll::StillWaiting,
        ReplyState::Replied => {
            let msg = entry.reply.take().unwrap_or_else(EndpointMsg::empty);
            *entry = ReplySlot::free_slot();
            ReplyPoll::Replied(msg)
        }
        ReplyState::PeerClosed | ReplyState::Free => {
            *entry = ReplySlot::free_slot();
            ReplyPoll::PeerClosed
        }
    }
}

fn complete_reply_token(token_id: u64, server_slot: usize, reply_msg: EndpointMsg) -> Result<usize, (u64, EndpointMsg)> {
    let mut tbl = REPLY_TABLE.lock();
    let Some(idx) = tbl.find_by_id_mut(token_id) else {
        return Err((errno::err(errno::EINVAL), reply_msg));
    };
    let entry = &mut tbl.slots[idx];
    if entry.state != ReplyState::Waiting {
        return Err((errno::err(errno::EPIPE), reply_msg));
    }
    if entry.server_slot != usize::MAX && entry.server_slot != server_slot {
        return Err((errno::err(errno::EPERM), reply_msg));
    }
    entry.state = ReplyState::Replied;
    entry.reply = Some(reply_msg);
    Ok(entry.caller_slot)
}

fn fail_reply_tokens_bulk(token_ids: &[u64], to_wake: &mut [u16; 32], wake_count: &mut usize) {
    if token_ids.is_empty() {
        return;
    }
    let mut tbl = REPLY_TABLE.lock();
    for &tid in token_ids {
        if tid == 0 {
            continue;
        }
        if let Some(idx) = tbl.find_by_id_mut(tid) {
            let entry = &mut tbl.slots[idx];
            if entry.state == ReplyState::Waiting {
                entry.state = ReplyState::PeerClosed;
                if entry.caller_slot < sched::task::MAX_TASKS && *wake_count < to_wake.len() {
                    to_wake[*wake_count] = entry.caller_slot as u16;
                    *wake_count += 1;
                }
            }
        }
    }
}

fn cleanup_dropped_msg(mut msg: EndpointMsg) {
    let count = (msg.cap_count as usize).min(MAX_IPC_CAPS);
    for slot_opt in msg.caps[..count].iter_mut() {
        if let Some(qc) = slot_opt.take() {
            if qc.cap.cap_type == CapType::EndpointObj {
                on_cap_removed(qc.cap.target as usize, qc.cap.rights);
            }
        }
    }
}

fn read_user_ipc_msg(ptr: u64) -> Result<UserIpcMsg, u64> {
    let sz = core::mem::size_of::<UserIpcMsg>();
    if ptr == 0 || (ptr & 7) != 0 || !vmm::validate_user_buffer(ptr, sz, false) {
        return Err(errno::err(errno::EFAULT));
    }
    let mut msg = UserIpcMsg::zeroed();
    // SAFETY: `vmm::validate_user_buffer` verified mapped readable user range `[ptr..ptr + 80)` and 8-byte alignment.
    unsafe {
        let dst = core::slice::from_raw_parts_mut(&mut msg as *mut UserIpcMsg as *mut u8, sz);
        copy_from_user_slice(ptr, dst);
    }
    Ok(msg)
}

fn write_user_ipc_msg(ptr: u64, msg: &UserIpcMsg) -> Result<(), u64> {
    let sz = core::mem::size_of::<UserIpcMsg>();
    if ptr == 0 || (ptr & 7) != 0 || !vmm::validate_user_buffer(ptr, sz, true) {
        return Err(errno::err(errno::EFAULT));
    }
    // SAFETY: `vmm::validate_user_buffer` verified mapped writable user range `[ptr..ptr + 80)` and 8-byte alignment.
    unsafe {
        let src = core::slice::from_raw_parts(msg as *const UserIpcMsg as *const u8, sz);
        copy_to_user_slice(ptr, src);
    }
    Ok(())
}

fn prepare_outgoing_caps(
    caller_slot: usize,
    raw_caps: &[u64; MAX_IPC_CAPS],
    cap_count: u8,
) -> Result<[Option<QueuedCap>; MAX_IPC_CAPS], u64> {
    let n = cap_count as usize;
    if n > MAX_IPC_CAPS {
        return Err(errno::err(errno::EINVAL));
    }
    let mut out: [Option<QueuedCap>; MAX_IPC_CAPS] = [None; MAX_IPC_CAPS];
    if n == 0 {
        return Ok(out);
    }

    let res = sched::with_sched(|st| -> Result<(), u64> {
        let Some(t) = st.task_mut(caller_slot) else {
            return Err(errno::err(errno::ESRCH));
        };
        for i in 0..n {
            let cap_slot = raw_caps[i] as usize;
            if cap_slot >= CSPACE_SIZE {
                return Err(errno::err(errno::EBADF));
            }
            let Some(orig) = t.caps.get(cap_slot).copied() else {
                return Err(errno::err(errno::EBADF));
            };
            let moved = !orig.has_rights(CAP_GRANT);
            if moved {
                for j in 0..i {
                    if raw_caps[j] as usize == cap_slot {
                        return Err(errno::err(errno::EINVAL));
                    }
                }
            }
            let cap_copy = orig
                .derive(orig.rights)
                .map_err(|_| errno::err(errno::EACCES))?;
            out[i] = Some(QueuedCap {
                cap: cap_copy,
                sender_slot: caller_slot as u16,
                sender_cap_idx: cap_slot as u16,
                moved,
            });
        }
        // Phase 2 (all-or-nothing): remove moved capabilities without CAP_GRANT.
        for qc_opt in out[..n].iter() {
            if let Some(qc) = qc_opt {
                if qc.moved {
                    let s = qc.sender_cap_idx as usize;
                    t.caps.revoke_slot(s);
                    cdt_close_slot(CapRef {
                        task_slot: caller_slot,
                        cap_slot: s,
                    });
                }
            }
        }
        Ok(())
    });

    if let Err(e) = res {
        return Err(e);
    }

    // Increment refcounts outside SCHED_STATE for newly duplicated EndpointObj caps.
    for qc_opt in out[..n].iter() {
        if let Some(qc) = qc_opt {
            if !qc.moved && qc.cap.cap_type == CapType::EndpointObj {
                on_cap_added(qc.cap.target as usize, qc.cap.rights);
            }
        }
    }
    Ok(out)
}

fn rollback_outgoing_caps(caller_slot: usize, caps: &mut [Option<QueuedCap>; MAX_IPC_CAPS], cap_count: u8) {
    let n = (cap_count as usize).min(MAX_IPC_CAPS);
    let mut dec_refs: [(usize, u8); MAX_IPC_CAPS] = [(usize::MAX, 0); MAX_IPC_CAPS];
    let mut dec_count = 0usize;

    sched::with_sched(|st| {
        for slot_opt in caps[..n].iter_mut() {
            if let Some(qc) = slot_opt.take() {
                if qc.moved {
                    if let Some(t) = st.task_mut(caller_slot) {
                        if let Ok(new_idx) = t.caps.grant(qc.cap) {
                            cdt_register_root(CapRef {
                                task_slot: caller_slot,
                                cap_slot: new_idx,
                            });
                            continue;
                        }
                    }
                    if qc.cap.cap_type == CapType::EndpointObj {
                        dec_refs[dec_count] = (qc.cap.target as usize, qc.cap.rights);
                        dec_count += 1;
                    }
                } else if qc.cap.cap_type == CapType::EndpointObj {
                    dec_refs[dec_count] = (qc.cap.target as usize, qc.cap.rights);
                    dec_count += 1;
                }
            }
        }
    });

    for &(ep_id, rights) in &dec_refs[..dec_count] {
        on_cap_removed(ep_id, rights);
    }
}

fn deliver_incoming_caps(
    recv_slot: usize,
    caps: &mut [Option<QueuedCap>; MAX_IPC_CAPS],
    cap_count: u8,
) -> ([u64; MAX_IPC_CAPS], u8) {
    let n = (cap_count as usize).min(MAX_IPC_CAPS);
    let mut out_slots = [u64::MAX; MAX_IPC_CAPS];
    let mut delivered = 0u8;
    if n == 0 {
        return (out_slots, 0);
    }

    let mut dropped_eps: [(usize, u8); MAX_IPC_CAPS] = [(usize::MAX, 0); MAX_IPC_CAPS];
    let mut dropped_count = 0usize;
    let mut shm_grants: [usize; MAX_IPC_CAPS] = [usize::MAX; MAX_IPC_CAPS];
    let mut shm_count = 0usize;

    sched::with_sched(|st| {
        for qc_opt in caps[..n].iter_mut() {
            let Some(qc) = qc_opt.take() else { continue; };
            let sender_slot = qc.sender_slot as usize;
            let can_link = !qc.moved
                && st.is_alive(sender_slot)
                && st.task(sender_slot).and_then(|s| s.caps.get(qc.sender_cap_idx as usize)).is_some();

            let granted_idx = match st.task_mut(recv_slot) {
                Some(t) => {
                    if can_link {
                        t.caps.grant_derived(qc.cap, qc.sender_cap_idx).ok()
                    } else {
                        t.caps.grant(qc.cap).ok()
                    }
                }
                None => None,
            };
            if let Some(new_idx) = granted_idx {
                if can_link {
                    cdt_link_child(
                        CapRef {
                            task_slot: sender_slot,
                            cap_slot: qc.sender_cap_idx as usize,
                        },
                        CapRef {
                            task_slot: recv_slot,
                            cap_slot: new_idx,
                        },
                    );
                } else {
                    cdt_register_root(CapRef {
                        task_slot: recv_slot,
                        cap_slot: new_idx,
                    });
                }
                if qc.cap.cap_type == CapType::ShmHandle {
                    shm_grants[shm_count] = qc.cap.target as usize;
                    shm_count += 1;
                }
                out_slots[delivered as usize] = new_idx as u64;
                delivered += 1;
            } else if qc.cap.cap_type == CapType::EndpointObj {
                dropped_eps[dropped_count] = (qc.cap.target as usize, qc.cap.rights);
                dropped_count += 1;
            }
        }
    });

    for &shm_id in &shm_grants[..shm_count] {
        crate::mm::shm::shm_grant_slot(shm_id, recv_slot);
    }
    for &(ep_id, rights) in &dropped_eps[..dropped_count] {
        on_cap_removed(ep_id, rights);
    }

    (out_slots, delivered)
}

fn build_msg_from_user(
    caller_slot: usize,
    user_msg: &UserIpcMsg,
    badge: u64,
    sender_pid: u64,
    reply_token: u64,
) -> Result<EndpointMsg, u64> {
    let data_len = user_msg.data_len as usize;
    if data_len > MAX_IPC_DATA_BYTES {
        return Err(errno::err(errno::EMSGSIZE));
    }
    if user_msg.cap_count as usize > MAX_IPC_CAPS {
        return Err(errno::err(errno::EINVAL));
    }
    if data_len > 0 && !vmm::validate_user_buffer(user_msg.data_ptr, data_len, false) {
        return Err(errno::err(errno::EFAULT));
    }

    let mut data = Vec::new();
    if data_len > 0 {
        if data.try_reserve_exact(data_len).is_err() {
            return Err(errno::err(errno::ENOMEM));
        }
        data.resize(data_len, 0);
        // SAFETY: `vmm::validate_user_buffer` verified mapped readable user slice `[data_ptr..data_ptr + data_len)`.
        unsafe {
            copy_from_user_slice(user_msg.data_ptr, &mut data);
        }
    }

    let caps = prepare_outgoing_caps(caller_slot, &user_msg.caps, user_msg.cap_count)?;
    Ok(EndpointMsg {
        data,
        caps,
        cap_count: user_msg.cap_count,
        badge,
        sender_pid,
        reply_token,
    })
}

fn deliver_msg_to_user(
    recv_slot: usize,
    recv_msg_ptr: u64,
    mut recv_hdr: UserIpcMsg,
    mut msg: EndpointMsg,
    assigned_reply_token: u64,
) -> Result<(), u64> {
    let msg_len = msg.data.len();
    let cap = recv_hdr.data_cap as usize;
    if msg_len > cap {
        cleanup_dropped_msg(msg);
        return Err(errno::err(errno::EMSGSIZE));
    }
    if msg_len > 0 && !vmm::validate_user_buffer(recv_hdr.data_ptr, msg_len, true) {
        cleanup_dropped_msg(msg);
        return Err(errno::err(errno::EFAULT));
    }
    if msg_len > 0 {
        // SAFETY: `vmm::validate_user_buffer` verified mapped writable user slice `[data_ptr..data_ptr + msg_len)`.
        unsafe {
            copy_to_user_slice(recv_hdr.data_ptr, &msg.data);
        }
    }

    let (cap_slots, cap_count) = deliver_incoming_caps(recv_slot, &mut msg.caps, msg.cap_count);
    recv_hdr.data_len = msg_len as u32;
    recv_hdr.caps = cap_slots;
    recv_hdr.cap_count = cap_count;
    recv_hdr.badge = msg.badge;
    recv_hdr.sender_pid = msg.sender_pid;
    recv_hdr.reply_token = assigned_reply_token;

    write_user_ipc_msg(recv_msg_ptr, &recv_hdr)
}

pub(crate) fn on_cap_added(ep_id: usize, rights: u8) {
    if ep_id >= MAX_ENDPOINTS {
        return;
    }
    let mut ep = ENDPOINTS[ep_id].lock();
    if !ep.active {
        return;
    }
    if (rights & CAP_WRITE) != 0 {
        ep.send_refs = ep.send_refs.saturating_add(1);
    }
    if (rights & CAP_READ) != 0 {
        ep.recv_refs = ep.recv_refs.saturating_add(1);
    }
}

pub(crate) fn on_cap_removed(ep_id: usize, rights: u8) {
    if ep_id >= MAX_ENDPOINTS {
        return;
    }
    let mut to_wake: [u16; 32] = [u16::MAX; 32];
    let mut wake_count = 0usize;
    let mut dropped_msgs: VecDeque<EndpointMsg> = VecDeque::new();
    let mut waitsets: [(u16, u64); 16] = [(u16::MAX, 0); 16];
    let mut ws_count = 0usize;
    let mut closed_mask = 0u32;

    {
        let mut ep = ENDPOINTS[ep_id].lock();
        if !ep.active {
            return;
        }
        if (rights & CAP_WRITE) != 0 {
            ep.send_refs = ep.send_refs.saturating_sub(1);
            if ep.send_refs == 0 {
                while let Some(w) = ep.recv_waiters.pop_front() {
                    if wake_count < to_wake.len() {
                        to_wake[wake_count] = w;
                        wake_count += 1;
                    }
                }
                closed_mask |= EVT_PEER_CLOSED;
            }
        }
        if (rights & CAP_READ) != 0 {
            ep.recv_refs = ep.recv_refs.saturating_sub(1);
            if ep.recv_refs == 0 {
                while let Some(w) = ep.send_waiters.pop_front() {
                    if wake_count < to_wake.len() {
                        to_wake[wake_count] = w;
                        wake_count += 1;
                    }
                }
                core::mem::swap(&mut dropped_msgs, &mut ep.queue);
                closed_mask |= EVT_PEER_CLOSED;
            }
        }
        if closed_mask != 0 {
            ws_count = ep.snapshot_waitsets(&mut waitsets);
        }
        if ep.send_refs == 0 && ep.recv_refs == 0 && ep.queue.is_empty() {
            ep.reset();
        }
    }

    let mut fail_batch = [0u64; 16];
    let mut fail_n = 0usize;
    for msg in dropped_msgs.iter() {
        if msg.reply_token != 0 {
            fail_batch[fail_n] = msg.reply_token;
            fail_n += 1;
            if fail_n == fail_batch.len() {
                fail_reply_tokens_bulk(&fail_batch, &mut to_wake, &mut wake_count);
                fail_n = 0;
            }
        }
    }
    if fail_n > 0 {
        fail_reply_tokens_bulk(&fail_batch[..fail_n], &mut to_wake, &mut wake_count);
    }
    while let Some(msg) = dropped_msgs.pop_front() {
        cleanup_dropped_msg(msg);
    }
    for &w in &to_wake[..wake_count] {
        if (w as usize) < sched::task::MAX_TASKS {
            sched::wake_task(w as usize);
        }
    }
    if closed_mask != 0 {
        for &(ws_id, key) in &waitsets[..ws_count] {
            crate::ipc::waitset::notify_endpoint_event(
                ws_id as usize,
                key,
                closed_mask,
                ep_id as u64,
            );
        }
    }
}

/// Attach a `Waitset` watcher onto an `EndpointObj`; returns `(readable_now, peer_closed_now)`
pub fn attach_waitset(ep_id: usize, ws_id: usize, key: u64) -> Result<(bool, bool), u64> {
    if ep_id >= MAX_ENDPOINTS {
        return Err(errno::err(errno::EBADF));
    }
    let mut ep = ENDPOINTS[ep_id].lock();
    if !ep.active {
        return Err(errno::err(errno::EPIPE));
    }
    let ws = ws_id as u16;
    if let Some(existing) = ep.waitsets.iter_mut().find(|entry| entry.0 == ws) {
        existing.1 = key;
    } else {
        let _ = ep.waitsets.try_reserve(1);
        ep.waitsets.push((ws, key));
    }
    let readable = !ep.queue.is_empty();
    let closed = ep.send_refs == 0 || ep.recv_refs == 0;
    Ok((readable, closed))
}

pub fn detach_waitset(ep_id: usize, ws_id: usize) {
    if ep_id >= MAX_ENDPOINTS {
        return;
    }
    let mut ep = ENDPOINTS[ep_id].lock();
    let ws = ws_id as u16;
    if let Some(pos) = ep.waitsets.iter().position(|entry| entry.0 == ws) {
        ep.waitsets.remove(pos);
    }
}

/// Reclaim all `EndpointObj` references and pending reply tokens belonging to a dying process.
pub fn reap_task_endpoints(slot: usize) {
    // 1. Drain any `EndpointObj` capabilities held by `slot` under `SCHED_STATE.lock()`.
    let mut closed_eps: [(usize, u8); 16] = [(usize::MAX, 0); 16];
    let mut overflow_eps: Vec<(usize, u8)> = Vec::new();
    let mut n_closed = 0usize;

    sched::with_sched(|st| {
        if let Some(t) = st.task_mut(slot) {
            for idx in 0..CSPACE_SIZE {
                if let Some(c) = t.caps.get(idx).copied() {
                    if c.cap_type == CapType::EndpointObj {
                        t.caps.revoke_slot(idx);
                        cdt_close_slot(CapRef {
                            task_slot: slot,
                            cap_slot: idx,
                        });
                        if n_closed < closed_eps.len() {
                            closed_eps[n_closed] = (c.target as usize, c.rights);
                            n_closed += 1;
                        } else {
                            let _ = overflow_eps.try_reserve(1);
                            overflow_eps.push((c.target as usize, c.rights));
                        }
                    }
                }
            }
        }
    });

    // 2. Abort/fail pending reply tokens in `REPLY_TABLE`.
    let mut to_wake: [u16; 32] = [u16::MAX; 32];
    let mut wake_count = 0usize;
    let mut dropped_replies: Vec<EndpointMsg> = Vec::new();
    {
        let mut tbl = REPLY_TABLE.lock();
        for entry in tbl.slots.iter_mut() {
            if entry.state == ReplyState::Free {
                continue;
            }
            if entry.caller_slot == slot {
                if let Some(msg) = entry.reply.take() {
                    dropped_replies.push(msg);
                }
                *entry = ReplySlot::free_slot();
            } else if entry.server_slot == slot && entry.state == ReplyState::Waiting {
                entry.state = ReplyState::PeerClosed;
                if entry.caller_slot < sched::task::MAX_TASKS && wake_count < to_wake.len() {
                    to_wake[wake_count] = entry.caller_slot as u16;
                    wake_count += 1;
                }
            }
        }
    }
    for msg in dropped_replies {
        cleanup_dropped_msg(msg);
    }
    for &w in &to_wake[..wake_count] {
        sched::wake_task(w as usize);
    }

    // 3. Decrement `send_refs` / `recv_refs` on affected endpoints (outside other locks).
    for &(ep_id, rights) in &closed_eps[..n_closed] {
        on_cap_removed(ep_id, rights);
    }
    for (ep_id, rights) in overflow_eps {
        on_cap_removed(ep_id, rights);
    }

    // 4. Scrub stale waiter slot if dying task blocked without closing wait lists.
    for ep_lock in ENDPOINTS.iter() {
        let mut ep = ep_lock.lock();
        if ep.active {
            EndpointState::remove_waiter(&mut ep.recv_waiters, slot);
            EndpointState::remove_waiter(&mut ep.send_waiters, slot);
        }
    }
}

/// `SYS_EP_CREATE () -> cap_slot | errno`
pub fn sys_ep_create() -> u64 {
    let caller_slot = sched::current_slot();
    let mut ep_id_opt = None;
    for (idx, ep_lock) in ENDPOINTS.iter().enumerate() {
        let mut ep = ep_lock.lock();
        if !ep.active {
            ep.reset();
            ep.active = true;
            ep.send_refs = 1;
            ep.recv_refs = 1;
            ep_id_opt = Some(idx);
            break;
        }
    }
    let Some(ep_id) = ep_id_opt else {
        return errno::err(errno::ENOMEM);
    };

    let cap = Capability::new(CapType::EndpointObj, ep_id as u64, CAP_READ | CAP_WRITE | CAP_GRANT);
    let granted = sched::with_sched(|st| {
        st.task_mut(caller_slot)
            .and_then(|t| t.caps.grant(cap).ok())
    });
    match granted {
        Some(cap_slot) => {
            sched::with_sched(|_| {
                cdt_register_root(CapRef {
                    task_slot: caller_slot,
                    cap_slot,
                });
            });
            cap_slot as u64
        }
        None => {
            ENDPOINTS[ep_id].lock().reset();
            errno::err(errno::ENOSPC)
        }
    }
}

/// `SYS_CAP_MINT (src_cap_slot, target_pid, new_rights, badge) -> cap_slot | errno`
pub fn sys_cap_mint(src_cap_slot: u64, target_pid: u64, new_rights_raw: u64, badge: u64) -> u64 {
    let allowed_mask = (CAP_READ | CAP_WRITE | CAP_GRANT) as u64;
    if (new_rights_raw & !allowed_mask) != 0 || src_cap_slot >= CSPACE_SIZE as u64 {
        return errno::err(errno::EINVAL);
    }
    let new_rights = new_rights_raw as u8;
    let caller_slot = sched::current_slot();

    let res = sched::with_sched(|st| -> Result<(Capability, usize), u64> {
        let orig = match st.task(caller_slot).and_then(|t| t.caps.get(src_cap_slot as usize)) {
            Some(c) => *c,
            None => return Err(errno::err(errno::EBADF)),
        };
        if !orig.has_rights(CAP_GRANT) {
            return Err(errno::err(errno::EACCES));
        }
        let derived = orig
            .derive_mint(new_rights, badge)
            .map_err(|_| errno::err(errno::EACCES))?;
        let dest_slot = if target_pid == 0 {
            caller_slot
        } else {
            match st.find_slot(target_pid).filter(|&s| st.is_alive(s)) {
                Some(s) => s,
                None => return Err(errno::err(errno::ESRCH)),
            }
        };
        let new_idx = match st
            .task_mut(dest_slot)
            .ok_or_else(|| errno::err(errno::ESRCH))?
            .caps
            .grant_derived(derived, src_cap_slot as u16)
        {
            Ok(i) => i,
            Err(_) => return Err(errno::err(errno::ENOSPC)),
        };
        cdt_link_child(
            CapRef {
                task_slot: caller_slot,
                cap_slot: src_cap_slot as usize,
            },
            CapRef {
                task_slot: dest_slot,
                cap_slot: new_idx,
            },
        );
        Ok((derived, new_idx))
    });

    match res {
        Ok((derived, new_idx)) => {
            if derived.cap_type == CapType::EndpointObj {
                on_cap_added(derived.target as usize, derived.rights);
            }
            new_idx as u64
        }
        Err(e) => e,
    }
}

/// `SYS_CAP_CLOSE (cap_slot) -> 0 | errno`
pub fn sys_cap_close(cap_slot_raw: u64) -> u64 {
    if cap_slot_raw >= CSPACE_SIZE as u64 {
        return errno::err(errno::EBADF);
    }
    let cap_slot = cap_slot_raw as usize;
    let caller_slot = sched::current_slot();

    let closed_cap = sched::with_sched(|st| -> Option<Capability> {
        let t = st.task_mut(caller_slot)?;
        let cap = t.caps.get(cap_slot).copied()?;
        t.caps.revoke_slot(cap_slot);
        cdt_close_slot(CapRef {
            task_slot: caller_slot,
            cap_slot,
        });
        Some(cap)
    });

    match closed_cap {
        Some(cap) => {
            if cap.cap_type == CapType::EndpointObj {
                on_cap_removed(cap.target as usize, cap.rights);
            }
            0
        }
        None => errno::err(errno::EBADF),
    }
}

fn lookup_endpoint_cap(caller_slot: usize, ep_cap_slot: u64, required_rights: u8) -> Result<(usize, u64, u64, u8), u64> {
    if ep_cap_slot >= CSPACE_SIZE as u64 {
        return Err(errno::err(errno::EBADF));
    }
    sched::with_sched(|st| {
        let t = st.task(caller_slot).ok_or_else(|| errno::err(errno::ESRCH))?;
        let cap = t
            .caps
            .get(ep_cap_slot as usize)
            .ok_or_else(|| errno::err(errno::EBADF))?;
        if cap.cap_type != CapType::EndpointObj {
            return Err(errno::err(errno::EBADF));
        }
        if !cap.has_rights(required_rights) {
            return Err(errno::err(errno::EACCES));
        }
        Ok((cap.target as usize, cap.badge, t.pid, t.priority))
    })
}

fn enqueue_ep_msg(
    caller_slot: usize,
    ep_id: usize,
    mut msg_opt: Option<EndpointMsg>,
    caller_prio_donate: Option<u8>,
) -> Result<(), (u64, EndpointMsg)> {
    if ep_id >= MAX_ENDPOINTS {
        return Err((errno::err(errno::EBADF), msg_opt.unwrap_or_else(EndpointMsg::empty)));
    }
    loop {
        let mut wake_recv: Option<usize> = None;
        let mut waitsets: [(u16, u64); 16] = [(u16::MAX, 0); 16];
        let mut ws_count = 0usize;
        let mut pushed = false;
        let mut peer_closed = false;

        {
            let mut ep = ENDPOINTS[ep_id].lock();
            if !ep.active || ep.recv_refs == 0 {
                EndpointState::remove_waiter(&mut ep.send_waiters, caller_slot);
                peer_closed = true;
            } else if ep.queue.len() < MAX_EP_QUEUE {
                EndpointState::remove_waiter(&mut ep.send_waiters, caller_slot);
                if let Some(m) = msg_opt.take() {
                    ep.queue.push_back(m);
                }
                wake_recv = ep.recv_waiters.pop_front().map(|s| s as usize);
                ws_count = ep.snapshot_waitsets(&mut waitsets);
                pushed = true;
            } else {
                EndpointState::push_waiter(&mut ep.send_waiters, caller_slot);
            }
        }

        if peer_closed {
            return Err((errno::err(errno::EPIPE), msg_opt.unwrap_or_else(EndpointMsg::empty)));
        }

        if pushed {
            if let Some(r_slot) = wake_recv {
                if let Some(prio) = caller_prio_donate {
                    sched::donate_priority(r_slot, prio);
                }
                sched::wake_task(r_slot);
            }
            for &(ws_id, key) in &waitsets[..ws_count] {
                crate::ipc::waitset::notify_endpoint_event(
                    ws_id as usize,
                    key,
                    EVT_READABLE,
                    ep_id as u64,
                );
            }
            return Ok(());
        }

        sched::block_current_task();
        let can_retry = {
            let ep = ENDPOINTS[ep_id].lock();
            !ep.active || ep.recv_refs == 0 || ep.queue.len() < MAX_EP_QUEUE
        };
        if can_retry {
            sched::wake_task(caller_slot);
        } else {
            sched::yield_now();
        }
    }
}

fn dequeue_ep_msg(
    server_slot: usize,
    ep_id: usize,
    timeout_ns: u64,
) -> Result<EndpointMsg, u64> {
    if ep_id >= MAX_ENDPOINTS {
        return Err(errno::err(errno::EBADF));
    }
    let deadline_ns = if timeout_ns > 0 {
        crate::platform::monotonic_ns().saturating_add(timeout_ns)
    } else {
        0
    };

    loop {
        let mut popped: Option<EndpointMsg> = None;
        let mut wake_sender: Option<usize> = None;
        let mut peer_closed = false;
        {
            let mut ep = ENDPOINTS[ep_id].lock();
            if !ep.active {
                EndpointState::remove_waiter(&mut ep.recv_waiters, server_slot);
                peer_closed = true;
            } else if let Some(m) = ep.queue.pop_front() {
                EndpointState::remove_waiter(&mut ep.recv_waiters, server_slot);
                wake_sender = ep.send_waiters.pop_front().map(|s| s as usize);
                popped = Some(m);
            } else if ep.send_refs == 0 {
                EndpointState::remove_waiter(&mut ep.recv_waiters, server_slot);
                peer_closed = true;
            } else {
                EndpointState::push_waiter(&mut ep.recv_waiters, server_slot);
            }
        }

        if let Some(m) = popped {
            if let Some(s_slot) = wake_sender {
                sched::wake_task(s_slot);
            }
            if m.reply_token != 0 {
                let caller_prio = claim_reply_on_recv(m.reply_token, server_slot);
                sched::donate_priority(server_slot, caller_prio);
            }
            return Ok(m);
        }
        if peer_closed {
            return Err(errno::err(errno::EPIPE));
        }

        if deadline_ns != 0 {
            if !sched::sleep_until_ns(server_slot, deadline_ns) {
                // Deadline already reached; verify empty once more before returning ETIMEDOUT.
                let mut ep = ENDPOINTS[ep_id].lock();
                if let Some(m) = ep.queue.pop_front() {
                    EndpointState::remove_waiter(&mut ep.recv_waiters, server_slot);
                    let w = ep.send_waiters.pop_front().map(|s| s as usize);
                    drop(ep);
                    if let Some(s_slot) = w {
                        sched::wake_task(s_slot);
                    }
                    if m.reply_token != 0 {
                        let caller_prio = claim_reply_on_recv(m.reply_token, server_slot);
                        sched::donate_priority(server_slot, caller_prio);
                    }
                    return Ok(m);
                }
                EndpointState::remove_waiter(&mut ep.recv_waiters, server_slot);
                return Err(errno::err(errno::ETIMEDOUT));
            }
        } else {
            sched::block_current_task();
        }

        let ready_now = {
            let ep = ENDPOINTS[ep_id].lock();
            !ep.active || !ep.queue.is_empty() || ep.send_refs == 0
        };
        if ready_now {
            if deadline_ns != 0 {
                let _ = sched::consume_sleep_timed_out(server_slot);
            }
            sched::wake_task(server_slot);
        } else {
            sched::yield_now();
            if deadline_ns != 0 && sched::consume_sleep_timed_out(server_slot) {
                let mut ep = ENDPOINTS[ep_id].lock();
                if let Some(m) = ep.queue.pop_front() {
                    EndpointState::remove_waiter(&mut ep.recv_waiters, server_slot);
                    let w = ep.send_waiters.pop_front().map(|s| s as usize);
                    drop(ep);
                    if let Some(s_slot) = w {
                        sched::wake_task(s_slot);
                    }
                    if m.reply_token != 0 {
                        let caller_prio = claim_reply_on_recv(m.reply_token, server_slot);
                        sched::donate_priority(server_slot, caller_prio);
                    }
                    return Ok(m);
                }
                EndpointState::remove_waiter(&mut ep.recv_waiters, server_slot);
                return Err(errno::err(errno::ETIMEDOUT));
            }
        }
    }
}

fn op_send(caller_slot: usize, ep_cap_slot: u64, msg_ptr: u64) -> u64 {
    let (ep_id, badge, sender_pid, _) = match lookup_endpoint_cap(caller_slot, ep_cap_slot, CAP_WRITE) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let user_msg = match read_user_ipc_msg(msg_ptr) {
        Ok(m) => m,
        Err(e) => return e,
    };
    let msg = match build_msg_from_user(caller_slot, &user_msg, badge, sender_pid, 0) {
        Ok(m) => m,
        Err(e) => return e,
    };
    if let Err((e, mut failed)) = enqueue_ep_msg(caller_slot, ep_id, Some(msg), None) {
        rollback_outgoing_caps(caller_slot, &mut failed.caps, failed.cap_count);
        return e;
    }
    0
}

fn op_recv(caller_slot: usize, ep_cap_slot: u64, msg_ptr: u64, timeout_ns: u64) -> u64 {
    let (ep_id, _, _, _) = match lookup_endpoint_cap(caller_slot, ep_cap_slot, CAP_READ) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let recv_hdr = match read_user_ipc_msg(msg_ptr) {
        Ok(m) => m,
        Err(e) => return e,
    };
    let cap = recv_hdr.data_cap as usize;
    if cap > MAX_IPC_DATA_BYTES {
        return errno::err(errno::EMSGSIZE);
    }
    if cap > 0 && !vmm::validate_user_buffer(recv_hdr.data_ptr, cap, true) {
        return errno::err(errno::EFAULT);
    }
    let msg = match dequeue_ep_msg(caller_slot, ep_id, timeout_ns) {
        Ok(m) => m,
        Err(e) => return e,
    };
    let token = msg.reply_token;
    match deliver_msg_to_user(caller_slot, msg_ptr, recv_hdr, msg, token) {
        Ok(()) => 0,
        Err(e) => e,
    }
}

fn op_call(caller_slot: usize, ep_cap_slot: u64, send_ptr: u64, aux_recv_ptr: u64) -> u64 {
    let (ep_id, badge, sender_pid, caller_prio) = match lookup_endpoint_cap(caller_slot, ep_cap_slot, CAP_WRITE) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let send_msg = match read_user_ipc_msg(send_ptr) {
        Ok(m) => m,
        Err(e) => return e,
    };
    let recv_ptr = if aux_recv_ptr != 0 { aux_recv_ptr } else { send_ptr };
    let recv_hdr = match read_user_ipc_msg(recv_ptr) {
        Ok(m) => m,
        Err(e) => return e,
    };
    let recv_cap = recv_hdr.data_cap as usize;
    if recv_cap > MAX_IPC_DATA_BYTES {
        return errno::err(errno::EMSGSIZE);
    }
    if recv_cap > 0 && !vmm::validate_user_buffer(recv_hdr.data_ptr, recv_cap, true) {
        return errno::err(errno::EFAULT);
    }

    let Some(token_id) = alloc_reply_token(caller_slot, caller_prio, ep_id) else {
        return errno::err(errno::ENOMEM);
    };
    let msg = match build_msg_from_user(caller_slot, &send_msg, badge, sender_pid, token_id) {
        Ok(m) => m,
        Err(e) => {
            abort_reply_token(token_id);
            return e;
        }
    };
    if let Err((e, mut failed)) = enqueue_ep_msg(caller_slot, ep_id, Some(msg), Some(caller_prio)) {
        abort_reply_token(token_id);
        rollback_outgoing_caps(caller_slot, &mut failed.caps, failed.cap_count);
        return e;
    }

    loop {
        match poll_reply_token(token_id) {
            ReplyPoll::Replied(reply_msg) => {
                return match deliver_msg_to_user(caller_slot, recv_ptr, recv_hdr, reply_msg, 0) {
                    Ok(()) => 0,
                    Err(e) => e,
                };
            }
            ReplyPoll::PeerClosed => {
                return errno::err(errno::EPIPE);
            }
            ReplyPoll::StillWaiting => {}
        }

        sched::block_current_task();
        let ready = !matches!(peek_reply_state(token_id), Some(ReplyState::Waiting));
        if ready {
            sched::wake_task(caller_slot);
        } else {
            sched::yield_now();
        }
    }
}

fn peek_reply_state(token_id: u64) -> Option<ReplyState> {
    let tbl = REPLY_TABLE.lock();
    tbl.find_by_id_mut_ro(token_id).map(|idx| tbl.slots[idx].state)
}

impl ReplyTable {
    fn find_by_id_mut_ro(&self, token_id: u64) -> Option<usize> {
        if token_id == 0 {
            return None;
        }
        let idx = (token_id & 0xFFFF_FFFF) as usize;
        let slot = self.slots.get(idx)?;
        if slot.state != ReplyState::Free && slot.id == token_id {
            Some(idx)
        } else {
            None
        }
    }
}

fn op_reply(server_slot: usize, reply_ptr: u64) -> u64 {
    let server_pid = sched::current_pid();
    let user_msg = match read_user_ipc_msg(reply_ptr) {
        Ok(m) => m,
        Err(e) => return e,
    };
    if user_msg.reply_token == 0 {
        return errno::err(errno::EINVAL);
    }
    let reply_msg = match build_msg_from_user(server_slot, &user_msg, 0, server_pid, 0) {
        Ok(m) => m,
        Err(e) => return e,
    };
    match complete_reply_token(user_msg.reply_token, server_slot, reply_msg) {
        Ok(caller_slot) => {
            sched::restore_donated_priority(server_slot);
            sched::wake_task(caller_slot);
            0
        }
        Err((e, mut failed)) => {
            rollback_outgoing_caps(server_slot, &mut failed.caps, failed.cap_count);
            e
        }
    }
}

fn op_reply_recv(
    server_slot: usize,
    ep_cap_slot: u64,
    msg_ptr: u64,
    aux_recv_ptr: u64,
    timeout_ns: u64,
) -> u64 {
    if msg_ptr != 0 {
        let send_hdr = match read_user_ipc_msg(msg_ptr) {
            Ok(m) => m,
            Err(e) => return e,
        };
        if send_hdr.reply_token != 0 {
            let err = op_reply(server_slot, msg_ptr);
            if err != 0 {
                return err;
            }
        }
    }
    let recv_ptr = if aux_recv_ptr != 0 { aux_recv_ptr } else { msg_ptr };
    if recv_ptr == 0 {
        return errno::err(errno::EINVAL);
    }
    op_recv(server_slot, ep_cap_slot, recv_ptr, timeout_ns)
}

/// `SYS_IPC_OP (op, ep_cap_slot, msg_ptr, aux_msg_ptr, timeout_ns) -> 0 | errno`
pub fn sys_ipc_op(
    op: u64,
    ep_cap_slot: u64,
    msg_ptr: u64,
    aux_msg_ptr: u64,
    timeout_ns: u64,
) -> u64 {
    let caller_slot = sched::current_slot();
    match op {
        IPC_OP_SEND       => op_send(caller_slot, ep_cap_slot, msg_ptr),
        IPC_OP_RECV       => op_recv(caller_slot, ep_cap_slot, msg_ptr, timeout_ns),
        IPC_OP_CALL       => op_call(caller_slot, ep_cap_slot, msg_ptr, aux_msg_ptr),
        IPC_OP_REPLY      => op_reply(caller_slot, msg_ptr),
        IPC_OP_REPLY_RECV => op_reply_recv(caller_slot, ep_cap_slot, msg_ptr, aux_msg_ptr, timeout_ns),
        _ => errno::err(errno::EINVAL),
    }
}
