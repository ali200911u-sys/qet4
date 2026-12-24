// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! # Multi-Source Async `Waitset` Multiplexer (`SYS_WAITSET_CREATE` / `SYS_WAITSET_CTL` / `SYS_WAITSET_WAIT`)
//!
//! يتيح لعملية مستخدم واحدة مراقبة عدة مصادر غير متزامنة معاً (مشابه لـ `zx_port` و`epoll`/`kqueue`):
//! - `WAIT_KIND_ENDPOINT`: جاهزية القراءة (`EVT_READABLE`) أو انقطاع النظير (`EVT_PEER_CLOSED`).
//! - `WAIT_KIND_IRQ`: وصول مقاطعة عتادية (`EVT_IRQ`).
//! - `WAIT_KIND_PROCESS`: خروج عملية مراقَبة (`EVT_PROC_EXIT` مع `exit_code`).
//! - `WAIT_KIND_SIGNAL`: بتات إشعارات غير متزامنة (`EVT_SIGNAL`).
//!
//! المصادر مستقلة على الكومة (`MAX_WAITSETS = 128`) دون تضخيم `.bss` أو إطار المكدس.

use alloc::{boxed::Box, collections::VecDeque, vec::Vec};

use qet4_abi::errno;
use qet4_abi::syscall::{
    EVT_IRQ, EVT_PEER_CLOSED, EVT_PROC_EXIT, EVT_READABLE, EVT_SIGNAL, UserWaitEvent,
    WAIT_KIND_ENDPOINT, WAIT_KIND_IRQ, WAIT_KIND_PROCESS, WAIT_KIND_SIGNAL, WAITSET_CTL_ADD,
    WAITSET_CTL_DEL,
};
use qet4_cap::{CAP_READ, CSPACE_SIZE, CapType};

use crate::mm::{user_ptr::copy_to_user_slice, vmm};
use crate::sched;
use crate::sched::task::TaskState;
use crate::sync::SpinlockIrq;

pub const MAX_WAITSET_EVENTS: usize = 64;
pub const MAX_WAITSETS: usize = 128;

#[derive(Clone, Copy, PartialEq, Eq)]
struct WatchEntry {
    kind: u32,
    target: u64,
    aux_slot: u64,
    key: u64,
}

struct Waitset {
    owner_slot: usize,
    events: VecDeque<UserWaitEvent>,
    watches: Vec<WatchEntry>,
    waiting_slot: usize,
}

impl Waitset {
    fn try_alloc_boxed(owner_slot: usize) -> Option<Box<Self>> {
        let mut events = VecDeque::new();
        if events.try_reserve_exact(MAX_WAITSET_EVENTS).is_err() {
            return None;
        }
        Some(Box::new(Self {
            owner_slot,
            events,
            watches: Vec::new(),
            waiting_slot: usize::MAX,
        }))
    }

    fn push_event(&mut self, ev: UserWaitEvent) {
        if self.events.len() < MAX_WAITSET_EVENTS {
            self.events.push_back(ev);
        }
    }

    fn upsert_watch(&mut self, kind: u32, target: u64, aux_slot: u64, key: u64) {
        if let Some(w) = self.watches.iter_mut().find(|w| w.kind == kind && w.target == target) {
            w.aux_slot = aux_slot;
            w.key = key;
        } else {
            let _ = self.watches.try_reserve(1);
            self.watches.push(WatchEntry { kind, target, aux_slot, key });
        }
    }

    fn remove_watch(&mut self, kind: u32, target: u64) -> bool {
        if let Some(pos) = self.watches.iter().position(|w| w.kind == kind && w.target == target) {
            self.watches.remove(pos);
            true
        } else {
            false
        }
    }
}

static WAITSET_SLOTS: [SpinlockIrq<Option<Box<Waitset>>>; MAX_WAITSETS] = {
    const INIT: SpinlockIrq<Option<Box<Waitset>>> = SpinlockIrq::new(None);
    [INIT; MAX_WAITSETS]
};

#[derive(Clone, Copy)]
struct ProcWatch {
    ws_id: u16,
    pid: u64,
    key: u64,
}

#[derive(Clone, Copy)]
struct SignalWatch {
    ws_id: u16,
    task_slot: u16,
    mask: u64,
    key: u64,
}

static PROC_WATCHERS: SpinlockIrq<Vec<ProcWatch>> = SpinlockIrq::new(Vec::new());
static SIGNAL_WATCHERS: SpinlockIrq<Vec<SignalWatch>> = SpinlockIrq::new(Vec::new());

