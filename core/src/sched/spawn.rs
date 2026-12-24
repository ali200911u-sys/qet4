// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # sched/spawn.rs — إنشاء عمليات من ELF
///
/// يحتوي على: spawn_from_elf + spawn_cleanup (4.4 rollback)
/// نُقل من sched/mod.rs (5.3)

use crate::mm::{self, vmm};
use crate::mm::layout::{
    KERNEL_STACK_SIZE, KERNEL_STACK_PAGES,
    KERNEL_KSTACK_BASE,
    USER_CODE_BASE, USER_STACK_BASE,
    USER_STACK_VIRT_SIZE, USER_STACK_INITIAL_PAGES,
    USER_HEAP_BASE,
};
use crate::sched::{
    NEXT_PID,
    task::{self, TaskState},
};
use core::sync::atomic::Ordering;

/// P137-fix: قفل تخصيص خانات العمليات — يمنع سباق TOCTOU في SMP
static SPAWN_LOCK: crate::sync::SpinlockIrq<()> = crate::sync::SpinlockIrq::new(());
/// Req #6: مرجع عام لقفل الـ Spawn (يُستخدم من task_primitives.rs)
pub static SPAWN_LOCK_PUB: crate::sync::SpinlockIrq<()> = crate::sync::SpinlockIrq::new(());

