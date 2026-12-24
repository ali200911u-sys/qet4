// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.


/// # Req #29: Kernel-Bypass DMA Syscall
///
/// يوفر sys_pci_bind_direct_queue لتسجيل طابور DMA مباشر
/// لدرايفر NVMe/RDMA في مساحة المستخدم مع تثبيت الصفحات الفيزيائية.
/// المرجع: Linux io_uring Fixed Buffers & SPDK User-Space NVMe.

use crate::mm::dma;

// ── Syscall ──────────────────────────────────────────────────────────────────

/// sys_pci_bind_direct_queue(device_id, queue_idx, sq_paddr, cq_paddr, depth) → 0=ok, u64::MAX=err
///
/// يثبت صفحات SQ و CQ في الذاكرة ويسجل الطابور للجهاز.
/// الخطوة المحورية لـ Kernel-Bypass I/O.
pub fn sys_pci_bind_direct_queue(
    device_id: u16,
    queue_idx: u32,
    sq_paddr:  u64,
    cq_paddr:  u64,
    depth:     u32,
) -> u64 {
    let caller_slot = crate::sched::current_slot();
    if !crate::sched::check_cap(caller_slot, crate::cap::CapType::DeviceMap, crate::cap::CAP_WRITE) {
        return u64::MAX;
    }

    // التحقق من المعاملات الأساسية
    if depth == 0 || depth > 4096 {
        serial_log!("[dma] pci_bind_dq: invalid depth {}\n", depth);
        return u64::MAX;
    }
    if sq_paddr & 0xFFF != 0 || cq_paddr & 0xFFF != 0 {
        serial_log!("[dma] pci_bind_dq: unaligned paddr sq={:#x} cq={:#x}\n", sq_paddr, cq_paddr);
        return u64::MAX;
    }

    // حساب عدد صفحات SQ و CQ
    // كل مدخلة NVMe = 64 بايت → depth مدخلة = depth*64 بايت → ⌈depth*64/4096⌉ صفحة
    let entry_size: u64 = 64;
    let sq_bytes = match (depth as u64).checked_mul(entry_size) {
        Some(b) => b,
        None    => return u64::MAX,
    };
    let cq_bytes = sq_bytes;
    let sq_pages = ((sq_bytes + 4095) / 4096) as usize;
    let cq_pages = ((cq_bytes + 4095) / 4096) as usize;

    // تثبيت صفحات SQ
    if let Err(e) = dma::pin_user_physical_pages(sq_paddr, sq_pages) {
        serial_log!("[dma] pci_bind_dq: pin SQ failed — {}\n", e);
        return u64::MAX;
    }

    // تثبيت صفحات CQ
    if let Err(e) = dma::pin_user_physical_pages(cq_paddr, cq_pages) {
        // تراجع: فك تثبيت SQ
        dma::unpin_user_physical_pages(sq_paddr, sq_pages);
        serial_log!("[dma] pci_bind_dq: pin CQ failed — {}\n", e);
        return u64::MAX;
    }

    let bus  = (device_id >> 8) as u8;
    let dev  = ((device_id >> 3) & 0x1F) as u8;
    let func = (device_id & 0x07) as u8;
    if !crate::platform::iommu_map_dma(sq_paddr, sq_pages)
        || !crate::platform::iommu_map_dma(cq_paddr, cq_pages)
    {
        crate::platform::iommu_unmap_dma(sq_paddr, sq_pages);
        crate::platform::iommu_unmap_dma(cq_paddr, cq_pages);
        dma::unpin_user_physical_pages(cq_paddr, cq_pages);
        dma::unpin_user_physical_pages(sq_paddr, sq_pages);
        return u64::MAX;
    }
    let _ = crate::platform::iommu_bind_pci_device(bus, dev, func);

    serial_log!(
        "[dma] pci_bind_dq OK: dev={:#x} ({:02x}:{:02x}.{}) q={} sq={:#x}({} pgs) cq={:#x}({} pgs) depth={} iommu={}\n",
        device_id, bus, dev, func, queue_idx, sq_paddr, sq_pages, cq_paddr, cq_pages, depth,
        crate::platform::has_iommu()
    );

    0 // نجاح
}

