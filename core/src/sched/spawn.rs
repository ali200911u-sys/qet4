// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
/// # sched/spawn.rs — إنشاء عمليات من ELF
///
/// يحتوي على: spawn_from_elf + spawn_cleanup (4.4 rollback)
/// نُقل من sched/mod.rs (5.3)

use crate::mm::{self, vmm};
use crate::mm::layout::{
    KERNEL_STACKS_BASE, KERNEL_STACK_SIZE, KERNEL_STACK_PAGES,
    USER_CODE_BASE, USER_STACK_BASE,
    USER_STACK_VIRT_SIZE, USER_STACK_INITIAL_PAGES,
    USER_HEAP_BASE,
};
use crate::sched::{
    TASKS, KSTACK_PHYS, NEXT_PID, MAX_TASKS,
    task::{self, Task, TaskState},
    CpuContext,
};
use core::sync::atomic::Ordering;
use crate::serial_log;

/// P137-fix: قفل تخصيص خانات العمليات — يمنع سباق TOCTOU في SMP
/// نواتان تبحثان عن خانة شاغرة في نفس الوقت قد تحصلان على نفس الـ slot!
/// هذا القفل يضمن أن البحث + الحجز الفوري (وضع sentinel Exited) أتمّيان ذريّاً.
static SPAWN_LOCK: crate::sync::SpinlockIrq<()> = crate::sync::SpinlockIrq::new(());

