// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! CPU primitives — AArch64 stub

#[inline(always)]
pub unsafe fn irq_save() -> usize { todo!("arm64: irq_save") }

#[inline(always)]
pub unsafe fn irq_restore(_flags: usize) { todo!("arm64: irq_restore") }

#[inline(always)]
pub unsafe fn irq_enable() { todo!("arm64: irq_enable") }

#[inline(always)]
pub unsafe fn irq_disable() { todo!("arm64: irq_disable") }

#[inline(always)]
pub unsafe fn halt() { todo!("arm64: wfi") }

#[inline(always)]
pub unsafe fn idle() { todo!("arm64: idle") }

pub unsafe fn set_kernel_stack(_top: u64) { todo!("arm64: set_kernel_stack") }

#[unsafe(naked)]
pub unsafe extern "C" fn user_trampoline() -> ! {
    core::arch::naked_asm!("udf #0"); // placeholder trap
}
