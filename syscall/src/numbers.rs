// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// syscall/src/numbers.rs
//
// جدول أرقام نداءات النظام — المصدر الوحيد للحقيقة
// ===================================================
// مطابق لـ kernel/ipc/syscall_numbers.rs

pub const SYS_EXIT:         u64 = 0;
pub const SYS_WRITE:        u64 = 1;
pub const SYS_SEND:         u64 = 2;
pub const SYS_RECV:         u64 = 3;
pub const SYS_YIELD:        u64 = 4;
pub const SYS_SPAWN:        u64 = 5;
pub const SYS_GET_SENDER:   u64 = 6;
pub const SYS_DRAW:         u64 = 7;
pub const SYS_READ_KEY:     u64 = 8;
pub const SYS_GET_FB_INFO:  u64 = 9;
pub const SYS_DRAW_FB:      u64 = 10;
pub const SYS_DRAW_CHAR_FB: u64 = 11;
pub const SYS_FILL_FB_RECT: u64 = 12;
pub const SYS_RECV2:        u64 = 13;
pub const SYS_SIGNAL:       u64 = 14;
pub const SYS_WAIT_SIGNAL:  u64 = 15;
pub const SYS_IRQ_LISTEN:   u64 = 16;  // ← يتطلب Cap::Irq
pub const SYS_IRQ_ACK:      u64 = 17;  // ← يتطلب Cap::Irq
pub const SYS_PORT_IO:      u64 = 18;  // ← يتطلب Cap::Io
pub const SYS_DEV_MAP:      u64 = 19;  // ← يتطلب Cap::DeviceMap
pub const SYS_SHM_CREATE:   u64 = 20;
pub const SYS_SHM_MAP:      u64 = 21;
pub const SYS_SHM_GRANT:    u64 = 22;  // ← يتطلب Cap::ShmHandle + GRANT
pub const SYS_SHM_UNMAP:    u64 = 23;
pub const SYS_SET_PRIORITY: u64 = 24;
pub const SYS_GET_PRIORITY: u64 = 25;
pub const SYS_MMAP:         u64 = 26;
pub const SYS_MUNMAP:       u64 = 27;
pub const SYS_DMA_ALLOC:    u64 = 28;  // ← يتطلب Cap::DeviceMap
pub const SYS_PORT_CONNECT: u64 = 29;

/// النداء الأعلى المعروف
pub const SYS_MAX: u64 = 29;
