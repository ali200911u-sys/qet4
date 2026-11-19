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
use crate::sched::task::TaskState;

pub fn sys_send(port_index: usize, msg_ptr: u64, msg_len: usize) -> u64 {
    if msg_len > MAX_MSG_LEN { return u64::MAX; }
    if !vmm::validate_user_buffer(msg_ptr, msg_len, false) { return u64::MAX; }

    let sender_slot = crate::sched::current_slot();
    let dest_slot = unsafe { crate::sched::resolve_port(sender_slot, port_index) };
    if dest_slot.is_none() { return u64::MAX - 1; }
    let dest_slot = dest_slot.unwrap();

    // P35-fix: استخدام قفل per-slot بدلاً من bypass get_unchecked
    {
        let sender_pid = unsafe { crate::sched::current_pid() };

        // P178-fix: رفض الإرسال فوراً إلى العمليات الزومبي/الميتة.
        // بدون هذا الفحص: sys_send يضع رسالة في صندوق Exited/Dead بنجاح ظاهري (يعيد 0)،
        // يحصد الأب العملية → تُمحى الرسالة → ينام المرسل أبداً (Zombie IPC Deadlock).
        let dest_alive = unsafe {
            (*crate::sched::tasks_ptr())[dest_slot]
                .as_ref()
                .map_or(false, |t| {
                    t.state != TaskState::Exited && t.state != TaskState::Dead
                })
        };
        if !dest_alive { return u64::MAX - 5; } // ESRCH / EPIPE — الوجهة ميتة

        // P22-fix: نسخ رسالة المستخدم إلى kernel snapshot أولاً قبل أي معالجة
        let mut msg = IpcMessage::empty();
        {
            let copy_len = msg_len.min(crate::ipc::MAX_MSG_LEN);
            unsafe {
                core::ptr::copy_nonoverlapping(
                    msg_ptr as *const u8,
                    msg.data.as_mut_ptr(),
                    copy_len,
                );
            }
            msg.len = copy_len;
        }
        msg.sender_pid = sender_pid;

        // P89-fix: Backpressure — تعليق المرسل عند امتلاء الصندوق
        // بدلاً من رمي الرسالة فوراً (u64::MAX - 2)، نُعلّق المرسل ونُعيد المحاولة
        // بعد أن يُفرغ المستقبل رسالة واحدة على الأقل.
        // يمنع:
        //   (1) فقدان صامت للبيانات (Packet Loss)
        //   (2) Busy-Wait من العمليات التي تُعيد المحاولة بشكل مستمر
        //   (3) DoS بملء الصندوق بـ 16 رسالة تافهة لتجميد رسائل حيوية
        loop {
            {
                let mut mb = MAILBOXES[dest_slot].lock();
                if !mb.is_full() {
                    mb.push(msg);
                    break; // نجح الإرسال
                }
                // الصندوق ممتلئ — تعليق المرسل لريثما يُفرغ المستقبل رسالة
            } // تحرير القفل قبل block/yield

            // تحقق أن الوجهة لا تزال حية — منع الانتظار الأبدي
            let dest_alive = unsafe {
                (*crate::sched::tasks_ptr())[dest_slot]
                    .as_ref()
                    .map_or(false, |t| t.state != TaskState::Exited && t.state != TaskState::Dead)
            };
            if !dest_alive { return u64::MAX - 4; } // الوجهة ماتت

            // إيقاظ المستقبل إن كان نائماً لتسريع التفريغ
            unsafe { crate::sched::wake_task(dest_slot); }
            // P106-fix: سجّل سبب الحجب قبل block_current_task
            unsafe {
                let tasks = crate::sched::tasks_ptr();
                let cur = crate::sched::current_slot();
                if let Some(ref mut me) = (*tasks)[cur] {
                    me.ipc_blocked_dest = dest_slot;
                }
            }
            // علّق المرسل — سيوقظه sys_recv بعد pop()
            unsafe {
                crate::sched::block_current_task();
                crate::sched::yield_now();
            }
            // P106-fix: إعادة تعيين ipc_blocked_dest بعد الاستيقاظ
            unsafe {
                let tasks = crate::sched::tasks_ptr();
                let cur = crate::sched::current_slot();
                if let Some(ref mut me) = (*tasks)[cur] {
                    me.ipc_blocked_dest = usize::MAX;
                }
            }
        } // القفل يُحرَّر هنا تلقائياً

        // ── Phase 36: Direct IPC Handoff O(1) ────────────────────────
        let receiver_was_blocked = unsafe {
            (*crate::sched::tasks_ptr())[dest_slot]
                .as_ref()
                .map_or(false, |t| t.state == TaskState::Blocked)
        };

        if receiver_was_blocked {
            unsafe {
                // P171-fix: Direct Handoff لا يجوز معه broadcast_reschedule.
                // wake_task تضع dest_slot في Ready وترسل IPI لجميع الأنوية،
                // فيلتقط AP ثانٍ المهمة ويبدأ تشغيلها. بعدها يستدعي switch_to_task
                // هو أيضاً المهمةَ على النواة الحالية → نواتان تشغّلان نفس المهمة.
                // الصحيح في Direct Handoff: نضع المهمة في Running مباشرة (لا Ready)
                // بدون إشعار APs الأخرى، ثم نبدّل إليها محلياً.
                {
                    let tasks = crate::sched::tasks_ptr();
                    if let Some(ref mut t) = (*tasks)[dest_slot] {
                        if t.state == TaskState::Blocked {
                            t.state = TaskState::Running; // محجوزة لهذه النواة
                        }
                    }
                }
                crate::sched::switch_to_task(dest_slot);
            }
        } else {
            unsafe { crate::sched::wake_task(dest_slot); }
        }
    }
    0
}

