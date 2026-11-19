// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// console/src/serial.rs
//
// واجهة المنفذ التسلسلي COM1 — 115200 baud, 8N1
// =================================================
// للتشخيص عبر QEMU -serial mon:stdio
// آمن على المضيف (Linux) — I/O ports محاكاة بـ mock

// ── تجريد منافذ I/O ──────────────────────────────────────────────────

/// عنوان منفذ COM1
pub const COM1_BASE: u16 = 0x3F8;

/// تجريد عمليات inb/outb — نقي على المضيف (mock)، حقيقي على bare-metal
pub trait PortIo {
    unsafe fn outb(&self, port: u16, val: u8);
    unsafe fn inb(&self, port: u16) -> u8;
}

// ── تنفيذ Bare-Metal (x86_64 فقط) ───────────────────────────────────

/// تنفيذ حقيقي لـ x86 port I/O
#[cfg(all(target_arch = "x86_64",
          not(target_os = "linux"),
          not(target_os = "macos"),
          not(target_os = "windows")))]
pub struct X86PortIo;

#[cfg(all(target_arch = "x86_64",
          not(target_os = "linux"),
          not(target_os = "macos"),
          not(target_os = "windows")))]
impl PortIo for X86PortIo {
    #[inline]
    unsafe fn outb(&self, port: u16, val: u8) {
        core::arch::asm!(
            "out dx, al",
            in("dx") port,
            in("al") val,
            options(nomem, nostack, preserves_flags)
        );
    }
    #[inline]
    unsafe fn inb(&self, port: u16) -> u8 {
        let val: u8;
        core::arch::asm!(
            "in al, dx",
            out("al") val,
            in("dx") port,
            options(nomem, nostack, preserves_flags)
        );
        val
    }
}

// ── Mock للاختبارات على المضيف ───────────────────────────────────────

/// Mock آمن للاختبارات — يُخزّن البايت الأخير المُرسَل
#[derive(Debug, Clone, Copy, Default)]
pub struct MockPortIo {
    pub last_written: u8,
    /// LSR bit5 (THRE) — إذا كان 1 فالـ UART جاهز للإرسال
    pub lsr_ready: u8,
}

impl MockPortIo {
    pub const fn new() -> Self {
        MockPortIo { last_written: 0, lsr_ready: 0x20 }
    }
}

impl PortIo for MockPortIo {
    unsafe fn outb(&self, _port: u16, _val: u8) {
        // mock — نتجاهل الكتابة
    }
    unsafe fn inb(&self, port: u16) -> u8 {
        // LSR (0x3FD) يُعيد 0x20 دائماً (THRE=1: جاهز)
        if port == COM1_BASE + 5 { self.lsr_ready } else { 0 }
    }
}

// ── هيكل المنفذ التسلسلي ─────────────────────────────────────────────

/// منفذ تسلسلي نقي مستقل عن العتاد
pub struct Serial<P: PortIo> {
    io: P,
}

impl<P: PortIo> Serial<P> {
    pub const fn new(io: P) -> Self {
        Serial { io }
    }

    /// تهيئة COM1 بـ 115200 baud, 8N1
    pub unsafe fn init(&self) {
        self.io.outb(COM1_BASE + 1, 0x00); // تعطيل المقاطعات
        self.io.outb(COM1_BASE + 3, 0x80); // DLAB=1
        self.io.outb(COM1_BASE,     0x01); // divisor LSB = 1 → 115200
        self.io.outb(COM1_BASE + 1, 0x00); // divisor MSB
        self.io.outb(COM1_BASE + 3, 0x03); // 8N1
        self.io.outb(COM1_BASE + 2, 0xC7); // FIFO
        self.io.outb(COM1_BASE + 4, 0x03); // DTR+RTS
    }

    /// إرسال بايت واحد مع انتظار جاهزية المنفذ
    pub unsafe fn write_byte(&self, b: u8) {
        let mut timeout = 100_000u32;
        while self.io.inb(COM1_BASE + 5) & 0x20 == 0 {
            timeout = timeout.wrapping_sub(1);
            if timeout == 0 { return; }
        }
        self.io.outb(COM1_BASE, b);
    }

    /// إرسال سلسلة نصية (مع تحويل \n → \r\n)
    pub unsafe fn write_str(&self, s: &str) {
        for &b in s.as_bytes() {
            if b == b'\n' { self.write_byte(b'\r'); }
            self.write_byte(b);
        }
    }
}