fn push_event_and_wake(ws_id: usize, ev: UserWaitEvent) {
    if ws_id >= MAX_WAITSETS {
        return;
    }
    let wake_slot = {
        let mut guard = WAITSET_SLOTS[ws_id].lock();
        let Some(ws) = guard.as_deref_mut() else {
            return;
        };
        ws.push_event(ev);
        let w = ws.waiting_slot;
        ws.waiting_slot = usize::MAX;
        w
    };
    if wake_slot < sched::task::MAX_TASKS {
        sched::wake_task(wake_slot);
    }
}

pub(crate) fn notify_endpoint_event(ws_id: usize, key: u64, events: u32, ep_id: u64) {
    push_event_and_wake(
        ws_id,
        UserWaitEvent {
            key,
            events,
            kind: WAIT_KIND_ENDPOINT as u32,
            data: ep_id,
        },
    );
}

pub(crate) fn notify_irq_event(ws_id: usize, key: u64, vector: u8) {
    push_event_and_wake(
        ws_id,
        UserWaitEvent {
            key,
            events: EVT_IRQ,
            kind: WAIT_KIND_IRQ as u32,
            data: vector as u64,
        },
    );
}

pub(crate) fn notify_process_exit(pid: u64, exit_code: u64) {
    if pid == 0 {
        return;
    }
    let mut matches: [(u16, u64); 16] = [(u16::MAX, 0); 16];
    let mut extra: Vec<(u16, u64)> = Vec::new();
    let mut n = 0usize;
    {
        let mut pw = PROC_WATCHERS.lock();
        let mut i = 0usize;
        while i < pw.len() {
            if pw[i].pid == pid {
                let entry = pw.swap_remove(i);
                if n < matches.len() {
                    matches[n] = (entry.ws_id, entry.key);
                    n += 1;
                } else {
                    let _ = extra.try_reserve(1);
                    extra.push((entry.ws_id, entry.key));
                }
            } else {
                i += 1;
            }
        }
    }
    for &(ws_id, key) in &matches[..n] {
        push_event_and_wake(
            ws_id as usize,
            UserWaitEvent {
                key,
                events: EVT_PROC_EXIT,
                kind: WAIT_KIND_PROCESS as u32,
                data: exit_code,
            },
        );
    }
    for (ws_id, key) in extra {
        push_event_and_wake(
            ws_id as usize,
            UserWaitEvent {
                key,
                events: EVT_PROC_EXIT,
                kind: WAIT_KIND_PROCESS as u32,
                data: exit_code,
            },
        );
    }
}

pub(crate) fn notify_signal_bits(task_slot: usize, bits: u64) {
    if bits == 0 || task_slot >= sched::task::MAX_TASKS {
        return;
    }
    let mut matches: [(u16, u64, u64); 8] = [(u16::MAX, 0, 0); 8];
    let mut n = 0usize;
    {
        let sw = SIGNAL_WATCHERS.lock();
        for entry in sw.iter() {
            let hit = bits & entry.mask;
            if entry.task_slot as usize == task_slot && hit != 0 && n < matches.len() {
                matches[n] = (entry.ws_id, entry.key, hit);
                n += 1;
            }
        }
    }
    for &(ws_id, key, hit) in &matches[..n] {
        push_event_and_wake(
            ws_id as usize,
            UserWaitEvent {
                key,
                events: EVT_SIGNAL,
                kind: WAIT_KIND_SIGNAL as u32,
                data: hit,
            },
        );
    }
}

/// `SYS_WAITSET_CREATE () -> ws_id | errno`
pub fn sys_waitset_create() -> u64 {
    let caller_slot = sched::current_slot();
    let Some(mut fresh) = Waitset::try_alloc_boxed(caller_slot) else {
        return errno::err(errno::ENOMEM);
    };

    for (idx, slot_lock) in WAITSET_SLOTS.iter().enumerate() {
        let mut guard = slot_lock.lock();
        if guard.is_none() {
            fresh.owner_slot = caller_slot;
            *guard = Some(fresh);
            return idx as u64;
        }
    }
    drop(fresh);
    errno::err(errno::ENOMEM)
}

fn check_ws_owner(ws_id: usize, caller_slot: usize) -> Result<(), u64> {
    if ws_id >= MAX_WAITSETS {
        return Err(errno::err(errno::EBADF));
    }
    let guard = WAITSET_SLOTS[ws_id].lock();
    let Some(ws) = guard.as_deref() else {
        return Err(errno::err(errno::EBADF));
    };
    if ws.owner_slot != caller_slot {
        return Err(errno::err(errno::EPERM));
    }
    Ok(())
}

