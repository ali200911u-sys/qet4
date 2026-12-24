// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.


/// # Req #40: User-Space Driver Capability & Direct I/O Framework
///
/// نداءات نظام تمكّن مشغلات فضاء المستخدم (Ring 3) من:
/// 1. `sys_device_map_mmio`   — ربط سجلات MMIO الجهاز في فضاء عناوين المشغل
/// 2. `sys_irq_bind_endpoint` — ربط مقاطعة الجهاز بمنفذ IPC للمشغل
/// 3. `sys_pci_config_read`   — قراءة سجلات PCI Configuration Space
///
/// المبدأ المعماري (seL4): النواة لا تحتوي كود مشغل — فقط بدائيات محكومة بـ Capabilities.
/// المرجع: seL4 User-Level Device Drivers & Fuchsia Driver Framework.

use crate::sched;
use crate::mm::vmm::{self, map_page_in, PTE_WRITABLE, PTE_USER, PTE_PCD, PTE_NO_EXEC};
use crate::mm::PAGE_SIZE;
use crate::mm::layout::{USER_CODE_BASE, USER_SPACE_END};
use crate::mm::vma::{VmaRegion, vma_insert, vma_remove, check_hint, PROT_READ, PROT_WRITE}; // [NQ1]
use crate::cap::{CapType, CAP_WRITE, CAP_READ};

// ── الحدود الأمنية ────────────────────────────────────────────────────────────

/// الحد الأقصى لحجم MMIO BAR يمكن ربطه في طلب واحد (8MB)
const MAX_MMIO_MAP_PAGES: usize = 2048; // 8MB

// ── Req #40.1: sys_device_map_mmio ───────────────────────────────────────────