/// 🆕 إنشاء عملية من ملف ELF64
pub fn spawn_from_elf(elf_data: &[u8]) -> Result<u64, &'static str> {
    use crate::elf;
    // تحقّق من نوع الملف (ET_EXEC أو ET_DYN PIE) وحساب إزاحة ASLR العشوائية للكود لـ ET_DYN
    let base_info = elf::parse_elf64_pie(
        elf_data,
        USER_CODE_BASE,
        USER_HEAP_BASE,
        Some(USER_CODE_BASE),
    )?;
    let info = if base_info.is_pie {
        let headroom_pages = USER_HEAP_BASE.saturating_sub(base_info.vaddr_max) / 4096;
        let max_aslr_pages = headroom_pages.min(512);
        if max_aslr_pages > 1 {
            let slide_pages = crate::crypto::csprng::generate_aslr_offset(max_aslr_pages);
            if slide_pages > 0 {
                elf::parse_elf64_pie(
                    elf_data,
                    USER_CODE_BASE,
                    USER_HEAP_BASE,
                    Some(USER_CODE_BASE + slide_pages * 4096),
                )?
            } else {
                base_info
            }
        } else {
            base_info
        }
    } else {
        base_info
    };

    if info.has_interp {
        return Err("sched: dynamic PT_INTERP ELF requires userspace loader");
    }

    // P194-fix: فحوصات ELF المبكرة أولاً قبل حجز أي خانة.
    let entry_ok = info.segments[..info.segment_count].iter().any(|s|
        s.executable && info.entry_point >= s.vaddr
        && info.entry_point < s.vaddr + s.mem_size
    );
    if !entry_ok {
        return Err("sched: entry point not in executable segment");
    }

    // Allocate `Box<Task>` on the kernel heap before locking `SCHED_STATE`.
    let boxed_task = crate::sched::Task::try_alloc_boxed(0, TaskState::Blocked, 8)
        .ok_or("sched: out of kernel heap for task")?;

    // P137-fix + P194-fix: حيازة SPAWN_LOCK + البحث عن خانة + حجزها ذريّاً (zero stack Task copy).
    let slot = {
        let _spawn_guard = SPAWN_LOCK.lock();
        let res = crate::sched::with_sched(|st| st.alloc_slot_with(boxed_task));
        match res {
            Ok(s) => s,
            Err(unused) => {
                drop(unused);
                return Err("sched: no free task slots");
            }
        }
    };

    let mut kstack_pages = [0u64; KERNEL_STACK_PAGES];
    let invalid_tg = crate::mm::aspace::INVALID_TG_IDX;

    // Req #20: ASLR — إزاحة عشوائية حتى 1MB (256 صفحة × 4KB)
    let aslr_offset = crate::crypto::csprng::generate_aslr_offset(256) * 4096;
    let stack_base = USER_STACK_BASE + (slot as u64) * USER_STACK_VIRT_SIZE + aslr_offset;
    let stack_end  = stack_base + USER_STACK_VIRT_SIZE;
    for seg in &info.segments[..info.segment_count] {
        let seg_end = seg.vaddr + seg.mem_size;
        if seg.vaddr < stack_end && seg_end > stack_base {
            spawn_cleanup(slot, 0, invalid_tg, &mut kstack_pages);
            return Err("sched: ELF segment overlaps user stack");
        }
    }

    let pid = NEXT_PID.fetch_add(1, Ordering::Relaxed);

    let result: Result<u64, &'static str> = 'spawn: {
        // SAFETY: Allocates fresh higher-half PML4/root cloned cleanly for new task address space.
        let proc_aspace = match unsafe { vmm::create_user_address_space() } {
            Ok(a)  => a,
            Err(e) => {
                spawn_cleanup(slot, 0, invalid_tg, &mut kstack_pages);
                break 'spawn Err(e);
            }
        };

        let tg_idx = match crate::mm::aspace::create_group(
            proc_aspace,
            0,
            pid,
            1,
            task::DEFAULT_MEM_QUOTA_PAGES,
        ) {
            Some(idx) => idx,
            None => {
                spawn_cleanup(slot, proc_aspace, invalid_tg, &mut kstack_pages);
                break 'spawn Err("sched: no free aspace groups");
            }
        };

        // Req#1: العنوان في نافذة النواة المشتركة (PML4[511]) — مرئي لجميع CR3s دون Cross-Map
        let kstack_hh = KERNEL_KSTACK_BASE + (slot as u64) * (KERNEL_STACK_SIZE as u64 + 4096);
        for i in 0..KERNEL_STACK_PAGES {
            let page_virt_hh = kstack_hh + 4096 + (i as u64 * 4096);
            let page_phys = match mm::alloc_frame() {
                Some(f) => f,
                None    => { spawn_cleanup(slot, proc_aspace, tg_idx, &mut kstack_pages); break 'spawn Err("sched: no frame for kstack"); }
            };
            kstack_pages[i] = page_phys;
            // SAFETY: Mapping fresh zeroed frame into reserved kernel stack slot window in shared higher half.
            let mapped = unsafe {
                vmm::map_page(page_virt_hh, page_phys, vmm::PTE_WRITABLE | vmm::PTE_NO_EXEC)
            };
            if mapped.is_err() {
                spawn_cleanup(slot, proc_aspace, tg_idx, &mut kstack_pages);
                break 'spawn Err("sched: kstack map failed");
            }
            // SAFETY: `page_phys` is a freshly allocated exclusive 4KB physical frame reachable via DPM.
            unsafe { core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(page_phys), 0, 4096); }
        }
        let kstack_top = kstack_hh + 4096 + KERNEL_STACK_SIZE as u64;

        // SAFETY: Broadcast TLB flush after mapping new shared higher-half kernel stack pages.
        unsafe { crate::platform::broadcast_tlb_flush(); }

        // P58-fix: تحقق من عدم تعارض مقاطع ذات خصائص متضاربة (Executable vs Writable) على نفس صفحة 4KB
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
                if a_start < b_end && b_start < a_end && a.executable != b.executable {
                    spawn_cleanup(slot, proc_aspace, tg_idx, &mut kstack_pages);
                    break 'spawn Err("sched: ELF segments with conflicting permissions share a 4KB page (W^X violation)");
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
                // SAFETY: `proc_aspace` is exclusively owned embryonic root; checks overlapping ELF segment mapping.
                let page_phys = if let Some(existing) = unsafe { vmm::get_mapped_phys(proc_aspace, page_virt) } {
                    // SAFETY: Updating flags on page owned exclusively by embryonic `proc_aspace`.
                    unsafe { vmm::update_page_flags_in(proc_aspace, page_virt, flags); }
                    existing
                } else {
                    let phys = match mm::alloc_frame() {
                        Some(f) => f,
                        None    => { spawn_cleanup(slot, proc_aspace, tg_idx, &mut kstack_pages); break 'spawn Err("sched: no frame for ELF"); }
                    };
                    // SAFETY: `phys` is a freshly allocated exclusive frame reachable via DPM.
                    unsafe { core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(phys), 0, 4096); }
                    // SAFETY: `proc_aspace` is exclusively owned by this spawn; mapping freshly zeroed frame.
                    if unsafe { vmm::map_page_in(proc_aspace, page_virt, phys, flags) }.is_err() {
                        unsafe { mm::dealloc_frame(phys); }
                        spawn_cleanup(slot, proc_aspace, tg_idx, &mut kstack_pages);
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
                    if src_off + len <= elf_data.len() && dst_off + len <= 4096 {
                        // SAFETY: `src_off + len <= elf_data.len()` and `dst_off + len <= 4096` within exclusive `page_phys`.
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                elf_data.as_ptr().add(src_off),
                                crate::mm::phys_to_virt_ptr(page_phys).add(dst_off),
                                len,
                            );
                        }
                    }
                }
            }
        }

        // تطبيق إزاحة الترحيل النسبية DT_RELA (`R_*_RELATIVE`) لملفات ET_DYN PIE
        if info.is_pie && info.pie_slide != 0 && info.dynamic.present {
            let mut reloc_err = false;
            let applied = elf::apply_pie_relative_relocs(
                elf_data,
                &info,
                crate::arch::ELF_REL_RELATIVE,
                |target_vaddr, relocated| {
                    if target_vaddr < USER_CODE_BASE || target_vaddr.saturating_add(8) > USER_HEAP_BASE {
                        reloc_err = true;
                        return;
                    }
                    let page0 = target_vaddr & !0xFFF;
                    let off = (target_vaddr & 0xFFF) as usize;
                    // SAFETY: `proc_aspace` is exclusively owned embryonic address space.
                    if let Some(p0) = unsafe { vmm::virt_to_phys(proc_aspace, page0) } {
                        if off <= 4096 - 8 {
                            // SAFETY: `off <= 4088` keeps 8-byte write inside single mapped page `p0`.
                            unsafe {
                                core::ptr::write_unaligned(
                                    crate::mm::phys_to_virt_ptr(p0).add(off) as *mut u64,
                                    relocated,
                                );
                            }
                        } else if let Some(p1) = unsafe { vmm::virt_to_phys(proc_aspace, page0 + 4096) } {
                            let bytes = relocated.to_le_bytes();
                            let first = 4096 - off;
                            // SAFETY: Bounds verified across adjacent mapped pages `p0` and `p1`.
                            unsafe {
                                core::ptr::copy_nonoverlapping(bytes.as_ptr(), crate::mm::phys_to_virt_ptr(p0).add(off), first);
                                core::ptr::copy_nonoverlapping(bytes.as_ptr().add(first), crate::mm::phys_to_virt_ptr(p1), 8 - first);
                            }
                        } else {
                            reloc_err = true;
                        }
                    } else {
                        reloc_err = true;
                    }
                },
            );
            if reloc_err {
                spawn_cleanup(slot, proc_aspace, tg_idx, &mut kstack_pages);
                break 'spawn Err("sched: PIE DT_RELA relocation targets unmapped range");
            }
            if applied > 0 {
                serial_log!("[spawn_elf] pid={} PIE slide=0x{:x} relocs={}\n", pid, info.pie_slide, applied);
            }
        }

        // Phase 38-A: مكدس المستخدم — نحجز USER_STACK_INITIAL_PAGES (16KB) مبدئياً
        let user_stack_virt_base = USER_STACK_BASE + (slot as u64) * USER_STACK_VIRT_SIZE;
        let stack_flags = vmm::PTE_WRITABLE | vmm::PTE_USER | vmm::PTE_NO_EXEC;
        let stack_region_top = user_stack_virt_base + USER_STACK_VIRT_SIZE;

        for i in 0..USER_STACK_INITIAL_PAGES {
            let phys = match mm::alloc_frame() {
                Some(f) => f,
                None    => { spawn_cleanup(slot, proc_aspace, tg_idx, &mut kstack_pages); break 'spawn Err("sched: no frame for user stack"); }
            };
            // SAFETY: `phys` is a freshly allocated exclusive frame reachable via DPM.
            unsafe { core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(phys), 0, 4096); }
            let page_virt = stack_region_top - ((i as u64 + 1) * 4096);
            // SAFETY: Mapping user stack frame into exclusive embryonic `proc_aspace`.
            if unsafe { vmm::map_page_in(proc_aspace, page_virt, phys, stack_flags) }.is_err() {
                unsafe { mm::dealloc_frame(phys); }
                spawn_cleanup(slot, proc_aspace, tg_idx, &mut kstack_pages);
                break 'spawn Err("sched: user stack map failed");
            }
        }

        // تهيئة مقطع PT_TLS للخيط الرئيسي (Variant II على x86_64، Variant I على ARM64/RISC-V)
        let mut tls_base: u64 = 0;
        if info.tls.present && info.tls.mem_size > 0 {
            if info.tls.mem_size > 256 * 4096 || info.tls.file_size > info.tls.mem_size {
                spawn_cleanup(slot, proc_aspace, tg_idx, &mut kstack_pages);
                break 'spawn Err("sched: invalid PT_TLS size");
            }
            let align = (info.tls.align.max(16)).min(4096).next_power_of_two() as usize;
            let mem_sz = info.tls.mem_size as usize;
            #[cfg(target_arch = "x86_64")]
            let (total_bytes, data_off_in_block, tls_ptr_offset) = {
                let aligned_memsz = (mem_sz + align - 1) & !(align - 1);
                (aligned_memsz + 16, 0usize, aligned_memsz)
            };
            #[cfg(not(target_arch = "x86_64"))]
            let (total_bytes, data_off_in_block, tls_ptr_offset) = {
                let tcb_sz = 16usize.max(align);
                let ptr_off = if cfg!(target_arch = "riscv64") { tcb_sz } else { 0 };
                (tcb_sz + mem_sz, tcb_sz, ptr_off)
            };

            let tls_pages = (total_bytes + 4095) / 4096;
            let tls_virt = match crate::mm::aspace::with_group_mut(tg_idx, |g| {
                let v = crate::mm::vma::find_free_virt(&g.vma, tls_pages)?;
                if !crate::mm::vma::vma_insert(
                    &mut g.vma,
                    crate::mm::vma::VmaRegion {
                        virt_start: v,
                        page_count: tls_pages,
                        prot: crate::mm::vma::PROT_READ | crate::mm::vma::PROT_WRITE,
                    },
                ) {
                    return None;
                }
                g.mem_pages.fetch_add(tls_pages, Ordering::Relaxed);
                Some(v)
            }).flatten() {
                Some(v) => v,
                None => {
                    spawn_cleanup(slot, proc_aspace, tg_idx, &mut kstack_pages);
                    break 'spawn Err("sched: no VMA space for PT_TLS");
                }
            };

            let tls_flags = vmm::PTE_WRITABLE | vmm::PTE_USER | vmm::PTE_NO_EXEC;
            for p in 0..tls_pages {
                let phys = match mm::alloc_frame() {
                    Some(f) => f,
                    None => {
                        spawn_cleanup(slot, proc_aspace, tg_idx, &mut kstack_pages);
                        break 'spawn Err("sched: no frame for PT_TLS");
                    }
                };
                // SAFETY: `phys` is a freshly allocated exclusive frame reachable via DPM.
                unsafe { core::ptr::write_bytes(crate::mm::phys_to_virt_ptr(phys), 0, 4096); }
                let page_virt = tls_virt + (p as u64) * 4096;
                // SAFETY: Mapping TLS frame into embryonic `proc_aspace`.
                if unsafe { vmm::map_page_in(proc_aspace, page_virt, phys, tls_flags) }.is_err() {
                    unsafe { mm::dealloc_frame(phys); }
                    spawn_cleanup(slot, proc_aspace, tg_idx, &mut kstack_pages);
                    break 'spawn Err("sched: PT_TLS map failed");
                }
            }

            let fsize = info.tls.file_size as usize;
            let foff = info.tls.file_offset as usize;
            if fsize > 0 && foff.saturating_add(fsize) <= elf_data.len() {
                let mut copied = 0usize;
                while copied < fsize {
                    let cur_vaddr = tls_virt + (data_off_in_block + copied) as u64;
                    let page_v = cur_vaddr & !0xFFF;
                    let page_off = (cur_vaddr & 0xFFF) as usize;
                    let chunk = (4096 - page_off).min(fsize - copied);
                    // SAFETY: `cur_vaddr` lies within TLS pages mapped into embryonic `proc_aspace` above.
                    if let Some(paddr) = unsafe { vmm::virt_to_phys(proc_aspace, page_v) } {
                        // SAFETY: Source and destination ranges verified inside slice and 4KB page.
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                elf_data.as_ptr().add(foff + copied),
                                crate::mm::phys_to_virt_ptr(paddr).add(page_off),
                                chunk,
                            );
                        }
                    }
                    copied += chunk;
                }
            }

            tls_base = tls_virt + tls_ptr_offset as u64;
            #[cfg(target_arch = "x86_64")]
            {
                let tcb_page = tls_base & !0xFFF;
                let tcb_off = (tls_base & 0xFFF) as usize;
                // SAFETY: `tls_base` points inside mapped TCB page of `proc_aspace`.
                if let Some(paddr) = unsafe { vmm::virt_to_phys(proc_aspace, tcb_page) } {
                    // SAFETY: `aligned_memsz` is >=16-aligned so `tcb_off <= 4080`, 8 bytes fit within page.
                    unsafe {
                        core::ptr::write_unaligned(
                            crate::mm::phys_to_virt_ptr(paddr).add(tcb_off) as *mut u64,
                            tls_base,
                        );
                    }
                }
            }
        }

        let kstack_top_phys = kstack_pages[KERNEL_STACK_PAGES - 1] + 4096;
        let user_stack_top = stack_region_top - 8;
        // SAFETY: `kstack_top_phys` points to top of mapped zeroed kernel stack for `slot`.
        let init_ctx = unsafe {
            crate::arch::build_initial_context(kstack_top, kstack_top_phys, info.entry_point, user_stack_top)
        };

        crate::sched::set_kstack_phys(slot, &kstack_pages);
        crate::sched::with_sched(|st| {
            if let Some(t) = st.task_mut(slot) {
                t.pid = pid;
                t.tgid = pid;
                t.tg_idx = tg_idx;
                t.tls_base = tls_base;
                t.state = TaskState::Blocked;
                t.aspace_root = proc_aspace;
                t.kernel_stack_top = kstack_top;
                t.context = init_ctx;
                t.stack_guard_bottom = stack_base;
            }
            crate::sched::set_slot_meta(slot, pid, proc_aspace);
            crate::sched::set_slot_tg(slot, tg_idx);
        });
        serial_log!("[spawn_elf] slot={} pid={} entry=0x{:x} ustack=0x{:x} aspace=0x{:x} tls=0x{:x}\n",
            slot, pid, info.entry_point, stack_region_top - 8, proc_aspace, tls_base);
        Ok(pid)
    };

    result
}

