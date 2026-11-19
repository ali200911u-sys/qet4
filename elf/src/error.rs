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
}