/// ربط نطاق MMIO الجهاز في فضاء عناوين مشغل المستخدم
///
/// # المعاملات
/// - `bar_paddr`: العنوان الفيزيائي لـ BAR (يجب أن يكون MMIO شرعي)
/// - `size_bytes`: حجم النطاق بالبايت
/// - `virt_hint`: عنوان افتراضي مقترح في فضاء المشغل (يجب أن يكون محاذياً لـ 4KB)
///
/// # الأمان
/// - تُحرَّم ما لم تملك العملية `CapType::DeviceMap` مع `CAP_WRITE`
/// - يُرفض أي عنوان في نطاق النواة أو APIC
/// - الربط بأعلام Uncached (PTE_PCD) — ضروري لسجلات العتاد
///
/// # Returns
/// عنوان افتراضي في فضاء المشغل عند النجاح، أو `u64::MAX` عند الفشل
pub fn sys_device_map_mmio(bar_paddr: u64, size_bytes: u64, virt_hint: u64) -> u64 {
    use qet4_abi::layout::KERNEL_AREA_END;

    // 1. التحقق من الصلاحية (DeviceMap + CAP_WRITE)
    let slot = sched::current_slot();
    if !sched::check_cap_target(slot, CapType::DeviceMap, bar_paddr & !0xFFF, CAP_WRITE) {
        serial_log!("[device_map] EACCES: slot {} lacks DeviceMap cap for {:#x}\n",
                    slot, bar_paddr);
        return u64::MAX;
    }

    if size_bytes == 0 || virt_hint == 0 { return u64::MAX; }

    let phys_base = bar_paddr & !0xFFFu64;
    let virt_base = virt_hint  & !0xFFFu64;
    let pages = ((size_bytes + PAGE_SIZE as u64 - 1) / PAGE_SIZE as u64) as usize;

    if pages > MAX_MMIO_MAP_PAGES {
        serial_log!("[device_map] ERANGE: {} pages exceeds max {}\n", pages, MAX_MMIO_MAP_PAGES);
        return u64::MAX;
    }

    let virt_end = virt_base.saturating_add(pages as u64 * PAGE_SIZE as u64);
    if virt_base < USER_CODE_BASE || virt_end > USER_SPACE_END { return u64::MAX; }

    let phys_end = phys_base.saturating_add(pages as u64 * PAGE_SIZE as u64);
    if crate::platform::is_protected_mmio(phys_base, phys_end) { return u64::MAX; }

    if phys_base < KERNEL_AREA_END || crate::mm::is_ram_range(phys_base, phys_end) {
        return u64::MAX;
    }

    if !crate::drivers::pci::is_valid_mmio_bar(phys_base, pages * PAGE_SIZE) {
        serial_log!("[device_map] EINVAL: {:#x}+{}p not a valid MMIO BAR\n", phys_base, pages);
        return u64::MAX;
    }

    let flags = PTE_WRITABLE | PTE_USER | PTE_PCD | PTE_NO_EXEC;

    // [NQ1] فحص تصادم VMA وجلب CR3 ثم تحرير الأقفال قبل حلقة map_page_in
    let tg_idx = sched::slot_tg_idx(slot);
    let cr3 = match sched::with_task(slot, |t| t.aspace_root) {
        Some(c) if c != 0 => c,
        _ => return u64::MAX,
    };
    let vma_free = crate::mm::aspace::with_group(tg_idx, |g| check_hint(&g.vma, virt_base, pages))
        .unwrap_or(false);
    if !vma_free { return u64::MAX; }

    for i in 0..pages {
        let p = phys_base + (i * PAGE_SIZE) as u64;
        let v = virt_base + (i * PAGE_SIZE) as u64;
        // SAFETY: `phys_base..phys_end` validated as non-RAM PCI MMIO BAR and `virt_base..virt_end` unused in group VMA.
        if unsafe { map_page_in(cr3, v, p, flags) }.is_err() {
            for j in 0..i {
                let v_unmap = virt_base + (j * PAGE_SIZE) as u64;
                // SAFETY: Rollback MMIO mappings after partial failure.
                unsafe { vmm::unmap_page_in(cr3, v_unmap); }
            }
            serial_log!("[device_map] ERR: map_page_in failed at page {}/{}\n", i, pages);
            return u64::MAX;
        }
    }

    let region = VmaRegion { virt_start: virt_base, page_count: pages, prot: PROT_READ | PROT_WRITE };
    crate::mm::aspace::with_group_mut(tg_idx, |g| {
        vma_insert(&mut g.vma, region);
    });

    serial_log!("[device_map] mapped {:#x}..{:#x} → virt {:#x} ({} pages, UC)\n",
                phys_base, phys_end, virt_base, pages);
    virt_base
}

// ── Req #40.2: sys_irq_bind_endpoint ─────────────────────────────────────────

pub fn sys_irq_bind_endpoint(irq_line: u64, waitset_slot: u64) -> u64 {
    let caller_slot = sched::current_slot();
    if !sched::check_cap_target(caller_slot, CapType::Irq, irq_line, CAP_READ) {
        return u64::MAX; // EACCES
    }

    if irq_line >= 240 {
        serial_log!("[irq_bind] EINVAL: irq_line {} out of range\n", irq_line);
        return u64::MAX;
    }
    let irq = irq_line as u8;

    let ws_slot = waitset_slot as usize;
    if ws_slot >= crate::cap::CSPACE_SIZE { return u64::MAX; }

    let result = crate::irq::direct::register_user_irq_endpoint(irq, caller_slot, ws_slot);
    if result {
        serial_log!("[irq_bind] IRQ{} → slot{} (Waitset:{}) registered\n",
                    irq, caller_slot, ws_slot);
        0
    } else {
        serial_log!("[irq_bind] ERR: failed to register IRQ{}\n", irq);
        u64::MAX
    }
}

// ── Req #40.3: sys_pci_config_read ───────────────────────────────────────────

