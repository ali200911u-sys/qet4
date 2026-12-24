// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! واجهة المعمارية الموحّدة للبوتلودر — عقد واحد يُنفَّذ بمجلد/ملف واحد لكل معالج.

#[cfg(target_arch = "x86_64")]
pub mod x86_64;
#[cfg(target_arch = "x86_64")]
use x86_64 as current;

#[cfg(target_arch = "aarch64")]
pub mod aarch64;
#[cfg(target_arch = "aarch64")]
use aarch64 as current;

#[cfg(target_arch = "riscv64")]
pub mod riscv64;
#[cfg(target_arch = "riscv64")]
use riscv64 as current;

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "riscv64")))]
compile_error!("Unsupported UEFI target_arch for qet4-bootloader");

#[derive(Clone, Copy)]
pub struct KernelSegMap {
    pub phys:  u64,
    pub size:  u64,
    pub flags: u64, // READ=0x01, WRITE=0x02, EXEC=0x04
}

pub use current::{
    ELF_MACHINE,
    ELF_RELOC_RELATIVE,
    verify_cpu_preflight,
    disable_interrupts,
    halt_forever,
    setup_clean_boot_state,
    serial_init,
    serial_write_byte,
    serial_init_com2,
    has_hw_random,
    try_hw_random,
    read_cycle_counter,
    build_canonical_boot_tables,
    jump_to_kernel,
};
