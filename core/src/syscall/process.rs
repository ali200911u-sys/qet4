// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Syscall — process syscalls
/// SYS_EXIT, SYS_YIELD, SYS_SPAWN, SYS_REBOOT, SYS_SHUTDOWN (Phase 37-D)
///
/// SYS_SPAWN: تحوّل من `pid == 1` → `CapType::Spawn + CAP_WRITE` (⑩)

use crate::mm::vmm;
use crate::ipc::sys_write_internal;

pub fn sys_yield() -> u64 {
    unsafe { crate::sched::yield_now(); }
    0
}

pub fn sys_exit(exit_code: u64) -> u64 {
    unsafe {
        sys_write_internal(b"[exit:");
        if exit_code == 0 { sys_write_internal(b"0"); }
        sys_write_internal(b"]\n");

        // Phase 38-C: تخزين exit_code في Task قبل الخروج
        {
            let cur   = crate::sched::current_slot();
            let tasks = crate::sched::tasks_ptr();
            if let Some(ref mut t) = (*tasks)[cur] {
                t.exit_code = exit_code;
            }
        }

        crate::sched::exit_current_task();
        crate::sched::yield_now();
    }
    loop { unsafe { crate::arch::idle(); } }
}

// ═══════════════════════════════════════════════════════════════
//  Phase 37-D: إعادة التشغيل والإطفاء عبر ACPI
// ═══════════════════════════════════════════════════════════════

/// إعادة تشغيل الجهاز عبر ACPI RESET_REG أو متحكم لوحة المفاتيح 0x64
///
/// الأولوية:
/// 1. ACPI RESET_REG (IO port) — الأحدث والأفضل
/// 2. PS/2 Keyboard Controller Reset (0x64/0xFE) — fallback كلاسيكي
#[allow(unused)]
pub unsafe fn hardware_reboot() -> ! {
    use crate::arch::x86_64::acpi::get_power_info;
    use crate::serial_log;

    serial_log!("[reboot] Hardware reboot initiated\n");

    let pw = get_power_info();

    // ① محاولة ACPI RESET_REG (address_space=1 → I/O port)
    if pw.reset_space == 1 && pw.reset_reg_addr != 0 {
        // كتابة القيمة في I/O port مباشرة
        let port = pw.reset_reg_addr as u16;
        let val  = pw.reset_value;
        core::arch::asm!(
            "out dx, al",
            in("dx") port,
            in("al") val,
            options(nostack, preserves_flags)
        );
        // انتظر قليلاً
        for _ in 0..1000 { core::arch::asm!("pause"); }
    }

    // ② fallback: PS/2 Keyboard Controller Reset (يعمل على 99% من الأجهزة)
    // أولاً انتظر حتى يكون input buffer فارغاً
    let mut tries = 0u32;
    loop {
        let status: u8;
        core::arch::asm!("in al, 0x64", out("al") status, options(nostack));
        if status & 0x02 == 0 { break; } // input buffer empty
        tries += 1;
        if tries > 100_000 { break; }
        core::arch::asm!("pause");
    }
    // أرسل أمر Reset لمتحكم لوحة المفاتيح
    core::arch::asm!("out 0x64, al", in("al") 0xFEu8, options(nostack));

    // إذا وصلنا هنا — توقّف حتى يُعيد المعالج التشغيل
    loop { crate::arch::halt(); }
}

/// إطفاء الجهاز عبر ACPI S5 (Soft Off)
///
/// يكتب SLP_EN + SLP_TYPa في PM1a_CNT_BLK
#[allow(unused)]
pub unsafe fn hardware_poweroff() -> ! {
    use crate::arch::x86_64::acpi::get_power_info;
    use crate::serial_log;

    serial_log!("[poweroff] ACPI S5 shutdown initiated\n");

    let pw = get_power_info();

    if pw.pm1a_cnt != 0 {
        // SLP_TYPa | SLP_EN (bit 13)
        let val = pw.slp_typa | (1 << 13);
        let port = pw.pm1a_cnt as u16;
        core::arch::asm!(
            "out dx, ax",
            in("dx") port,
            in("ax") val,
            options(nostack, preserves_flags)
        );
        // PM1b_CNT إذا كان موجوداً
        if pw.pm1b_cnt != 0 {
            let port_b = pw.pm1b_cnt as u16;
            core::arch::asm!(
                "out dx, ax",
                in("dx") port_b,
                in("ax") val,
                options(nostack, preserves_flags)
            );
        }
        for _ in 0..1_000_000 { core::arch::asm!("pause"); }
    }

    // fallback: QEMU exit via ISA debug port
    // out 0x604, 0x2000 → QEMU شٌتداول خاص
    core::arch::asm!(
        "mov dx, 0x604",
        "mov ax, 0x2000",
        "out dx, ax",
        options(nostack)
    );

    loop { crate::arch::halt(); }
}

