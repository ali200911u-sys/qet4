// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

pub mod boot;
pub mod cpu;   // Req #26: HAL CPU Abstraction

pub use cpu::{HalCpu, ActiveHalCpu};


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Black,
    Red,
    Yellow,
    White,
    LightRed,
    LightGreen,
    LightCyan,
}

pub trait TextOutput {
    fn write_str(&mut self, s: &str);
    fn write_colored(&mut self, s: &str, fg: Color, bg: Color);
    fn clear(&mut self);
}