pub fn sys_pci_config_read(packed: u64, ext_offset: u64) -> u64 {
    let caller_slot = sched::current_slot();
    if !sched::check_cap_target(caller_slot, CapType::Io, 0xCF8, CAP_READ) {
        return u64::MAX;
    }

    let func   = ((packed >> 8)  & 0x7)  as u8;
    let device = ((packed >> 16) & 0x1F) as u8;
    let bus    = ((packed >> 21) & 0xFF) as u8;
    let offset = if ext_offset != 0 {
        ext_offset as u16
    } else {
        (packed & 0xFF) as u16
    };

    if (offset & 0x3) != 0 || offset >= 4096 { return u64::MAX; }
    if offset >= 256 && !crate::drivers::pci::has_ecam() { return u64::MAX; }

    crate::drivers::pci::pci_config_read32_ext(bus, device, func, offset) as u64
}

/// `sys_pci_enum(idx, out_info_ptr) -> count (if out_info_ptr == 0) | 0 | u64::MAX`
pub fn sys_pci_enum(idx: u64, out_info_ptr: u64) -> u64 {
    let caller_slot = sched::current_slot();
    if !sched::check_cap_target(caller_slot, CapType::Io, 0xCF8, CAP_READ)
        && !sched::check_cap(caller_slot, CapType::DeviceMap, CAP_READ)
    {
        return u64::MAX;
    }

    if out_info_ptr == 0 {
        return crate::drivers::pci::device_count() as u64;
    }

    let info_size = core::mem::size_of::<qet4_abi::syscall::UserPciDeviceInfo>();
    if !vmm::validate_user_buffer(out_info_ptr, info_size, true) {
        return u64::MAX;
    }

    let dev = match crate::drivers::pci::get_device(idx as usize) {
        Some(d) => d,
        None => return u64::MAX,
    };

    // SAFETY: `vmm::validate_user_buffer` checked aligned writable `UserPciDeviceInfo` destination.
    unsafe {
        crate::mm::user_ptr::write_user(out_info_ptr, dev);
    }
    0
}

// ── Req #40.4: sys_device_unmap_mmio ─────────────────────────────────────────

pub fn sys_device_unmap_mmio(virt_base: u64, size_bytes: u64) -> u64 {
    if size_bytes == 0 { return u64::MAX; }

    let virt = virt_base & !0xFFFu64;
    let pages = ((size_bytes + PAGE_SIZE as u64 - 1) / PAGE_SIZE as u64) as usize;
    if pages == 0 || pages > MAX_MMIO_MAP_PAGES { return u64::MAX; }

    let virt_end = match virt.checked_add((pages as u64).saturating_mul(PAGE_SIZE as u64)) {
        Some(e) => e,
        None    => return u64::MAX,
    };
    if virt < USER_CODE_BASE || virt_end > USER_SPACE_END { return u64::MAX; }

    let slot = sched::current_slot();
    let cr3 = match sched::with_task(slot, |t| t.aspace_root) {
        Some(c) => c,
        None    => return u64::MAX,
    };

    // التحقق من العنوان الفيزيائي الفعلي لأول صفحة BAR قبل فحص CapType::DeviceMap
    // SAFETY: Querying caller's own page table to validate MMIO mapping flags and physical BAR target.
    let (first_pte, first_phys) = match unsafe {
        (vmm::get_mapped_pte(cr3, virt), vmm::get_mapped_phys(cr3, virt))
    } {
        (Some(pte), Some(phys)) => (pte, phys & !0xFFFu64),
        _ => return u64::MAX,
    };
    if (first_pte & PTE_USER) == 0 || (first_pte & PTE_PCD) == 0 {
        return u64::MAX;
    }

    if !sched::check_cap_target(slot, CapType::DeviceMap, first_phys, CAP_WRITE) {
        serial_log!("[device_unmap] EACCES: slot {} lacks DeviceMap cap for phys {:#x}\n", slot, first_phys);
        return u64::MAX;
    }

    for i in 0..pages {
        let v = virt + (i * PAGE_SIZE) as u64;
        let expected_phys = first_phys + (i * PAGE_SIZE) as u64;
        // SAFETY: Unmapping only `PTE_USER | PTE_PCD` pages belonging to the verified contiguous physical BAR.
        unsafe {
            if let (Some(pte), Some(phys)) = (vmm::get_mapped_pte(cr3, v), vmm::get_mapped_phys(cr3, v)) {
                if (pte & PTE_USER) != 0 && (pte & PTE_PCD) != 0 && (phys & !0xFFFu64) == expected_phys {
                    vmm::unmap_page_in(cr3, v);
                }
            }
        }
    }

    serial_log!("[device_unmap] unmapped virt {:#x} (phys {:#x}, {} pages)\n", virt, first_phys, pages);

    let tg_idx = sched::slot_tg_idx(slot);
    crate::mm::aspace::with_group_mut(tg_idx, |g| {
        vma_remove(&mut g.vma, virt, pages);
    });

    0
}

