// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! قياس أداء النواة بالدورات الحقيقية (Calibrated TSC / Arch Timer).

use core::sync::atomic::Ordering;
use crate::{arch, ipc, mm, platform, syscall};

#[inline(always)]
fn cycles_to_ns(cycles: u64, freq_hz: u64) -> u64 {
    if freq_hz == 0 { return 0; }
    ((cycles as u128).saturating_mul(1_000_000_000) / (freq_hz as u128)) as u64
}

pub fn run_boot_benchmarks(boot_start_cycles: u64) {
    let freq_hz = platform::timer_freq_hz();
    let boot_cycles = arch::read_timestamp().saturating_sub(boot_start_cycles);
    let boot_us = if freq_hz > 0 {
        ((boot_cycles as u128).saturating_mul(1_000_000) / (freq_hz as u128)) as u64
    } else {
        0
    };

    // 1. Per-CPU Cache 4KB alloc + free
    const PMM_ITERS: u64 = 512;
    let t0 = arch::read_timestamp();
    for _ in 0..PMM_ITERS {
        if let Some(p) = mm::alloc_frame_fast() {
            mm::free_frame_fast(p);
        }
    }
    let pmm_cyc = arch::read_timestamp().saturating_sub(t0) / PMM_ITERS;

    // 2. Buddy Direct 4KB alloc + free
    const BUDDY_ITERS: u64 = 256;
    let t1 = arch::read_timestamp();
    for _ in 0..BUDDY_ITERS {
        if let Some(p) = mm::buddy_alloc_page() {
            mm::buddy_free_order(p, 0);
        }
    }
    let buddy_cyc = arch::read_timestamp().saturating_sub(t1) / BUDDY_ITERS;

    // 3. Slab CapNode alloc + free
    const SLAB_ITERS: u64 = 512;
    let t2 = arch::read_timestamp();
    for _ in 0..SLAB_ITERS {
        if let Some(obj) = mm::alloc_cap_node() {
            mm::free_cap_node(obj);
        }
    }
    let slab_cyc = arch::read_timestamp().saturating_sub(t2) / SLAB_ITERS;

    // 4. VMM 4KB map + local unmap
    let mut vmm_cyc = 0u64;
    // SAFETY: Boot benchmark allocates temporary user address space root + single frame and immediately frees both.
    if let (Ok(root), Some(frame)) = (unsafe { mm::vmm::create_user_address_space() }, mm::alloc_frame()) {
        const VMM_ITERS: u64 = 128;
        let flags = mm::vmm::PTE_USER | mm::vmm::PTE_WRITABLE | mm::vmm::PTE_NO_EXEC;
        let tv = arch::read_timestamp();
        for _ in 0..VMM_ITERS {
            // SAFETY: Mapping/unmapping an unused address in the private benchmark root `root`.
            unsafe {
                let _ = mm::vmm::map_page_in(root, 0x8000_0000, frame, flags);
                arch::unmap_page_in(root, 0x8000_0000, false);
            }
        }
        vmm_cyc = arch::read_timestamp().saturating_sub(tv) / VMM_ITERS;
        // SAFETY: `frame` was unmapped above and `root` has no running tasks.
        unsafe {
            mm::dealloc_frame(frame);
            mm::vmm::free_user_address_space(root);
        }
    }

    // 5. DPM Memcpy 1MB throughput (4 × 256KB)
    let mut dpm_mbps = 0u64;
    if let (Some(src_p), Some(dst_p)) = (mm::alloc_contiguous(64), mm::alloc_contiguous(64)) {
        const CHUNK: usize = 64 * 4096; // 256KB
        let src = mm::phys_to_virt_ptr(src_p);
        let dst = mm::phys_to_virt_ptr(dst_p);
        // SAFETY: `src` and `dst` point to disjoint, freshly allocated 256KB DPM buffers.
        unsafe {
            core::ptr::write_bytes(src, 0x5A, CHUNK);
            core::ptr::write_bytes(dst, 0x00, CHUNK);
        }
        let tm = arch::read_timestamp();
        for _ in 0..4 {
            // SAFETY: Non-overlapping 256KB buffers owned exclusively by this benchmark.
            unsafe {
                core::ptr::copy_nonoverlapping(
                    core::hint::black_box(src),
                    core::hint::black_box(dst),
                    CHUNK,
                );
            }
        }
        let copy_cyc = arch::read_timestamp().saturating_sub(tm);
        // SAFETY: Buffers are exclusively owned and unused after copy loop.
        unsafe {
            mm::dealloc_contiguous(src_p, 64);
            mm::dealloc_contiguous(dst_p, 64);
        }
        let ns = cycles_to_ns(copy_cyc, freq_hz);
        if ns > 0 {
            dpm_mbps = (1_000_000_000u128 / ns as u128) as u64; // 1MB / ns -> MB/s (1MB=10^6 bytes)
        }
    }

    // 6. IPC Mailbox push+pop & Fastpath slot roundtrip
    const IPC_ITERS: u64 = 512;
    let msg = ipc::IpcMessage::empty();
    let ti = arch::read_timestamp();
    for _ in 0..IPC_ITERS {
        let _ = ipc::MAILBOXES[0].push(msg);
        core::hint::black_box(ipc::MAILBOXES[0].pop());
    }
    let ipc_cyc = arch::read_timestamp().saturating_sub(ti) / IPC_ITERS;
    ipc::MAILBOXES[0].clear();

    const FP_ITERS: u64 = 1024;
    let fp = &syscall::fastpath::FASTPATH_TABLE[0];
    let tf = arch::read_timestamp();
    for i in 0..FP_ITERS {
        fp.msg[0].store(core::hint::black_box(i), Ordering::Release);
        core::hint::black_box(fp.msg[0].load(Ordering::Acquire));
    }
    let fp_cyc = arch::read_timestamp().saturating_sub(tf) / FP_ITERS;

    serial_log!(
        "[perf] freq={}MHz boot_to_active={}us ({}cyc) | pmm_4k={}cyc ({}ns) | buddy_4k={}cyc ({}ns) | slab={}cyc ({}ns) | vmm_4k={}cyc ({}ns) | dpm_memcpy={}MB/s | ipc_mb={}cyc ({}ns) | fastpath_slot={}cyc ({}ns)\n",
        freq_hz / 1_000_000,
        boot_us,
        boot_cycles,
        pmm_cyc, cycles_to_ns(pmm_cyc, freq_hz),
        buddy_cyc, cycles_to_ns(buddy_cyc, freq_hz),
        slab_cyc, cycles_to_ns(slab_cyc, freq_hz),
        vmm_cyc, cycles_to_ns(vmm_cyc, freq_hz),
        dpm_mbps,
        ipc_cyc, cycles_to_ns(ipc_cyc, freq_hz),
        fp_cyc, cycles_to_ns(fp_cyc, freq_hz),
    );
}
