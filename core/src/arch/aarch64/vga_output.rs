// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! VGA Text Output — AArch64 stub (no VGA on ARM, use framebuffer or serial)

use crate::hal::{TextOutput, Color as HalColor};

pub struct VgaTextOutput;

impl TextOutput for VgaTextOutput {
    fn write_str(&mut self, _s: &str) {
        // ARM: no VGA text mode — could use serial or framebuffer
    }
    fn write_colored(&mut self, _s: &str, _fg: HalColor, _bg: HalColor) {}
    fn clear(&mut self) {}
}
