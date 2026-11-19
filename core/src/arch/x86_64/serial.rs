// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! COM1 Serial UART — للـ debugging
//! يُستخدم بعد تفعيل الـ Framebuffer بدلاً من VGA Text (0xB8000)

use core::fmt;
use super::io::{outb, inb};

pub struct Serial;

impl Serial {
    /// تهيئة COM1 بـ 115200 baud, 8N1
    /// بدون loopback test — QEMU يعمل دائماً
    pub unsafe fn init() {
        outb(0x3F9, 0x00); // disable all interrupts
        outb(0x3FB, 0x80); // DLAB = 1 (enable divisor latch)
        outb(0x3F8, 0x01); // divisor LSB: 115200 / 115200 = 1
        outb(0x3F9, 0x00); // divisor MSB
        outb(0x3FB, 0x03); // 8N1: 8 bits, no parity, 1 stop bit
        outb(0x3FA, 0xC7); // FIFO enable, 14-byte threshold
        outb(0x3FC, 0x03); // DTR + RTS enable (bit0=DTR, bit1=RTS)
    }

    pub unsafe fn write_byte(b: u8) {
        // انتظر THRE (bit5 في LSR) مع timeout لمنع العلق على عتاد بلا UART
        let mut timeout = 100_000u32;
        while inb(0x3FD) & 0x20 == 0 {
            timeout = timeout.wrapping_sub(1);
            if timeout == 0 { return; }
        }
        outb(0x3F8, b);
    }

    pub unsafe fn write_bytes(s: &[u8]) {
        for &b in s {
            if b == b'\n' { Self::write_byte(b'\r'); }
            Self::write_byte(b);
        }
    }
}

/// impl Write لاستخدام write! / writeln! macro
impl fmt::Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        unsafe { Serial::write_bytes(s.as_bytes()); }
        Ok(())
    }
}