/// SYS_REBOOT — ندائي إعادة التشغيل
pub fn sys_reboot() -> u64 {
    // يتطلب صلاحية عالية — نسمح فقط لـ PID 1 (init)
    let slot = crate::sched::current_slot();
    let pid  = unsafe { crate::sched::current_pid() };
    if pid != 1 { return u64::MAX - 2; } // EPERM
    unsafe { hardware_reboot() }
}

/// SYS_SHUTDOWN — ندائي الإطفاء
pub fn sys_shutdown() -> u64 {
    let slot = crate::sched::current_slot();
    let pid  = unsafe { crate::sched::current_pid() };
    if pid != 1 { return u64::MAX - 2; } // EPERM
    unsafe { hardware_poweroff() }
}

pub fn sys_spawn(elf_ptr: u64, elf_len: usize, port_outptr: u64) -> u64 {
    // ⑩ فحص صلاحية Spawn بدل `pid == 1`
    let caller_slot = crate::sched::current_slot();
    let has_spawn = unsafe {
        crate::sched::check_cap(caller_slot, crate::cap::CapType::Spawn, crate::cap::CAP_WRITE)
    };
    if !has_spawn { return u64::MAX - 2; } // EPERM

    if elf_len == 0 || elf_len > 4 * 1024 * 1024 { return u64::MAX; }
    if !vmm::validate_user_buffer(elf_ptr, elf_len, false) { return u64::MAX; }

    if port_outptr == 0
        || !vmm::validate_user_buffer(port_outptr, core::mem::size_of::<u64>(), true)
    {
        return u64::MAX - 1;
    }

    // P22-fix: نسخ ELF إلى kernel snapshot قبل تحليله
    // يمنع TOCTOU: المستخدم لا يستطيع تعديل البافر بعد النسخ
    let elf_snapshot: alloc::vec::Vec<u8> = unsafe {
        // نسخ فوري إلى kernel heap — أي تعديل من المستخدم بعد هذا لا يؤثر
        core::slice::from_raw_parts(elf_ptr as *const u8, elf_len).to_vec()
    };
    let elf_slice = elf_snapshot.as_slice();

    match unsafe { crate::sched::spawn_from_elf(elf_slice) } {
        Ok(new_pid) => {
            let caller_pid = unsafe { crate::sched::current_pid() };
            let init_slot  = crate::sched::current_slot();
            if let Some(new_slot) = unsafe { crate::sched::find_task_slot(new_pid) } {
                // P47-fix: تسجيل الأب — بدون هذا يبقى parent_pid=0 لكل العمليات
                // مما يتسبب في: (1) sys_waitpid يفشل دائماً بـ ECHILD
                //              (2) tick_inner يمسح العمليات فور خروجها (parent_pid==0 → reap فوراً)
                unsafe {
                    let tasks = crate::sched::tasks_ptr();
                    if let Some(ref mut t) = (*tasks)[new_slot] {
                        t.parent_pid = caller_pid;
                    }
                }
                // P31-fix: kernel_grant_port_pair تُعيد Result — نتراجع عن spawn عند الفشل
                match unsafe { crate::sched::kernel_grant_port_pair(init_slot, new_slot) } {
                    Ok(()) => {
                        let port_val = unsafe {
                            crate::sched::get_granted_port_index(init_slot, new_slot)
                        }.map(|i| i as u64).unwrap_or(u64::MAX);
                        unsafe { *(port_outptr as *mut u64) = port_val; }
                        // P88-fix: نُحرّك المهمة من Blocked (Embryo) إلى Ready كخطوة أخيرة ذرية
                        // بعد اكتمال parent_pid وربط المنافذ — تمنع AP من اختيارها قبل الجاهزية
                        unsafe {
                            let tasks = crate::sched::tasks_ptr();
                            if let Some(ref mut t) = (*tasks)[new_slot] {
                                t.state = crate::sched::task::TaskState::Ready;
                            }
                        }
                        new_pid
                    }
                    Err(()) => {
                        // P31-fix: منافذ ممتلئة — نُنهي العملية الجديدة ونُبلّغ بالخطأ
                        // نضع العملية في حالة Dead ليُزيلها tick_inner
                        unsafe {
                            let tasks = crate::sched::tasks_ptr();
                            if let Some(ref mut t) = (*tasks)[new_slot] {
                                // P88-fix: المهمة ما زالت Blocked (لم تُشغَّل) → Dead آمن
                                t.state = crate::sched::task::TaskState::Dead;
                            }
                        }
                        unsafe { *(port_outptr as *mut u64) = u64::MAX; }
                        u64::MAX - 3 // EMFILE: نفدت منافذ IPC
                    }
                }
            } else {
                u64::MAX
            }
        }
        Err(_) => u64::MAX,
    }
}

// ── Phase 38-C: SYS_WAITPID ───────────────────────────────────────────