/// 4.4: تنظيف موارد spawn الفاشل — بدون IPC (لم تُربط ports بعد)
fn spawn_cleanup(slot: usize, proc_aspace: u64, tg_idx: usize, kstack_pages: &mut [u64; KERNEL_STACK_PAGES]) {
    let kstack_hh = KERNEL_KSTACK_BASE + (slot as u64) * (KERNEL_STACK_SIZE as u64 + 4096);

    let mut any_mapped = false;
    for i in 0..KERNEL_STACK_PAGES {
        if kstack_pages[i] != 0 {
            // SAFETY: Unmapping embryonic kernel stack pages belonging exclusively to failed `slot`.
            unsafe { vmm::unmap_page(kstack_hh + 4096 + (i as u64 * 4096)); }
            any_mapped = true;
        }
    }
    if any_mapped {
        // SAFETY: Broadcast TLB flush after unmapping kernel stack pages before freeing frames.
        unsafe { crate::platform::broadcast_tlb_flush(); }
    }
    for i in 0..KERNEL_STACK_PAGES {
        let phys = kstack_pages[i];
        if phys != 0 {
            // SAFETY: Stack unmapped and TLB flushed; physical frame has no remaining references.
            unsafe { mm::dealloc_frame(phys); }
            kstack_pages[i] = 0;
        }
    }

    if tg_idx != crate::mm::aspace::INVALID_TG_IDX {
        if let Some((freed_cr3, _)) = crate::mm::aspace::release_thread_ref(tg_idx) {
            if freed_cr3 != 0 {
                // SAFETY: Embryonic address space was never scheduled on any CPU.
                unsafe { vmm::free_user_address_space(freed_cr3); }
            }
        }
    } else if proc_aspace != 0 {
        // SAFETY: Embryonic address space was never scheduled on any CPU.
        unsafe { vmm::free_user_address_space(proc_aspace); }
    }

    // P137-fix: إزالة الـ sentinel الذي وضعناه في الخانة عند بداية spawn_from_elf وتحرير Box<Task> خارج القفل
    let removed_task = crate::sched::with_sched(|st| {
        let old = st.take_slot(slot);
        st.rq.remove(slot);
        crate::sched::set_slot_meta(slot, 0, 0);
        crate::sched::set_slot_tg(slot, crate::mm::aspace::INVALID_TG_IDX);
        old
    });
    drop(removed_task);

    serial_log!("[sched] spawn_cleanup: slot={} cleaned (HHDM — no cross-maps needed)", slot);
}

