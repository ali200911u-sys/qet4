// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// ⑭ VgaTextOutput — يكتب على COM1 Serial فقط
///
/// حُذف اعتماد drivers::vga — الـ boot messages تذهب لـ Serial
/// VGA text mode لم يعد جزءاً من النواة (display يُدار من userspace)
use crate::hal::{TextOutput, Color as HalColor};
use super::serial::Serial;
use core::fmt::Write;

pub struct VgaTextOutput;

impl TextOutput for VgaTextOutput {
    fn write_str(&mut self, s: &str) {
        let _ = write!(Serial, "{}", s);
    }

    fn write_colored(&mut self, s: &str, _fg: HalColor, _bg: HalColor) {
        // ألوان VGA لا معنى لها على Serial — نكتب النص فقط
        let _ = write!(Serial, "{}", s);
    }

    fn clear(&mut self) {
        // Serial لا يدعم clear — نرسل سطر فارغ
        let _ = write!(Serial, "\n--- screen clear ---\n");
    }
}