/// 🆕 إنشاء عملية من ملف ELF64
pub unsafe fn spawn_from_elf(elf_data: &[u8]) -> Result<u64, &'static str> {
    use crate::elf;
    // P73-fix: نطاق ELF مقيّد بـ USER_HEAP_BASE — منع التداخل مع مناطق المكدس والـ heap
    // [USER_CODE_BASE=0x8000_0000, USER_HEAP_BASE=0x8100_0000) = 16MB للكود فقط
    let info = elf::parse_elf64(elf_data, USER_CODE_BASE, USER_HEAP_BASE)?;

    // P137-fix: حيازة SPAWN_LOCK + البحث عن خانة + حجزها فوراً بـ sentinel ذريّاً.
    // قبل هذا الإصلاح: كانت نواتان تبحثان عن خانة شاغرة وتحصلان على نفس الـ slot
    // لأن الكتابة في الخانة ((*tasks)[slot] = Some(Task)) تتم في نهاية الدالة فقط
    // بعد مئات الآلاف من دورات المعالج — نافذة TOCTOU هائلة في SMP.
    // الحل: نحجز الخانة فوراً بكائن Sentinel (TaskState::Dead, pid=0)
    // مما يجعلها تبدو مشغولة لأي نواة أخرى تبحث عن خانة حرة.
    let slot = {
        let _spawn_guard = SPAWN_LOCK.lock();
        let tasks = crate::sched::tasks_ptr();
        let found = (*tasks).iter().position(|t| t.is_none())
            .ok_or("sched: no free task slots")?;
        // حجز الخانة فوراً بـ sentinel يمنع أي نواة أخرى من اختيارها
        (*tasks)[found] = Some(Task {
            pid: 0, // pid مؤقت — يُحدَّث عند اكتمال الإنشاء
            state: TaskState::Dead,
            aspace_root: 0,
            kernel_stack_top: 0,
            context: CpuContext::zero(),
            ports: [task::IpcPort::empty(); task::MAX_PORTS],
            last_sender_pid: 0,
            arch_ctx: crate::arch::ArchContext::zeroed(),
            notifications: core::sync::atomic::AtomicU64::new(0),
            wait_mask: 0,
            waitpid_slot: usize::MAX,
            caps: crate::cap::empty_cspace(),
            priority: 8,
            vma: [None; crate::mm::vma::MAX_VMAS],
            parent_pid: 0,
            exit_code: 0,
            exit_signal: 0,
            ipc_blocked_dest: usize::MAX,
            expected_reply_from: usize::MAX, // P142-fix: لا ينتظر ردًّا حالياً
            boost_saved_priority: 0,         // P153-fix: لا boost نشط
        });
        // SPAWN_LOCK يُحرَّر هنا — الخانة محجوزة والـ sentinel مرئي لكل النوى
        found
    };

    let entry_ok = info.segments[..info.segment_count].iter().any(|s|
        s.executable && info.entry_point >= s.vaddr
        && info.entry_point < s.vaddr + s.mem_size
    );
    if !entry_ok {
        return Err("sched: entry point not in executable segment");
    }

    // P102-fix: توحيد حساب نطاق المكدس مع الربط الفعلي (USER_STACK_VIRT_SIZE = 2MB)
    // الكود السابق كان يستخدم 0x10000 (64KB) كخطوة و 0x1000 (4KB) كحجم — كلاهما خاطئ.
    // الربط الفعلي: user_stack_virt_base = USER_STACK_BASE + slot * USER_STACK_VIRT_SIZE
    // ونطاق الذاكرة الكامل = [user_stack_virt_base .. user_stack_virt_base + USER_STACK_VIRT_SIZE)
    let stack_base = USER_STACK_BASE + (slot as u64) * USER_STACK_VIRT_SIZE;
    let stack_end  = stack_base + USER_STACK_VIRT_SIZE;
    for seg in &info.segments[..info.segment_count] {
        let seg_end = seg.vaddr + seg.mem_size;
        if seg.vaddr < stack_end && seg_end > stack_base {
            return Err("sched: ELF segment overlaps user stack");
        }
    }

    let pid = NEXT_PID.fetch_add(1, Ordering::Relaxed);
    let kphys = KSTACK_PHYS.get_unchecked() as *mut [[u64; KERNEL_STACK_PAGES]; MAX_TASKS];
    let tasks  = crate::sched::tasks_ptr();

    // 4.4: كل العمل داخل كتلة labeled — عند أي فشل نُنظّف ونُعيد الخطأ
    let result: Result<u64, &'static str> = 'spawn: {
        let proc_aspace = match vmm::create_user_address_space() {
            Ok(a)  => a,
            Err(e) => break 'spawn Err(e),
        };

        let kstack_base = KERNEL_STACKS_BASE + (slot as u64) * (KERNEL_STACK_SIZE as u64 + 4096);
        for i in 0..KERNEL_STACK_PAGES {
            let page_virt  = kstack_base + 4096 + (i as u64 * 4096);
            let page_phys  = match mm::alloc_frame() {
                Some(f) => f,
                None    => { spawn_cleanup(slot, proc_aspace, kphys); break 'spawn Err("sched: no frame for kstack"); }
            };
            (*kphys)[slot][i] = page_phys;
            if vmm::map_page(page_virt, page_phys, vmm::PTE_WRITABLE).is_err()
            || vmm::map_page_in(proc_aspace, page_virt, page_phys, vmm::PTE_WRITABLE).is_err() {
                spawn_cleanup(slot, proc_aspace, kphys);
                break 'spawn Err("sched: kstack map failed");
            }
            core::ptr::write_bytes(page_phys as *mut u8, 0, 4096);
        }
        let kstack_top = kstack_base + 4096 + KERNEL_STACK_SIZE as u64;

        // cross-map kernel stacks من/إلى العمليات الأخرى
        // P152-fix: تغليف الحلقة بـ SCHED_LOCK لمنع سباق جداول الصفحات في SMP.
        // بدون القفل: نواة أخرى قد تُعدّل t.aspace_root (map/unmap) في نفس الوقت،
        // مما يُسبب تلف جداول الصفحات (Torn Writes / Double PT Alloc).
        {
            let _pg = crate::sched::acquire_sched_lock();
            for s in 0..MAX_TASKS {
                if s == slot { continue; }
                if let Some(ref t) = (*tasks)[s] {
                    let ob = KERNEL_STACKS_BASE + (s as u64) * (KERNEL_STACK_SIZE as u64 + 4096);
                    for i in 0..KERNEL_STACK_PAGES {
                        let phys = (*kphys)[s][i];
                        if phys != 0 { let _ = vmm::map_page_in(proc_aspace, ob + 4096 + (i as u64 * 4096), phys, vmm::PTE_WRITABLE); }
                    }
                    for i in 0..KERNEL_STACK_PAGES {
                        let _ = vmm::map_page_in(t.aspace_root, kstack_base + 4096 + (i as u64 * 4096), (*kphys)[slot][i], vmm::PTE_WRITABLE);
                    }
                }
            }
        } // SCHED_LOCK يُحرَّر هنا

        // تحميل قطع ELF
        // P58-fix: قبل البدء، تحقق من عدم تعارض مقاطع ذات خصائص متضاربة (Executable vs Writable)
        // على نفس صفحة 4KB. تعارض كهذا يُفضي إلى انتهاك W^X أو crash عند Instruction Fetch.
        for seg_i in 0..info.segment_count {
            let a = &info.segments[seg_i];
            if a.mem_size == 0 { continue; }
            let a_start = a.vaddr & !0xFFF;
            let a_end   = (a.vaddr + a.mem_size + 0xFFF) & !0xFFF;
            for seg_j in (seg_i + 1)..info.segment_count {
                let b = &info.segments[seg_j];
                if b.mem_size == 0 { continue; }
                let b_start = b.vaddr & !0xFFF;
                let b_end   = (b.vaddr + b.mem_size + 0xFFF) & !0xFFF;
                // هل يتشاركان صفحة؟
                if a_start < b_end && b_start < a_end {
                    // هل خصائصهما متضاربة؟ (executable != executable)
                    if a.executable != b.executable {
                        // P124-fix: استدعاء spawn_cleanup قبل الخروج بالخطأ.
                        // بدونه: إطارات مكدس النواة + proc_aspace تتسرب، والأخطر:
                        // الـ Cross-Mapping لمكدس النواة يبقى محقوناً في جداول صفحات
                        // جميع العمليات الحية (Dangling PTEs → UAF/corruption لاحقاً).
                        spawn_cleanup(slot, proc_aspace, kphys);
                        break 'spawn Err("sched: ELF segments with conflicting permissions share a 4KB page (W^X violation)");
                    }
                }
            }
        }

        for seg_i in 0..info.segment_count {
            let seg = &info.segments[seg_i];
            if seg.mem_size == 0 { continue; }
            let flags = if seg.executable { vmm::PTE_USER }
                        else if seg.writable { vmm::PTE_WRITABLE | vmm::PTE_USER | vmm::PTE_NO_EXEC }
                        else { vmm::PTE_USER | vmm::PTE_NO_EXEC };

            let start_page = seg.vaddr & !0xFFF;
            let end_page   = (seg.vaddr + seg.mem_size + 0xFFF) & !0xFFF;
            let page_count = ((end_page - start_page) / 4096) as usize;

            for p in 0..page_count {
                let page_virt = start_page + (p as u64 * 4096);
                let page_phys = if let Some(existing) = vmm::get_mapped_phys(proc_aspace, page_virt) {
                    vmm::update_page_flags_in(proc_aspace, page_virt, flags);
                    existing
                } else {
                    let phys = match mm::alloc_frame() {
                        Some(f) => f,
                        None    => { spawn_cleanup(slot, proc_aspace, kphys); break 'spawn Err("sched: no frame for ELF"); }
                    };
                    core::ptr::write_bytes(phys as *mut u8, 0, 4096);
                    if vmm::map_page_in(proc_aspace, page_virt, phys, flags).is_err() {
                        spawn_cleanup(slot, proc_aspace, kphys);
                        break 'spawn Err("sched: ELF map failed");
                    }
                    phys
                };

                let ps = page_virt; let pe = page_virt + 4096;
                let ds = seg.vaddr; let de = seg.vaddr + seg.file_size;
                if pe > ds && ps < de {
                    let cs = if ds > ps { ds } else { ps };
                    let ce = if de < pe { de } else { pe };
                    let src_off = (seg.file_offset + (cs - seg.vaddr)) as usize;
                    let dst_off = (cs - ps) as usize;
                    let len     = (ce - cs) as usize;
                    if src_off + len <= elf_data.len() {
                        core::ptr::copy_nonoverlapping(
                            elf_data.as_ptr().add(src_off),
                            (page_phys as *mut u8).add(dst_off), len);
                    }
                }
            }
        }

        // Phase 38-A: مكدس المستخدم — نحجز USER_STACK_INITIAL_PAGES (16KB) مبدئياً
        // المنطقة الافتراضية: [user_stack_virt .. user_stack_virt + USER_STACK_VIRT_SIZE)
        // الذاكرة الحقيقية: أسفل المنطقة (top-down) = الصفحات الأخيرة
        let user_stack_virt_base = USER_STACK_BASE + (slot as u64) * USER_STACK_VIRT_SIZE;
        let user_stack_virt      = user_stack_virt_base; // بداية المنطقة الافتراضية (للـ guard)

        // نحجز الصفحات من الأعلى للأسفل (top of region = stack top)
        let stack_flags = vmm::PTE_WRITABLE | vmm::PTE_USER | vmm::PTE_NO_EXEC;
        let stack_region_top = user_stack_virt_base + USER_STACK_VIRT_SIZE;

        for i in 0..USER_STACK_INITIAL_PAGES {
            let phys = match mm::alloc_frame() {
                Some(f) => f,
                None    => { spawn_cleanup(slot, proc_aspace, kphys); break 'spawn Err("sched: no frame for user stack"); }
            };
            core::ptr::write_bytes(phys as *mut u8, 0, 4096);
            // الصفحة الأخيرة = أعلى صفحة (stack top)
            let page_virt = stack_region_top - ((i as u64 + 1) * 4096);
            if vmm::map_page_in(proc_aspace, page_virt, phys, stack_flags).is_err() {
                spawn_cleanup(slot, proc_aspace, kphys);
                break 'spawn Err("sched: user stack map failed");
            }
        }

        // بناء سياق أولي عبر arch — نمرر العنوان الفيزيائي للكتابة الآمنة
        // kstack_top_phys = top of last stack page (phys < 2GB → identity mapped)
        let kstack_top_phys = (*kphys)[slot][KERNEL_STACK_PAGES - 1] + 4096;
        let user_stack_top = stack_region_top - 8; // أعلى المكدس (قمة المنطقة - 8)
        let init_ctx = unsafe {
            crate::arch::build_initial_context(kstack_top, kstack_top_phys, info.entry_point, user_stack_top)
        };

        // ⑱ ربط ports[1] بـ Name Server تلقائياً لكل عملية جديدة
        let mut init_ports = [task::IpcPort::empty(); task::MAX_PORTS];
        if let Some(ns_slot) = crate::sched::name_server_slot() {
            if ns_slot != slot {
                init_ports[1] = task::IpcPort { target_slot: ns_slot, active: true };
            }
        }

        (*tasks)[slot] = Some(Task {
            pid,
            // P88-fix: إنشاء المهمة بحالة Blocked (Embryo) بدلاً من Ready
            // يمنع أي AP من اختيارها وتنفيذها قبل اكتمال parent_pid وربط المنافذ في sys_spawn.
            // يتم تحريكها إلى Ready من sys_spawn بعد اكتمال جميع إعدادات الربط.
            state: TaskState::Blocked,
            aspace_root: proc_aspace,
            kernel_stack_top: kstack_top,
            context: init_ctx,
            ports:   init_ports,
            last_sender_pid: 0,
            arch_ctx: crate::arch::ArchContext::zeroed(),
            notifications: core::sync::atomic::AtomicU64::new(0),
            wait_mask: 0,
            waitpid_slot: usize::MAX, // P72-fix: حقل منفصل لانتظار الابن
            caps: crate::cap::empty_cspace(),
            priority: 8,
            vma: [None; crate::mm::vma::MAX_VMAS],
            parent_pid:  0,
            exit_code:   0,
            exit_signal: 0,
            ipc_blocked_dest: usize::MAX, // P106-fix: not IPC-blocked initially
            expected_reply_from: usize::MAX, // P142-fix: لا ينتظر ردًّا حالياً
            boost_saved_priority: 0,         // P153-fix: لا boost نشط
        });
        serial_log!("[spawn_elf] slot={} pid={} entry=0x{:x} ustack=0x{:x} aspace=0x{:x}",
            slot, pid, info.entry_point, stack_region_top - 8, proc_aspace);
        Ok(pid)

    };

    result
}

/// 4.4: تنظيف موارد spawn الفاشل — بدون IPC (لم تُربط ports بعد)
///
/// P85-fix: نُزيل Cross-Map مكدس النواة من جداول صفحات جميع العمليات الحية الأخرى
/// قبل تحرير الإطارات الفيزيائية — منع Use-After-Free / Dangling PTEs.
/// الخطوات:
///   1. إلغاء ربط صفحات المكدس من جدول صفحات كل عملية أخرى (t.aspace_root)
///   2. إلغاء الربط من جدول الإقلاع (boot_cr3 عبر unmap_page)
///   3. تحرير الإطارات الفيزيائية إلى PMM
unsafe fn spawn_cleanup(slot: usize, proc_aspace: u64, kphys: *mut [[u64; KERNEL_STACK_PAGES]; MAX_TASKS]) {
    let kstack_base = KERNEL_STACKS_BASE + (slot as u64) * (KERNEL_STACK_SIZE as u64 + 4096);

    // P85-fix: أُزل Cross-Map مكدس النواة الجديد من جداول صفحات العمليات الأخرى
    // هذه الصفحات حُقنت في الأسطر 86-88 من spawn_from_elf — يجب التراجع عنها قبل dealloc
    let tasks = crate::sched::tasks_ptr();
    for s in 0..MAX_TASKS {
        if s == slot { continue; }
        if let Some(ref t) = (*tasks)[s] {
            for i in 0..KERNEL_STACK_PAGES {
                let page_virt = kstack_base + 4096 + (i as u64 * 4096);
                // إلغاء الربط من جدول صفحات العملية s — بغض النظر عن نجاح map_page_in السابق
                let _ = vmm::unmap_page_in(t.aspace_root, page_virt);
            }
        }
    }

    // إلغاء الربط من boot_cr3 + تحرير الإطارات
    for i in 0..KERNEL_STACK_PAGES {
        let phys = (*kphys)[slot][i];
        if phys != 0 {
            vmm::unmap_page(kstack_base + 4096 + (i as u64 * 4096));
            mm::dealloc_frame(phys);
            (*kphys)[slot][i] = 0;
        }
    }

    if proc_aspace != 0 {
        vmm::free_user_address_space(proc_aspace);
    }

    // P137-fix: إزالة الـ sentinel الذي وضعناه في الخانة عند بداية spawn_from_elf
    // بدونه: تبقى الخانة تحتوي على Task::Dead بـ pid=0 ومحجوبة إلى الأبد
    (*crate::sched::tasks_ptr())[slot] = None;

    serial_log!("[sched] spawn_cleanup: slot={} cleaned (cross-maps revoked)", slot);
}