fn extract_q4rd_init(data: &[u8]) -> Option<&[u8]> {
    use qet4_abi::syscall::{
        Q4RD_ENTRY_SIZE, Q4RD_HEADER_SIZE, Q4RD_MAGIC, Q4RD_MAX_ENTRIES, Q4RD_VERSION,
    };
    if data.len() < Q4RD_HEADER_SIZE || data[0..4] != Q4RD_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes([data[4], data[5], data[6], data[7]]);
    let count = u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
    let total_size = u32::from_le_bytes([data[12], data[13], data[14], data[15]]) as usize;
    if version != Q4RD_VERSION || count == 0 || count > Q4RD_MAX_ENTRIES || total_size > data.len() {
        return None;
    }
    if Q4RD_HEADER_SIZE + count * Q4RD_ENTRY_SIZE > total_size {
        return None;
    }
    for i in 0..count {
        let base = Q4RD_HEADER_SIZE + i * Q4RD_ENTRY_SIZE;
        let ename = &data[base..base + 32];
        let elen = ename.iter().position(|&c| c == 0).unwrap_or(32);
        if &ename[..elen] == b"init" {
            let off = u32::from_le_bytes([data[base + 32], data[base + 33], data[base + 34], data[base + 35]]) as usize;
            let sz = u32::from_le_bytes([data[base + 36], data[base + 37], data[base + 38], data[base + 39]]) as usize;
            if off <= total_size && sz <= total_size - off {
                return Some(&data[off..off + sz]);
            }
            return None;
        }
    }
    None
}

