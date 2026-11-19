// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! Keyboard — AArch64 stub (USB HID أو GPIO)

pub unsafe fn read_scancode() -> Option<u8> {
    None // ARM: no PS/2
}

pub unsafe fn flush() {}
