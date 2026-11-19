// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! Serial output — AArch64 stub (UART PL011)

pub struct Serial;

impl Serial {
    pub unsafe fn init() { todo!("arm64: UART PL011 init") }
    pub unsafe fn write_byte(_b: u8) { todo!("arm64: UART write") }
    pub unsafe fn write_bytes(_data: &[u8]) { todo!("arm64: UART write_bytes") }
}

impl core::fmt::Write for Serial {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for b in s.bytes() {
            unsafe { Self::write_byte(b); }
        }
        Ok(())
    }
}