/// sys_waitpid(target_pid) → (exit_code << 8 | exit_signal)
///
/// - إذا كانت العملية target_pid لا تزال حية → يحظر المستدعي حتى تخرج.
/// - إذا كانت قد خرجت بالفعل (Exited/Zombie) → يعود فوراً برمز الخروج.
/// - إذا لم تُوجد البتة أو لم تكن ابناً مباشراً → يعود بـ u64::MAX.
///
/// P18-fix:
/// 1. فحص الأبوة: يرفض الانتظار إذا لم يكن المستدعي الأب المسجّل لـ target_pid.
/// 2. بعد القراءة: يُحوّل حالة الابن إلى Dead ليُمسحها tick_inner.
///
/// قيمة الإرجاع: `(exit_code as u64) << 8 | (exit_signal as u64)`
pub fn sys_waitpid(target_pid: u64) -> u64 {
    unsafe {
        use crate::sched;
        use crate::sched::task::TaskState;

        let caller_pid = sched::current_pid();

        // ابحث عن الابن
        let slot = match sched::find_task_slot(target_pid) {
            Some(s) => s,
            None    => return u64::MAX, // PID غير موجود
        };

        // P18-fix: فحص الأبوة — نرفض إذا لم يكن المستدعي هو الأب المسجّل
        {
            let tasks = sched::tasks_ptr();
            if let Some(ref t) = (*tasks)[slot] {
                if t.parent_pid != caller_pid {
                    return u64::MAX - 1; // ECHILD — ليس ابناً لهذه العملية
                }
            }
        }

        // هل خرج بالفعل (Zombie)؟ → اقرأ النتيجة وحرّره
        {
            let tasks = sched::tasks_ptr();
            if let Some(ref mut t) = (*tasks)[slot] {
                if t.state == TaskState::Exited || t.state == TaskState::Dead {
                    let result = (t.exit_code << 8) | (t.exit_signal as u64);
                    // P18-fix: حوّل إلى Dead حتى يُمسحه tick_inner في النبضة القادمة
                    t.state = TaskState::Dead;
                    return result;
                }
            }
        }

        // P72-fix: استخدام waitpid_slot بدلاً من wait_mask (wait_mask للإشارات فقط)
        // P91-fix: حلقة انتظار بدل استسلام فوري عند الإيقاظ الوهمي (Spurious Wakeup)
        // إذا أيقظنا IPC أو إشارة قبل موت الابن → نعود للانتظار تلقائياً
        // P146-fix: إغلاق نافذة Lost-Wakeup TOCTOU في SMP
        // الخلل: الابن قد يخرج بين فحص حالته (line 268) وضبط parent.state=Blocked (line 286)
        // الحل: Double-Check تحت SCHED_LOCK
        //   1. ضبط state=Blocked + waitpid_slot أولاً
        //   2. إعادة فحص حالة الابن فوراً تحت نفس القفل
        //   3. إذا خرج الابن في النافذة → إلغاء الحجب وإرجاع النتيجة
        loop {
            {
                let _g   = crate::sched::acquire_sched_lock();
                let tasks  = sched::tasks_ptr();
                let cur    = sched::current_slot();
                if let Some(ref mut me) = (*tasks)[cur] {
                    me.waitpid_slot = slot; // slot الابن الذي ننتظره
                    me.state        = TaskState::Blocked;
                }
                // P146-fix: Double-Check تحت نفس القفل — هل خرج الابن أثناء النافذة؟
                if let Some(ref mut t) = (*tasks)[slot] {
                    if t.state == TaskState::Exited || t.state == TaskState::Dead {
                        // الابن مات في النافذة — أُلغِ الحجب فوراً وأعُد النتيجة
                        if let Some(ref mut me) = (*tasks)[cur] {
                            me.state = TaskState::Running;
                            me.waitpid_slot = usize::MAX;
                        }
                        let result = (t.exit_code << 8) | (t.exit_signal as u64);
                        t.state = TaskState::Dead;
                        return result;
                    }
                }
                // القفل يُحرَّر هنا — الابن لم يخرج بعد، ننام بأمان
            }
            // استدعاء yield حتى يُوقظنا exit_current_task عند موت الابن
            sched::yield_now();

            // بعد الإيقاظ: أعد ضبط waitpid_slot ثم تحقق من حالة الابن
            {
                let tasks  = sched::tasks_ptr();
                let cur    = sched::current_slot();
                if let Some(ref mut me) = (*tasks)[cur] {
                    me.waitpid_slot = usize::MAX; // إعادة تعيين
                }
            }

            let tasks = sched::tasks_ptr();
            if let Some(ref mut t) = (*tasks)[slot] {
                if t.state == TaskState::Exited || t.state == TaskState::Dead {
                    // الابن مات فعلاً → اقرأ كود الخروج وحرّر
                    let result = (t.exit_code << 8) | (t.exit_signal as u64);
                    // P18-fix: حوّل إلى Dead حتى يُمسحه tick_inner في النبضة القادمة
                    t.state = TaskState::Dead;
                    return result;
                }
                // P91-fix: إيقاظ وهمي (IPC / signal) — الابن لم يخرج بعد → كرّر الانتظار
                // continue; (implicit)
            } else {
                // الابن اختفى من الجدول بشكل غير متوقع
                return u64::MAX;
            }
        }
    }
}