/// `SYS_PCI_CFG_CTRL(bdf_packed, op, vec_or_arg, _unused) -> val_or_0 | errno`
///
/// يضبط إعدادات جهاز PCI (Bus Master / MSI / تعطيل INTx) بعد التحقق الصارم من ملكية
/// قدرة `CapType::DeviceMap` على أحد BARs الـ MMIO الخاصة بنفس الجهاز (أو `Io(0xCF8)` عند غياب BARs).
pub fn sys_pci_cfg_ctrl(bdf_packed: u64, op: u64, vec_or_arg: u64, _arg4: u64) -> u64 {
    use qet4_abi::errno;
    use qet4_abi::syscall::{
        PCI_CTRL_ALLOC_MSI, PCI_CTRL_DISABLE_INTX, PCI_CTRL_ENABLE_BUS_MASTER,
    };

    if bdf_packed > 0xFFFF {
        return errno::err(errno::EINVAL);
    }
    let bus = ((bdf_packed >> 8) & 0xFF) as u8;
    let dev = ((bdf_packed >> 3) & 0x1F) as u8;
    let func = (bdf_packed & 0x07) as u8;

    let Some(info) = crate::drivers::pci::find_device_by_bdf(bus, dev, func) else {
        return errno::err(errno::ENOENT);
    };

    let caller_slot = sched::current_slot();
    let mut has_mmio_bar = false;
    let mut authorized = false;
    for bar in &info.bars[..info.bar_count as usize] {
        if bar.is_io == 0 && bar.base >= 0x200_0000 {
            has_mmio_bar = true;
            if sched::check_cap_target(caller_slot, CapType::DeviceMap, bar.base & !0xFFF, CAP_WRITE) {
                authorized = true;
                break;
            }
        }
    }
    if !authorized && !has_mmio_bar {
        authorized = sched::check_cap_target(caller_slot, CapType::Io, 0xCF8, CAP_WRITE);
    }
    if !authorized {
        return errno::err(errno::EACCES);
    }

    match op {
        PCI_CTRL_ENABLE_BUS_MASTER => {
            crate::drivers::pci::ctrl_enable_bus_master(bus, dev, func);
            0
        }
        PCI_CTRL_DISABLE_INTX => {
            crate::drivers::pci::ctrl_disable_intx(bus, dev, func);
            0
        }
        PCI_CTRL_ALLOC_MSI => match crate::drivers::pci::ctrl_alloc_msi(bus, dev, func, vec_or_arg) {
            Ok(vector) => {
                let irq_num = vector.saturating_sub(0x20) as u64;
                if !sched::check_cap_target(caller_slot, CapType::Irq, vector as u64, CAP_READ) {
                    let _ = sched::kernel_grant_cap(
                        caller_slot,
                        crate::cap::Capability::new(CapType::Irq, vector as u64, CAP_READ | CAP_WRITE),
                    );
                }
                if !sched::check_cap_target(caller_slot, CapType::Irq, irq_num, CAP_READ) {
                    let _ = sched::kernel_grant_cap(
                        caller_slot,
                        crate::cap::Capability::new(CapType::Irq, irq_num, CAP_READ | CAP_WRITE),
                    );
                }
                vector as u64
            }
            Err(e) => e,
        },
        _ => errno::err(errno::EINVAL),
    }
}
