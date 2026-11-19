// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

pub mod boot;
pub mod timer; // Phase 35-A: HAL Timer Trait

pub use timer::{TimerHal, ApicTimer, PitTimer, ActiveTimer};


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    DarkGray,
    LightRed,
    LightGreen,
    LightYellow,
    LightBlue,
    LightMagenta,
    LightCyan,
    LightGray,
}

pub trait TextOutput {
    fn write_str(&mut self, s: &str);
    fn write_colored(&mut self, s: &str, fg: Color, bg: Color);
    fn clear(&mut self);
}