pub fn sys_recv(buf_ptr: u64, buf_len: usize) -> u64 {
    if !vmm::validate_user_buffer(buf_ptr, buf_len, true) { return u64::MAX; }

    let my_slot = crate::sched::current_slot();
    loop {
        // P35-fix: قفل per-slot لصندوق البريد الخاص بالعملية الحالية
        let msg_opt = {
            let mut mb = MAILBOXES[my_slot].lock();
            mb.pop()
        }; // القفل يُحرَّر هنا تلقائياً قبل block/yield
        if let Some(msg) = msg_opt {
            let copy_len = msg.len.min(buf_len);
            unsafe {
                let dst = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, copy_len);
                dst.copy_from_slice(&msg.data[..copy_len]);
                crate::sched::set_last_sender(my_slot, msg.sender_pid);
            }
            // P89-fix: إيقاظ أي مرسل محجوب كان ينتظر مساحة في صندوق بريدنا
            unsafe { crate::sched::wake_sender_for(my_slot); }
            return copy_len as u64;
        }
        unsafe {
            crate::sched::block_current_task();
            // P123-fix: بعد block_current_task() وقبل yield_now()، أعد فحص الصندوق
            // تحت القفل لإغلاق نافذة Lost-Wakeup:
            //   1. فحصنا الصندوق → فارغ → حررنا القفل
            //   2. [نافذة] مرسل آخر يضع رسالة ويرى state=Running → لا يوقظنا
            //   3. نضع state=Blocked ونيام → رسالة موجودة لكن لن يوقظنا أحد!
            // الحل: بعد Blocked مباشرة، نفحص مجدداً قبل yield_now.
            let still_empty = {
                let mb = MAILBOXES[my_slot].lock();
                mb.is_empty()
            };
            if !still_empty {
                // رسالة وصلت بعد block_current_task() — ألغِ الحجب وكرر الحلقة
                crate::sched::wake_task(my_slot);
            } else {
                crate::sched::yield_now();
            }
        }
    }
}

pub fn sys_recv2(buf_ptr: u64, buf_len: usize) -> u64 {
    if !vmm::validate_user_buffer(buf_ptr, buf_len, true) { return u64::MAX; }

    let my_slot = crate::sched::current_slot();
    loop {
        // P35-fix: قفل per-slot لصندوق البريد الخاص بالعملية الحالية
        let msg_opt = {
            let mut mb = MAILBOXES[my_slot].lock();
            mb.pop()
        }; // القفل يُحرَّر هنا قبل block/yield
        if let Some(msg) = msg_opt {
            let copy_len = msg.len.min(buf_len);
            unsafe {
                let dst = core::slice::from_raw_parts_mut(buf_ptr as *mut u8, copy_len);
                dst.copy_from_slice(&msg.data[..copy_len]);
                crate::sched::set_last_sender(my_slot, msg.sender_pid);
            }
            // P56-fix: Reply Token Model — نُعيد sender_slot مباشرة كـ token
            // لا حاجة لمنفذ مسبق الحجز (pre-allocated port) أو البحث في مصفوفة ports[16].
            // الخادم يمرّر هذا الـ token إلى sys_send(token_slot, ...) للرد مباشرة على العميل.
            // يرفع سقف عدد العملاء من 16 (MAX_PORTS) إلى MAX_TASKS بدون أي تكلفة إضافية.
            let reply_token: u32 = unsafe {
                crate::sched::find_task_slot(msg.sender_pid)
                    .filter(|&s| {
                        // تحقق أن العميل لا يزال حياً قبل إعطاء token
                        let tasks = crate::sched::tasks_ptr();
                        matches!(&(*tasks)[s],
                            Some(t) if t.state != crate::sched::task::TaskState::Exited
                                    && t.state != crate::sched::task::TaskState::Dead)
                    })
                    .map(|s| s as u32)
                    .unwrap_or(u32::MAX)
            };
            // P142-fix: سجّل expected_reply_from في slot العميل
            // بحيث يتحقق sys_reply لاحقاً أن الردّ يأتي من الخادم الصحيح
            // P172-fix: لا تكتب expected_reply_from إذا كانت مشغولة بانتظار خادم آخر.
            // العميل قد أرسل طلباً لخادم A، وأرسل إشعاراً لخادم B.
            // إذا استقبل خادم B الإشعار عبر sys_recv2، فسيكتب قسراً expected_reply_from=B
            // ويمحو الإشارة لخادم A → يرفض الكرنل رد A الشرعي → تجمّد العميل للأبد.
            // الإصلاح: نكتب expected_reply_from فقط إذا كانت فارغة (usize::MAX) أي
            // العميل لا ينتظر رداً من أحد حالياً.
            unsafe {
                let sender_slot = reply_token as usize;
                if reply_token != u32::MAX {
                    let tasks = crate::sched::tasks_ptr();
                    if let Some(ref mut client) = (*tasks)[sender_slot] {
                        // P172-fix: كتابة شرطية — لا نسحق انتظار خادم سابق
                        if client.expected_reply_from == usize::MAX {
                            client.expected_reply_from = my_slot;
                        }
                    }
                }
            }
            return ((reply_token as u64) << 32) | (copy_len as u64);
        }
        unsafe {
            crate::sched::block_current_task();
            // P123-fix: إغلاق نافذة Lost-Wakeup في sys_recv2 (مطابق لـ sys_recv)
            let still_empty = {
                let mb = MAILBOXES[my_slot].lock();
                mb.is_empty()
            };
            if !still_empty {
                crate::sched::wake_task(my_slot);
            } else {
                crate::sched::yield_now();
            }
        }
    }
}

