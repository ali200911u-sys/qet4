// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # debug — طباعة تشخيصية طارئة (تعمل بدون locks، من NMI handler)
///
/// يُستخدم من Watchdog NMI handler حيث يُحظر استخدام أي spinlock.

/// طباعة سلسلة نصية مباشرة على المنفذ التسلسلي للمنصة (بدون قفل)
pub fn print_raw_str(s: &str) {
    for b in s.bytes() {
        unsafe { crate::platform::raw_serial_write_byte(b); }
    }
}

/// طباعة عدد صحيح سداسي عشري بدون تخصيص ذاكرة
pub fn print_raw_hex(val: u64) {
    print_raw_str("0x");
    let mut buf = [b'0'; 16];
    let mut v = val;
    for i in (0..16).rev() {
        let d = (v & 0xF) as u8;
        buf[i] = if d < 10 { b'0' + d } else { b'a' + d - 10 };
        v >>= 4;
    }
    // skip leading zeros
    let start = buf.iter().position(|&b| b != b'0').unwrap_or(15);
    for &b in &buf[start..] {
        unsafe { crate::platform::raw_serial_write_byte(b); }
    }
}

/// طباعة عدد صحيح عشري
pub fn print_raw_dec(val: u64) {
    if val == 0 { print_raw_str("0"); return; }
    let mut buf = [0u8; 20];
    let mut n = val;
    let mut i = 20usize;
    while n > 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    for &b in &buf[i..] {
        unsafe { crate::platform::raw_serial_write_byte(b); }
    }
}

// ── Req #43: Lockless Kernel Log Ring Buffer ──────────────────────────────────

use core::sync::atomic::{AtomicUsize, Ordering};

/// حجم بافر السجلات الحلقي (64KB)
pub const LOG_BUFFER_SIZE: usize = 64 * 1024;

/// طابور السجلات الذري الدائري — الكتابة بلا قفل O(1)
pub struct KernelLogBuffer {
    pub buffer: [core::sync::atomic::AtomicU8; LOG_BUFFER_SIZE],
    /// رأس الطابور — يزداد ذرياً مع كل كتابة
    pub head: AtomicUsize,
}

/// السجل العالمي للنواة — 64KB في الذاكرة الثابتة
pub static KLOG: KernelLogBuffer = KernelLogBuffer {
    buffer: [const { core::sync::atomic::AtomicU8::new(0) }; LOG_BUFFER_SIZE],
    head: AtomicUsize::new(0),
};

/// كتابة رسالة في بافر السجلات الحلقي (بلا قفل، آمن من IRQ/NMI)
pub fn klog_write(bytes: &[u8]) {
    if bytes.is_empty() { return; }
    let len = bytes.len();
    let old_head = KLOG.head.fetch_add(len, Ordering::Relaxed);
    for (i, &b) in bytes.iter().enumerate() {
        let pos = (old_head.wrapping_add(i)) % LOG_BUFFER_SIZE;
        KLOG.buffer[pos].store(b, Ordering::Relaxed);
    }
}

/// نسخ محتوى السجلات إلى مصفوفة مستخدم (لـ sys_log_read)
pub fn klog_read(dst: &mut [u8]) -> usize {
    let head = KLOG.head.load(Ordering::Relaxed);
    let available = head.min(LOG_BUFFER_SIZE);
    let to_copy = dst.len().min(available);
    if to_copy == 0 { return 0; }

    let start = if head >= LOG_BUFFER_SIZE {
        head % LOG_BUFFER_SIZE
    } else {
        0
    };

    for i in 0..to_copy {
        let pos = (start + i) % LOG_BUFFER_SIZE;
        dst[i] = KLOG.buffer[pos].load(Ordering::Relaxed);
    }
    to_copy
}

/// عدد البايتات المكتوبة في السجل منذ الإقلاع (قد يتجاوز LOG_BUFFER_SIZE)
pub fn klog_total_written() -> usize {
    KLOG.head.load(Ordering::Relaxed)
}
