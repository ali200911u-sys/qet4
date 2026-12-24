// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #26: HAL CPU Abstraction Layer (Multi-Arch Wired)

pub trait HalCpu {
    fn read_tsc() -> u64;
}

pub struct ArchCpuHal;

impl HalCpu for ArchCpuHal {
    #[inline(always)]
    fn read_tsc() -> u64 {
        crate::arch::read_timestamp()
    }
}

pub type ActiveHalCpu = ArchCpuHal;