fn ctl_endpoint(ws_id: usize, caller_slot: usize, op: u64, ep_cap_slot: u64, user_key: u64) -> u64 {
    if op == WAITSET_CTL_ADD {
        if ep_cap_slot >= CSPACE_SIZE as u64 {
            return errno::err(errno::EBADF);
        }
        let ep_id = match sched::with_sched(|st| {
            let t = st.task(caller_slot).ok_or_else(|| errno::err(errno::ESRCH))?;
            let cap = t.caps.get(ep_cap_slot as usize).ok_or_else(|| errno::err(errno::EBADF))?;
            if cap.cap_type != CapType::EndpointObj {
                return Err(errno::err(errno::EBADF));
            }
            if !cap.has_rights(CAP_READ) {
                return Err(errno::err(errno::EACCES));
            }
            Ok(cap.target as usize)
        }) {
            Ok(id) => id,
            Err(e) => return e,
        };

        let (readable, closed) = match crate::ipc::endpoint::attach_waitset(ep_id, ws_id, user_key) {
            Ok(flags) => flags,
            Err(e) => return e,
        };

        let wake = {
            let mut guard = WAITSET_SLOTS[ws_id].lock();
            let Some(ws) = guard.as_deref_mut() else {
                drop(guard);
                crate::ipc::endpoint::detach_waitset(ep_id, ws_id);
                return errno::err(errno::EBADF);
            };
            if ws.owner_slot != caller_slot {
                drop(guard);
                crate::ipc::endpoint::detach_waitset(ep_id, ws_id);
                return errno::err(errno::EPERM);
            }
            ws.upsert_watch(WAIT_KIND_ENDPOINT as u32, ep_id as u64, ep_cap_slot, user_key);
            if readable || closed {
                let mut mask = 0u32;
                if readable { mask |= EVT_READABLE; }
                if closed { mask |= EVT_PEER_CLOSED; }
                ws.push_event(UserWaitEvent {
                    key: user_key,
                    events: mask,
                    kind: WAIT_KIND_ENDPOINT as u32,
                    data: ep_id as u64,
                });
                let w = ws.waiting_slot;
                ws.waiting_slot = usize::MAX;
                w
            } else {
                usize::MAX
            }
        };
        if wake < sched::task::MAX_TASKS {
            sched::wake_task(wake);
        }
        return 0;
    }

    // WAITSET_CTL_DEL
    let mut resolved_ep = sched::with_sched(|st| {
        if ep_cap_slot >= CSPACE_SIZE as u64 {
            return None;
        }
        st.task(caller_slot)
            .and_then(|t| t.caps.get(ep_cap_slot as usize))
            .filter(|c| c.cap_type == CapType::EndpointObj)
            .map(|c| c.target as usize)
    });

    {
        let mut guard = WAITSET_SLOTS[ws_id].lock();
        let Some(ws) = guard.as_deref_mut() else {
            return errno::err(errno::EBADF);
        };
        if ws.owner_slot != caller_slot {
            return errno::err(errno::EPERM);
        }
        if resolved_ep.is_none() {
            resolved_ep = ws
                .watches
                .iter()
                .find(|w| w.kind == WAIT_KIND_ENDPOINT as u32 && w.aux_slot == ep_cap_slot)
                .map(|w| w.target as usize);
        }
        if let Some(ep_id) = resolved_ep {
            ws.remove_watch(WAIT_KIND_ENDPOINT as u32, ep_id as u64);
        } else {
            return errno::err(errno::ENOENT);
        }
    }

    if let Some(ep_id) = resolved_ep {
        crate::ipc::endpoint::detach_waitset(ep_id, ws_id);
    }
    0
}

