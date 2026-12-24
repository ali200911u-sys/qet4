// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! # محمل ELF64 — تفويض مباشر لحزمة `qet4_elf` النقية المثبتة رياضياً (P10 Unified)

pub use qet4_elf::{
    DynamicSegment, Elf64Header, Elf64Phdr, ElfError, ElfInfo, LoadSegment, TlsSegment,
    apply_pie_relative_relocs,
    ET_DYN, ET_EXEC, PT_DYNAMIC, PT_INTERP, PT_TLS,
    R_AARCH64_RELATIVE, R_RISCV_RELATIVE, R_X86_64_RELATIVE,
};

/// تحليل ملف ELF64 لمعمارية النواة النشطة عبر `qet4_elf::parse_elf64_arch`
pub fn parse_elf64(
    data: &[u8],
    valid_start: u64,
    valid_end: u64,
) -> Result<ElfInfo, &'static str> {
    qet4_elf::parse_elf64_arch(data, valid_start, valid_end, crate::arch::ELF_MACHINE)
        .map_err(ElfError::as_str)
}

/// تحليل ملف ELF64 مع دعم إعادة التموضع الاختياري لملفات `ET_DYN` (PIE + ASLR)
pub fn parse_elf64_pie(
    data: &[u8],
    valid_start: u64,
    valid_end: u64,
    pie_load_base: Option<u64>,
) -> Result<ElfInfo, &'static str> {
    qet4_elf::parse_elf64_pie(
        data,
        valid_start,
        valid_end,
        crate::arch::ELF_MACHINE,
        pie_load_base,
    )
    .map_err(ElfError::as_str)
}