/// إطلاق مهمة المستخدم الجذرية (init / PID 1) من الـ Initramfs وتفويضها بالصلاحيات الأولية
pub fn bootstrap_root_task(boot: &crate::hal::boot::BootInfo) -> Result<u64, &'static str> {
    use crate::cap::{Capability, CapType, CAP_GRANT, CAP_READ, CAP_WRITE};
    use crate::mm::PAGE_SIZE;
    use crate::mm::layout::USER_INITRD_BASE;
    use crate::mm::vma::{vma_insert, VmaRegion, PROT_INITRD, PROT_READ};
    use crate::mm::vmm::{map_page_in, unmap_page_in, PTE_NO_EXEC, PTE_SHM, PTE_USER};

    if boot.initrd_start == 0 || boot.initrd_size == 0 {
        serial_log!("[bootstrap] No initrd provided — skipping Root Task spawn\n");
        return Ok(0);
    }

    serial_log!(
        "[bootstrap] Initramfs @ phys={:#x} size={} KB\n",
        boot.initrd_start,
        boot.initrd_size / 1024
    );

    let initrd_virt = crate::mm::layout::phys_to_virt(boot.initrd_start) as *const u8;
    // SAFETY: `boot.validate()` verified initrd physical range and `phys_to_virt` maps via HHDM.
    let initrd_slice = unsafe { core::slice::from_raw_parts(initrd_virt, boot.initrd_size as usize) };

    // استخراج ELF الخاص بـ init من Q4RD (أو قبول ELF مباشر للتوافق)
    let init_elf = if let Some(elf) = extract_q4rd_init(initrd_slice) {
        elf
    } else if initrd_slice.len() >= 4 && &initrd_slice[0..4] == b"\x7fELF" {
        initrd_slice
    } else {
        return Err("bootstrap: unrecognized initrd format (expected Q4RD or ELF)");
    };

    let pid = spawn_from_elf(init_elf)?;
    let slot = crate::sched::find_task_slot(pid).ok_or("bootstrap: root slot vanished")?;

    // ربط كامل initramfs للقراءة فقط في فضاء عنوان init (USER_INITRD_BASE)
    let pages = ((boot.initrd_size as usize) + PAGE_SIZE - 1) / PAGE_SIZE;
    let phys_base = boot.initrd_start & !0xFFFu64;
    let root_cr3 = crate::sched::with_task(slot, |t| t.aspace_root).unwrap_or(0);
    if root_cr3 == 0 {
        return Err("bootstrap: invalid root address space");
    }

    let ro_flags = PTE_USER | PTE_NO_EXEC | PTE_SHM;
    for i in 0..pages {
        let p = phys_base + (i * PAGE_SIZE) as u64;
        let v = USER_INITRD_BASE + (i * PAGE_SIZE) as u64;
        // SAFETY: Mapping read-only shared initrd physical range into embryonic root address space.
        if unsafe { map_page_in(root_cr3, v, p, ro_flags) }.is_err() {
            for j in 0..i {
                // SAFETY: Rollback initrd mappings on failure.
                unsafe { unmap_page_in(root_cr3, USER_INITRD_BASE + (j * PAGE_SIZE) as u64); }
            }
            return Err("bootstrap: failed to map initrd into init");
        }
    }

    let root_tg_idx = crate::sched::slot_tg_idx(slot);
    crate::mm::aspace::with_group_mut(root_tg_idx, |g| {
        g.mem_quota = crate::sched::task::SYSTEM_MEM_QUOTA_PAGES;
        let _ = vma_insert(
            &mut g.vma,
            VmaRegion {
                virt_start: USER_INITRD_BASE,
                page_count: pages,
                prot: PROT_READ | PROT_INITRD,
            },
        );
    });
    crate::sched::with_task_mut(slot, |t| {
        t.priority = 2; // أولوية نظام عالية لإدارة إقلاع الخدمات
    });

    // منح init الصلاحيات الجذرية الدقيقة مع حق التفويض CAP_GRANT (بدون Wildcards)
    let _ = crate::sched::kernel_grant_cap(slot, Capability::new(CapType::Spawn, 0, CAP_WRITE | CAP_GRANT));
    let _ = crate::sched::kernel_grant_cap(slot, Capability::new(CapType::Untyped, 0, CAP_READ | CAP_WRITE | CAP_GRANT));
    let _ = crate::sched::kernel_grant_cap(slot, Capability::new(CapType::Endpoint, pid, CAP_WRITE | CAP_GRANT));
    let _ = crate::sched::kernel_grant_cap(slot, Capability::new(CapType::Io, 0, CAP_READ | CAP_WRITE | CAP_GRANT));
    let _ = crate::sched::kernel_grant_cap(slot, Capability::new(CapType::Io, 0x60, CAP_READ | CAP_WRITE | CAP_GRANT));
    let _ = crate::sched::kernel_grant_cap(slot, Capability::new(CapType::Io, 0xCF8, CAP_READ | CAP_WRITE | CAP_GRANT));
    let _ = crate::sched::kernel_grant_cap(slot, Capability::new(CapType::Irq, 1, CAP_READ | CAP_WRITE | CAP_GRANT));
    let _ = crate::sched::kernel_grant_cap(slot, Capability::new(CapType::Irq, 12, CAP_READ | CAP_WRITE | CAP_GRANT));
    let _ = crate::sched::kernel_grant_cap(slot, Capability::new(CapType::Irq, 32, CAP_READ | CAP_WRITE | CAP_GRANT));

    if let Some(fb) = crate::mm::get_framebuffer() {
        let fb_phys = fb.phys_addr & !0xFFFu64;
        if fb_phys != 0 {
            let _ = crate::sched::kernel_grant_cap(
                slot,
                Capability::new(CapType::DeviceMap, fb_phys, CAP_READ | CAP_WRITE | CAP_GRANT),
            );
        }
    }

    crate::drivers::pci::for_each_mmio_bar(|bar_phys, irq_line, class_code| {
        if class_code != 0x06 {
            let _ = crate::sched::kernel_grant_cap(
                slot,
                Capability::new(CapType::DeviceMap, bar_phys, CAP_READ | CAP_WRITE | CAP_GRANT),
            );
            if irq_line != 0 && irq_line != 0xFF && irq_line < 240 {
                let _ = crate::sched::kernel_grant_cap(
                    slot,
                    Capability::new(CapType::Irq, irq_line as u64, CAP_READ | CAP_WRITE | CAP_GRANT),
                );
            }
        }
    });

    crate::sched::wake_task(slot);
    serial_log!("[bootstrap] Root Task (init) spawned: pid={} mapped initrd ({} pages)\n", pid, pages);
    Ok(pid)
}