fn ctl_irq(ws_id: usize, caller_slot: usize, op: u64, irq_vector: u64, user_key: u64) -> u64 {
    if irq_vector > 255 {
        return errno::err(errno::EINVAL);
    }
    let vector = irq_vector as u8;
    if !sched::check_cap_target(caller_slot, CapType::Irq, irq_vector, CAP_READ) {
        return errno::err(errno::EACCES);
    }

    if op == WAITSET_CTL_ADD {
        if let Err(e) = crate::irq::direct::attach_waitset_irq(vector, caller_slot, ws_id, user_key) {
            return e;
        }
        let mut guard = WAITSET_SLOTS[ws_id].lock();
        if let Some(ws) = guard.as_deref_mut() {
            if ws.owner_slot == caller_slot {
                ws.upsert_watch(WAIT_KIND_IRQ as u32, irq_vector, 0, user_key);
                return 0;
            }
        }
        drop(guard);
        crate::irq::direct::detach_waitset_irq(vector, ws_id);
        return errno::err(errno::EBADF);
    }

    let removed = {
        let mut guard = WAITSET_SLOTS[ws_id].lock();
        let Some(ws) = guard.as_deref_mut() else {
            return errno::err(errno::EBADF);
        };
        if ws.owner_slot != caller_slot {
            return errno::err(errno::EPERM);
        }
        ws.remove_watch(WAIT_KIND_IRQ as u32, irq_vector)
    };
    if removed {
        crate::irq::direct::detach_waitset_irq(vector, ws_id);
        0
    } else {
        errno::err(errno::ENOENT)
    }
}

fn ctl_process(ws_id: usize, caller_slot: usize, op: u64, target_pid: u64, user_key: u64) -> u64 {
    if target_pid == 0 {
        return errno::err(errno::EINVAL);
    }
    if op == WAITSET_CTL_ADD {
        let info = sched::with_sched(|st| -> Result<(bool, u64), u64> {
            let caller = st.task(caller_slot).ok_or_else(|| errno::err(errno::ESRCH))?;
            let caller_pid = caller.pid;
            let caller_tg = caller.tgid;
            let is_privileged = caller_pid == 1
                || caller.caps.lookup(CapType::Spawn, CAP_READ).is_ok()
                || caller.caps.lookup_target(CapType::Endpoint, target_pid, 0).is_ok();
            let target_slot = st
                .find_slot(target_pid)
                .ok_or_else(|| errno::err(errno::ESRCH))?;
            let target = st.task(target_slot).ok_or_else(|| errno::err(errno::ESRCH))?;
            if !is_privileged && target.parent_pid != caller_pid && target.tgid != caller_tg {
                return Err(errno::err(errno::EACCES));
            }
            let exited = target.state == TaskState::Exited || target.state == TaskState::Dead;
            Ok((exited, target.exit_code))
        });

        let (already_dead, exit_code) = match info {
            Ok(v) => v,
            Err(e) => return e,
        };

        let mut wake = usize::MAX;
        {
            let mut guard = WAITSET_SLOTS[ws_id].lock();
            let Some(ws) = guard.as_deref_mut() else {
                return errno::err(errno::EBADF);
            };
            if ws.owner_slot != caller_slot {
                return errno::err(errno::EPERM);
            }
            ws.upsert_watch(WAIT_KIND_PROCESS as u32, target_pid, 0, user_key);
            if already_dead {
                ws.push_event(UserWaitEvent {
                    key: user_key,
                    events: EVT_PROC_EXIT,
                    kind: WAIT_KIND_PROCESS as u32,
                    data: exit_code,
                });
                wake = ws.waiting_slot;
                ws.waiting_slot = usize::MAX;
            }
        }
        if !already_dead {
            let mut pw = PROC_WATCHERS.lock();
            if let Some(existing) = pw.iter_mut().find(|p| p.ws_id == ws_id as u16 && p.pid == target_pid) {
                existing.key = user_key;
            } else {
                let _ = pw.try_reserve(1);
                pw.push(ProcWatch {
                    ws_id: ws_id as u16,
                    pid: target_pid,
                    key: user_key,
                });
            }
        } else if wake < sched::task::MAX_TASKS {
            sched::wake_task(wake);
        }
        return 0;
    }

    // WAITSET_CTL_DEL
    {
        let mut pw = PROC_WATCHERS.lock();
        pw.retain(|p| !(p.ws_id == ws_id as u16 && p.pid == target_pid));
    }
    let mut guard = WAITSET_SLOTS[ws_id].lock();
    let Some(ws) = guard.as_deref_mut() else {
        return errno::err(errno::EBADF);
    };
    if ws.owner_slot != caller_slot {
        return errno::err(errno::EPERM);
    }
    if ws.remove_watch(WAIT_KIND_PROCESS as u32, target_pid) {
        0
    } else {
        errno::err(errno::ENOENT)
    }
}

