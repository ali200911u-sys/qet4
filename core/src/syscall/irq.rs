// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # syscall/irq.rs — توجيه مقاطعات العتاد + وصول الأجهزة (المرحلة ⑧)
///
/// 8.1: SYS_IRQ_LISTEN, SYS_IRQ_ACK
/// 8.2: SYS_PORT_IO (بقائمة بيضاء إلزامية), SYS_DEV_MAP

use crate::sched;

// ── 8.1 IRQ Registration ─────────────────────────────────────────────

/// sys_irq_listen(irq_num: u64, signal_bit: u64) → 0 | u64::MAX
///
/// يُسجّل العملية الحالية لاستقبال signal_bit عند حدوث IRQ n.
/// IRQ 0 (Timer) محمي — يُعيد خطأ.
pub fn sys_irq_listen(irq_num: u64, signal_bit: u64) -> u64 {
    let valid = matches!(irq_num, 1..=15 | 32..=63);
    if !valid { return u64::MAX; }
    if signal_bit == 0 || signal_bit.count_ones() != 1 { return u64::MAX; }

    let slot = sched::current_slot();
    if !sched::check_cap_target(slot, crate::cap::CapType::Irq, irq_num, crate::cap::CAP_READ) {
        return u64::MAX;
    }

    crate::irq::register_listener(irq_num as u8, slot, signal_bit)
}

pub fn sys_irq_ack(irq_num: u64) -> u64 {
    let valid = matches!(irq_num, 1..=15 | 32..=63);
    if !valid { return u64::MAX; }

    let caller_slot = sched::current_slot();
    if !sched::check_cap_target(caller_slot, crate::cap::CapType::Irq, irq_num, crate::cap::CAP_WRITE) {
        return u64::MAX;
    }

    let is_registered_listener = {
        let table = crate::irq::IRQ_TABLE.lock();
        match table.entry(irq_num as usize) {
            Some(e) => e.is_registered && e.slot == caller_slot,
            None    => false,
        }
    };
    if is_registered_listener {
        return crate::irq::ack_irq(irq_num as u8);
    }

    let b = &crate::irq::direct::FAST_IRQ_TABLE[irq_num as usize];
    let owns_fast_or_ws = (b.active.load(core::sync::atomic::Ordering::Acquire)
        || b.waitset_id.load(core::sync::atomic::Ordering::Acquire) != u16::MAX)
        && b.target_task_slot.load(core::sync::atomic::Ordering::Relaxed) == caller_slot;
    if !owns_fast_or_ws {
        return u64::MAX;
    }

    if !b.is_msi.load(core::sync::atomic::Ordering::Relaxed) {
        // SAFETY: Caller holds `CapType::Irq(CAP_WRITE)` and owns the active fast/Waitset binding on `irq_num`.
        unsafe { crate::irq::arch_unmask_irq(irq_num as u8); }
    }
    0
}

// ── 8.2 Port I/O (Whitelist فقط) ────────────────────────────────────

/// قائمة المنافذ المسموح بها لـ SYS_PORT_IO مفوضة إلى طبقة المنصة (platform).
pub fn sys_port_io(port: u64, val: u64, is_write: u64, width: u64) -> u64 {
    if !crate::platform::supports_port_io() { return u64::MAX; }
    let slot = sched::current_slot();
    let required_right = if is_write != 0 { crate::cap::CAP_WRITE } else { crate::cap::CAP_READ };

    let p = port as u16;
    let width_bytes: u16 = match width {
        2 => 4,
        1 => 2,
        _ => 1,
    };
    let end_port = match p.checked_add(width_bytes - 1) {
        Some(e) => e,
        None => return u64::MAX,
    };
    let mut cap_target: Option<u64> = None;
    for check_port in p..=end_port {
        let tgt = match crate::platform::io_port_cap_target(check_port) {
            Some(v) => v,
            None => return u64::MAX,
        };
        if let Some(prev) = cap_target {
            if prev != tgt { return u64::MAX; }
        } else {
            cap_target = Some(tgt);
        }
    }
    let cap_target = match cap_target {
        Some(v) => v,
        None => return u64::MAX,
    };

    if !sched::check_cap_target(slot, crate::cap::CapType::Io, cap_target, required_right) {
        return u64::MAX;
    }

    // SAFETY: Caller holds target-bound `CapType::Io` and every accessed byte falls inside platform whitelist.
    unsafe {
        if is_write != 0 {
            match width {
                2 => crate::platform::port_out32(p, val as u32),
                1 => crate::platform::port_out16(p, val as u16),
                _ => crate::platform::port_out8(p, val as u8),
            }
            0
        } else {
            match width {
                2 => crate::platform::port_in32(p) as u64,
                1 => crate::platform::port_in16(p) as u64,
                _ => crate::platform::port_in8(p) as u64,
            }
        }
    }
}