pub fn sys_get_sender() -> u64 {
    let my_slot = crate::sched::current_slot();
    unsafe { crate::sched::get_last_sender(my_slot) }
}

/// P86-fix: sys_reply(reply_token, msg_ptr, msg_len) → 0 عند النجاح أو u64::MAX عند الفشل
///
/// حل مشكلة Reply Token Model:
///   - `sys_send(port_index, ...)` يبحث في `ports[port_index]` ← MAX_PORTS=16 فقط
///   - `sys_reply(token, ...)` يستخدم `token` كـ dest_slot مباشرة ← بلا حد عدد العملاء
///
/// يستقبل `reply_token` كما أعادته `sys_recv2` (البايتات العلوية >> 32).
/// الفرق عن `sys_send`:
///   - لا يمر بـ `resolve_port` / مصفوفة `ports[]`
///   - يتحقق فقط أن dest_slot في [0, MAX_TASKS) وأن العملية حية
///   - يُرسل مباشرة إلى صندوق بريد dest_slot
pub fn sys_reply(reply_token: usize, msg_ptr: u64, msg_len: usize) -> u64 {
    if msg_len > crate::ipc::MAX_MSG_LEN { return u64::MAX; }
    if !vmm::validate_user_buffer(msg_ptr, msg_len, false) { return u64::MAX; }

    // تحقق من نطاق التوكن
    let dest_slot = reply_token;
    if dest_slot >= crate::sched::task::MAX_TASKS { return u64::MAX - 1; }

    let caller_slot = crate::sched::current_slot();

    // P142-fix: تحقق أن dest_slot ينتظر ردًّا من caller_slot تحديداً
    // يمنع حقن الرسائل في صناديق البريد الخاصة بعمليات لم ترسل طلباً أصلاً
    let reply_authorized = unsafe {
        let tasks = crate::sched::tasks_ptr();
        match &(*tasks)[dest_slot] {
            Some(t) => {
                t.state != crate::sched::task::TaskState::Exited
                    && t.state != crate::sched::task::TaskState::Dead
                    && t.expected_reply_from == caller_slot
            }
            None => false,
        }
    };
    if !reply_authorized { return u64::MAX - 2; }

    let sender_pid = unsafe { crate::sched::current_pid() };
    let mut msg = IpcMessage::empty();
    {
        let copy_len = msg_len.min(crate::ipc::MAX_MSG_LEN);
        unsafe {
            core::ptr::copy_nonoverlapping(
                msg_ptr as *const u8,
                msg.data.as_mut_ptr(),
                copy_len,
            );
        }
        msg.len = copy_len;
    }
    msg.sender_pid = sender_pid;

    // إرسال مباشر إلى صندوق بريد الوجهة بدون مرور بـ ports[]
    {
        let mut mb = MAILBOXES[dest_slot].lock();
        if mb.is_full() { return u64::MAX - 3; }
        mb.push(msg);
    }

    // P142-fix: امسح expected_reply_from بعد الإرسال الناجح
    // يمنع إعادة استخدام نفس الـ token للردّ مرتين (Double-Reply Attack)
    unsafe {
        let tasks = crate::sched::tasks_ptr();
        if let Some(ref mut dest_task) = (*tasks)[dest_slot] {
            dest_task.expected_reply_from = usize::MAX;
        }
    }

    // إيقاظ العميل إن كان محجوباً
    let was_blocked = unsafe {
        (*crate::sched::tasks_ptr())[dest_slot]
            .as_ref()
            .map_or(false, |t| t.state == TaskState::Blocked)
    };
    if was_blocked {
        unsafe {
            crate::sched::wake_task(dest_slot);
            crate::sched::switch_to_task(dest_slot);
        }
    } else {
        unsafe { crate::sched::wake_task(dest_slot); }
    }
    0
}