fn ctl_signal(ws_id: usize, caller_slot: usize, op: u64, mask: u64, user_key: u64) -> u64 {
    if mask == 0 {
        return errno::err(errno::EINVAL);
    }
    if op == WAITSET_CTL_ADD {
        {
            let mut sw = SIGNAL_WATCHERS.lock();
            if let Some(existing) = sw.iter_mut().find(|s| s.ws_id == ws_id as u16 && s.task_slot == caller_slot as u16 && s.mask == mask) {
                existing.key = user_key;
            } else {
                let _ = sw.try_reserve(1);
                sw.push(SignalWatch {
                    ws_id: ws_id as u16,
                    task_slot: caller_slot as u16,
                    mask,
                    key: user_key,
                });
            }
        }
        let mut guard = WAITSET_SLOTS[ws_id].lock();
        let Some(ws) = guard.as_deref_mut() else {
            return errno::err(errno::EBADF);
        };
        if ws.owner_slot != caller_slot {
            return errno::err(errno::EPERM);
        }
        ws.upsert_watch(WAIT_KIND_SIGNAL as u32, mask, 0, user_key);
        let hit = sched::try_consume_notifications(caller_slot, mask);
        if hit != 0 {
            ws.push_event(UserWaitEvent {
                key: user_key,
                events: EVT_SIGNAL,
                kind: WAIT_KIND_SIGNAL as u32,
                data: hit,
            });
            let wake = ws.waiting_slot;
            ws.waiting_slot = usize::MAX;
            drop(guard);
            if wake < sched::task::MAX_TASKS {
                sched::wake_task(wake);
            }
        }
        return 0;
    }

    {
        let mut sw = SIGNAL_WATCHERS.lock();
        sw.retain(|s| !(s.ws_id == ws_id as u16 && s.task_slot == caller_slot as u16 && s.mask == mask));
    }
    let mut guard = WAITSET_SLOTS[ws_id].lock();
    let Some(ws) = guard.as_deref_mut() else {
        return errno::err(errno::EBADF);
    };
    if ws.owner_slot != caller_slot {
        return errno::err(errno::EPERM);
    }
    if ws.remove_watch(WAIT_KIND_SIGNAL as u32, mask) {
        0
    } else {
        errno::err(errno::ENOENT)
    }
}

/// `SYS_WAITSET_CTL (ws_id, op, kind, target_or_cap, user_key) -> 0 | errno`
pub fn sys_waitset_ctl(
    ws_id_raw: u64,
    op: u64,
    kind: u64,
    target_or_cap: u64,
    user_key: u64,
) -> u64 {
    if ws_id_raw >= MAX_WAITSETS as u64 {
        return errno::err(errno::EBADF);
    }
    if op != WAITSET_CTL_ADD && op != WAITSET_CTL_DEL {
        return errno::err(errno::EINVAL);
    }
    let ws_id = ws_id_raw as usize;
    let caller_slot = sched::current_slot();
    if let Err(e) = check_ws_owner(ws_id, caller_slot) {
        return e;
    }

    match kind {
        WAIT_KIND_ENDPOINT => ctl_endpoint(ws_id, caller_slot, op, target_or_cap, user_key),
        WAIT_KIND_IRQ      => ctl_irq(ws_id, caller_slot, op, target_or_cap, user_key),
        WAIT_KIND_PROCESS  => ctl_process(ws_id, caller_slot, op, target_or_cap, user_key),
        WAIT_KIND_SIGNAL   => ctl_signal(ws_id, caller_slot, op, target_or_cap, user_key),
        _ => errno::err(errno::EINVAL),
    }
}

fn drain_events_locked(ws: &mut Waitset, max_events: usize, out: &mut Vec<UserWaitEvent>) {
    while out.len() < max_events {
        if let Some(ev) = ws.events.pop_front() {
            out.push(ev);
        } else {
            break;
        }
    }
    ws.waiting_slot = usize::MAX;
}