// ── 8.2 Device Memory Map ────────────────────────────────────────────

/// sys_dev_map(phys_addr: u64, size_bytes: u64, virt_hint: u64) → عنوان افتراضي | u64::MAX
pub fn sys_dev_map(phys_addr: u64, size_bytes: u64, virt_hint: u64) -> u64 {
    use crate::mm::vmm::{map_page_in, PTE_WRITABLE, PTE_USER, PTE_PCD, PTE_WC, PTE_NO_EXEC};
    use crate::mm::vma::{VmaRegion, vma_insert, check_hint, PROT_READ, PROT_WRITE};
    use crate::mm::PAGE_SIZE;
    use crate::mm::layout::{USER_CODE_BASE, USER_SPACE_END};
    use crate::cap::{CapType, CAP_WRITE};

    let slot = sched::current_slot();
    let phys_base = phys_addr & !0xFFFu64;
    if !sched::check_cap_target(slot, CapType::DeviceMap, phys_base, CAP_WRITE) {
        return u64::MAX;
    }

    if size_bytes == 0 || virt_hint == 0 { return u64::MAX; }

    const MAX_DEVMAP_PAGES: usize    = 256;
    const MAX_FB_DEVMAP_PAGES: usize = 2048;

    let virt_base = virt_hint & !0xFFFu64;
    let pages = ((size_bytes + PAGE_SIZE as u64 - 1) / PAGE_SIZE as u64) as usize;
    if pages == 0 || pages > MAX_FB_DEVMAP_PAGES { return u64::MAX; }

    let virt_end = virt_base.saturating_add(pages as u64 * PAGE_SIZE as u64);
    if virt_base < USER_CODE_BASE || virt_end > USER_SPACE_END { return u64::MAX; }

    let phys_end = phys_base.saturating_add(pages as u64 * PAGE_SIZE as u64);

    let is_verified_fb = crate::mm::get_framebuffer().map_or(false, |fb| {
        let fb_base = fb.phys_addr & !0xFFFu64;
        let fb_size = (fb.pitch as u64).saturating_mul(fb.height as u64);
        let fb_end  = fb.phys_addr.saturating_add(fb_size).saturating_add(4095) & !0xFFFu64;
        fb_size > 0 && phys_base >= fb_base && phys_end <= fb_end
    });

    if !is_verified_fb && pages > MAX_DEVMAP_PAGES {
        return u64::MAX;
    }

    if crate::mm::is_ram_range(phys_base, phys_end) {
        return u64::MAX;
    }
    if crate::platform::is_protected_mmio(phys_base, phys_end) {
        return u64::MAX;
    }

    let flags = if is_verified_fb {
        PTE_WRITABLE | PTE_USER | PTE_WC | PTE_NO_EXEC
    } else {
        PTE_WRITABLE | PTE_USER | PTE_PCD | PTE_NO_EXEC
    };

    let tg_idx = sched::slot_tg_idx(slot);
    let cr3 = match sched::with_task(slot, |t| t.aspace_root) {
        Some(c) if c != 0 => c,
        _ => return u64::MAX,
    };
    let vma_ok = crate::mm::aspace::with_group(tg_idx, |g| check_hint(&g.vma, virt_base, pages))
        .unwrap_or(false);
    if !vma_ok { return u64::MAX; }

    for i in 0..pages {
        let p = phys_base + (i * PAGE_SIZE) as u64;
        let v = virt_base + (i * PAGE_SIZE) as u64;
        // SAFETY: `phys_base..phys_end` verified non-RAM / non-protected MMIO or GOP framebuffer, `virt_base` free in group VMA.
        if unsafe { map_page_in(cr3, v, p, flags) }.is_err() {
            for j in 0..i {
                let v_unmap = virt_base + (j * PAGE_SIZE) as u64;
                // SAFETY: Rollback MMIO mappings on partial failure.
                unsafe { crate::mm::vmm::unmap_page_in(cr3, v_unmap); }
            }
            return u64::MAX;
        }
    }

    crate::mm::aspace::with_group_mut(tg_idx, |g| {
        let _ = vma_insert(&mut g.vma, VmaRegion {
            virt_start: virt_base,
            page_count: pages,
            prot: PROT_READ | PROT_WRITE,
        });
    });

    virt_base
}