#[derive(Clone)]
struct TaskSpawnArgs {
    argv: alloc::vec::Vec<u8>,
    envp: alloc::vec::Vec<u8>,
}

static SPAWN_TASK_ARGS: crate::sync::SpinlockIrq<[Option<TaskSpawnArgs>; task::MAX_TASKS]> =
    crate::sync::SpinlockIrq::new([const { None }; task::MAX_TASKS]);

pub fn set_task_args(slot: usize, argv: alloc::vec::Vec<u8>, envp: alloc::vec::Vec<u8>) {
    if slot >= task::MAX_TASKS { return; }
    let mut table = SPAWN_TASK_ARGS.lock();
    table[slot] = Some(TaskSpawnArgs { argv, envp });
}

pub fn clear_task_args(slot: usize) {
    if slot >= task::MAX_TASKS { return; }
    let mut table = SPAWN_TASK_ARGS.lock();
    table[slot] = None;
}

/// نسخ معطيات الإطلاق (`argv` و`envp`) إلى بافر المستخدم عبر `SYS_GET_ARGS`
pub fn read_task_args(slot: usize, out_ptr: u64, out_cap: usize) -> u64 {
    use qet4_abi::syscall::SpawnArgsHeader;
    if slot >= task::MAX_TASKS { return u64::MAX; }

    let (argv_copy, envp_copy) = {
        let table = SPAWN_TASK_ARGS.lock();
        match &table[slot] {
            Some(a) => (a.argv.clone(), a.envp.clone()),
            None    => (alloc::vec::Vec::new(), alloc::vec::Vec::new()),
        }
    };

    let packed_lens = (argv_copy.len() as u64) | ((envp_copy.len() as u64) << 32);
    if out_ptr == 0 && out_cap == 0 {
        return packed_lens;
    }

    let hdr_size = core::mem::size_of::<SpawnArgsHeader>();
    let total_needed = hdr_size + argv_copy.len() + envp_copy.len();
    if out_cap < total_needed || !vmm::validate_user_buffer(out_ptr, total_needed, true) {
        return u64::MAX;
    }

    let hdr = SpawnArgsHeader {
        argv_len: argv_copy.len() as u32,
        envp_len: envp_copy.len() as u32,
    };
    // SAFETY: `vmm::validate_user_buffer` verified writable user buffer for `total_needed` bytes at `out_ptr`.
    unsafe {
        crate::mm::user_ptr::write_user(out_ptr, hdr);
        if !argv_copy.is_empty() {
            crate::mm::user_ptr::copy_to_user_slice(out_ptr + hdr_size as u64, &argv_copy);
        }
        if !envp_copy.is_empty() {
            crate::mm::user_ptr::copy_to_user_slice(
                out_ptr + (hdr_size + argv_copy.len()) as u64,
                &envp_copy,
            );
        }
    }
    packed_lens
}