/// `SYS_WAITSET_WAIT (ws_id, out_events_ptr, max_events, timeout_ns) -> count | errno`
pub fn sys_waitset_wait(
    ws_id_raw: u64,
    out_events_ptr: u64,
    max_events_raw: u64,
    timeout_ns: u64,
) -> u64 {
    if ws_id_raw >= MAX_WAITSETS as u64 {
        return errno::err(errno::EBADF);
    }
    let max_events = max_events_raw as usize;
    if max_events == 0 || max_events > MAX_WAITSET_EVENTS {
        return errno::err(errno::EINVAL);
    }
    let total_bytes = max_events * core::mem::size_of::<UserWaitEvent>();
    if out_events_ptr == 0
        || (out_events_ptr & 7) != 0
        || !vmm::validate_user_buffer(out_events_ptr, total_bytes, true)
    {
        return errno::err(errno::EFAULT);
    }

    let ws_id = ws_id_raw as usize;
    let cur_slot = sched::current_slot();
    let deadline_ns = if timeout_ns > 0 && timeout_ns < u64::MAX {
        crate::platform::monotonic_ns().saturating_add(timeout_ns)
    } else {
        0
    };

    let mut batch: Vec<UserWaitEvent> = Vec::new();
    if batch.try_reserve_exact(max_events).is_err() {
        return errno::err(errno::ENOMEM);
    }

    loop {
        {
            let mut guard = WAITSET_SLOTS[ws_id].lock();
            let Some(ws) = guard.as_deref_mut() else {
                return errno::err(errno::EBADF);
            };
            if ws.owner_slot != cur_slot {
                return errno::err(errno::EPERM);
            }
            if !ws.events.is_empty() {
                drain_events_locked(ws, max_events, &mut batch);
                break;
            }
            ws.waiting_slot = cur_slot;
        }

        if deadline_ns != 0 {
            if !sched::sleep_until_ns(cur_slot, deadline_ns) {
                let mut guard = WAITSET_SLOTS[ws_id].lock();
                if let Some(ws) = guard.as_deref_mut() {
                    if !ws.events.is_empty() {
                        drain_events_locked(ws, max_events, &mut batch);
                        break;
                    }
                    if ws.waiting_slot == cur_slot {
                        ws.waiting_slot = usize::MAX;
                    }
                }
                return errno::err(errno::ETIMEDOUT);
            }
        } else {
            sched::block_current_task();
        }

        let has_events = {
            let guard = WAITSET_SLOTS[ws_id].lock();
            guard.as_deref().map_or(true, |ws| !ws.events.is_empty())
        };
        if has_events {
            if deadline_ns != 0 {
                let _ = sched::consume_sleep_timed_out(cur_slot);
            }
            sched::wake_task(cur_slot);
        } else {
            sched::yield_now();
            if deadline_ns != 0 && sched::consume_sleep_timed_out(cur_slot) {
                let mut guard = WAITSET_SLOTS[ws_id].lock();
                if let Some(ws) = guard.as_deref_mut() {
                    if !ws.events.is_empty() {
                        drain_events_locked(ws, max_events, &mut batch);
                        break;
                    }
                    if ws.waiting_slot == cur_slot {
                        ws.waiting_slot = usize::MAX;
                    }
                }
                return errno::err(errno::ETIMEDOUT);
            }
        }
    }

    let count = batch.len();
    let copy_bytes = count * core::mem::size_of::<UserWaitEvent>();
    // SAFETY: `vmm::validate_user_buffer` verified writable `[out_events_ptr..out_events_ptr + total_bytes)` and `copy_bytes <= total_bytes`.
    unsafe {
        let raw = core::slice::from_raw_parts(batch.as_ptr() as *const u8, copy_bytes);
        copy_to_user_slice(out_events_ptr, raw);
    }
    count as u64
}

/// تحرير جميع Waitsets والمراقبات المرتبطة بعملية ميتة (`reap_dead_task`)
pub fn reap_task_waitsets(slot: usize) {
    {
        let mut sw = SIGNAL_WATCHERS.lock();
        sw.retain(|s| s.task_slot as usize != slot);
    }

    for (ws_id, lock) in WAITSET_SLOTS.iter().enumerate() {
        let taken = {
            let mut guard = lock.lock();
            if guard.as_deref().map_or(false, |ws| ws.owner_slot == slot) {
                guard.take()
            } else {
                None
            }
        };
        if let Some(ws) = taken {
            if ws.waiting_slot < sched::task::MAX_TASKS && ws.waiting_slot != slot {
                sched::wake_task(ws.waiting_slot);
            }
            {
                let mut pw = PROC_WATCHERS.lock();
                pw.retain(|p| p.ws_id != ws_id as u16);
            }
            {
                let mut sw = SIGNAL_WATCHERS.lock();
                sw.retain(|s| s.ws_id != ws_id as u16);
            }
            for w in ws.watches.iter() {
                if w.kind == WAIT_KIND_ENDPOINT as u32 {
                    crate::ipc::endpoint::detach_waitset(w.target as usize, ws_id);
                } else if w.kind == WAIT_KIND_IRQ as u32 && w.target <= 255 {
                    crate::irq::direct::detach_waitset_irq(w.target as u8, ws_id);
                }
            }
            drop(ws);
        }
    }
}
