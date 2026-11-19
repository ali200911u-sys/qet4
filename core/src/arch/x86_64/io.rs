// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// x86_64 port I/O — مصدر واحد لـ outb/inb/outw/inw/outl/inl
///
/// يُستخدم من: pic.rs, pit.rs, serial.rs, keyboard.rs, nvme_driver (⑰)

#[inline]
pub unsafe fn outb(port: u16, val: u8) {
    core::arch::asm!(
        "out dx, al",
        in("dx") port,
        in("al") val,
        options(nostack, preserves_flags)
    );
}

#[inline]
pub unsafe fn inb(port: u16) -> u8 {
    let v: u8;
    core::arch::asm!(
        "in al, dx",
        out("al") v,
        in("dx") port,
        options(nostack, preserves_flags)
    );
    v
}

/// 16-bit port I/O — ⑰ NVMe PCI
#[inline]
pub unsafe fn outw(port: u16, val: u16) {
    core::arch::asm!(
        "out dx, ax",
        in("dx") port,
        in("ax") val,
        options(nostack, preserves_flags)
    );
}

#[inline]
pub unsafe fn inw(port: u16) -> u16 {
    let v: u16;
    core::arch::asm!(
        "in ax, dx",
        out("ax") v,
        in("dx") port,
        options(nostack, preserves_flags)
    );
    v
}

/// 32-bit port I/O — ⑰ PCI Config Space
#[inline]
pub unsafe fn outl(port: u16, val: u32) {
    core::arch::asm!(
        "out dx, eax",
        in("dx") port,
        in("eax") val,
        options(nostack, preserves_flags)
    );
}

#[inline]
pub unsafe fn inl(port: u16) -> u32 {
    let v: u32;
    core::arch::asm!(
        "in eax, dx",
        out("eax") v,
        in("dx") port,
        options(nostack, preserves_flags)
    );
    v
}

