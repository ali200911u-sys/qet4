// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// elf/src/error.rs — أخطاء محلل ELF الصريحة

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElfError {
    /// الملف أصغر من 64 بايت (حجم الرأس الأدنى)
    FileTooSmall,
    /// بايتات السحر لا تطابق `\x7fELF`
    BadMagic,
    /// الملف ليس 64-bit (e_ident[4] ≠ 2)
    Not64Bit,
    /// الملف ليس Little-Endian (e_ident[5] ≠ 1)
    NotLittleEndian,
    /// المعمارية غير مدعومة (e_machine ≠ EM_X86_64)
    WrongArchitecture,
    /// حجم Program Header غير متوقع (e_phentsize ≠ sizeof(Elf64Phdr))
    UnexpectedPhentsize,
    /// لا يوجد Program Headers (e_phnum = 0)
    NoProgramHeaders,
    /// فيضان حسابي في حساب نهاية جدول Program Headers
    PhTableOverflow,
    /// جدول Program Headers يتجاوز حدود الملف
    PhTableOutOfBounds,
    /// filesz > memsz (حالة مستحيلة في ELF صحيح)
    FileSzExceedsMemSz,
    /// فيضان حسابي في (offset + filesz)
    SegmentDataOverflow,
    /// بيانات القطعة تتجاوز حدود الملف
    SegmentDataOutOfBounds,
    /// vaddr يقع خارج النطاق المسموح [valid_start, valid_end)
    VaddrOutsideRange,
    /// (vaddr + memsz) يفيض أو يتجاوز valid_end
    SegmentExceedsRange,
    /// memsz > 16MB (حد حماية PMM)
    SegmentTooLarge,
    /// عدد مقاطع PT_LOAD تجاوز سعة المصفوفة (8)
    TooManySegments,
    /// لا يوجد مقطع PT_LOAD واحد قابل للتحميل
    NoLoadSegments,
    /// نقطة الدخول تقع خارج أي مقطع PT_LOAD قابل للتنفيذ
    EntryNotInExecSegment,
    /// نوع ELF غير مدعوم (يقبل ET_EXEC=2 و ET_DYN=3 فقط)
    UnsupportedType,
    /// مقطع PT_TLS غير صالح (filesz > memsz أو خارج الملف أو محاذاة غير صالحة)
    InvalidTlsSegment,
}

impl ElfError {
    pub const fn as_str(self) -> &'static str {
        match self {
            ElfError::FileTooSmall => "ELF: file too small",
            ElfError::BadMagic => "ELF: bad magic",
            ElfError::Not64Bit => "ELF: not 64-bit",
            ElfError::NotLittleEndian => "ELF: not little-endian",
            ElfError::WrongArchitecture => "ELF: wrong architecture",
            ElfError::UnexpectedPhentsize => "ELF: unexpected phentsize",
            ElfError::NoProgramHeaders => "ELF: no program headers",
            ElfError::PhTableOverflow => "ELF: ph table overflow",
            ElfError::PhTableOutOfBounds => "ELF: program headers out of file bounds",
            ElfError::FileSzExceedsMemSz => "ELF: filesz > memsz",
            ElfError::SegmentDataOverflow => "ELF: offset+filesz overflow",
            ElfError::SegmentDataOutOfBounds => "ELF: segment data out of file bounds",
            ElfError::VaddrOutsideRange => "ELF: vaddr outside user space",
            ElfError::SegmentExceedsRange => "ELF: segment exceeds user space",
            ElfError::SegmentTooLarge => "ELF: segment too large",
            ElfError::TooManySegments => "ELF: too many LOAD segments",
            ElfError::NoLoadSegments => "ELF: no LOAD segments",
            ElfError::EntryNotInExecSegment => "ELF: e_entry not inside executable PT_LOAD segment",
            ElfError::UnsupportedType => "ELF: unsupported e_type (expected ET_EXEC or ET_DYN)",
            ElfError::InvalidTlsSegment => "ELF: invalid PT_TLS segment",
        }
    }
}
