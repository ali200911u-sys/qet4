// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// elf/src/parser.rs — محلل ومفحّص ELF64 النقي
//
// 10 صمامات أمان دفاعية — بدون panic — بدون alloc

use crate::error::ElfError;
use crate::header::{
    read_header, read_phdr,
    ELF_MAGIC, EM_X86_64, PT_LOAD, PF_W, PF_X,
    MAX_SEGMENT_SIZE,
};
use crate::segment::{ElfInfo, LoadSegment, MAX_SEGMENTS};

/// تحليل ملف ELF64 من بايتات خام
///
/// ## معاملات الأمان
/// - `valid_start`: بداية نطاق العناوين الافتراضية المسموحة
/// - `valid_end`:   نهاية نطاق العناوين الافتراضية المسموحة
///
/// ## الصمامات الأمنية (10 فحوصات)
/// 1. حجم الملف ≥ 64 بايت
/// 2. بايتات السحر = `\x7fELF`
/// 3. class = 64-bit، data = Little-Endian
/// 4. e_machine = EM_X86_64
/// 5. e_phentsize = sizeof(Elf64Phdr)
/// 6. فحص فيضان (ph_count × ph_size) و (ph_off + table_size)
/// 7. جدول PH داخل حدود الملف
/// 8. filesz ≤ memsz لكل PT_LOAD
/// 9. (offset + filesz) داخل حدود الملف بلا فيضان
/// 10. vaddr + memsz داخل [valid_start, valid_end) بلا فيضان
pub fn parse_elf64(
    data:        &[u8],
    valid_start: u64,
    valid_end:   u64,
) -> Result<ElfInfo, ElfError> {

    // ── [1] حجم الملف الأدنى ──────────────────────────────────────────
    if data.len() < 64 {
        return Err(ElfError::FileTooSmall);
    }

    // ── [2] فحص السحر ─────────────────────────────────────────────────
    if data[0..4] != ELF_MAGIC {
        return Err(ElfError::BadMagic);
    }

    // ── [3] class=64-bit و data=Little-Endian ────────────────────────
    if data[4] != 2 { return Err(ElfError::Not64Bit); }
    if data[5] != 1 { return Err(ElfError::NotLittleEndian); }

    // ── قراءة الرأس بـ read_unaligned (آمنة من UB) ───────────────────
    // Safety: تم التحقق أن data.len() ≥ 64 = sizeof(Elf64Header)
    let hdr = unsafe { read_header(data) };

    // ── [4] المعمارية ──────────────────────────────────────────────────
    if hdr.e_machine != EM_X86_64 {
        return Err(ElfError::WrongArchitecture);
    }

    // ── [5] حجم Program Header ────────────────────────────────────────
    if hdr.e_phentsize as usize != core::mem::size_of::<crate::header::Elf64Phdr>() {
        return Err(ElfError::UnexpectedPhentsize);
    }

    let ph_off   = hdr.e_phoff as usize;
    let ph_size  = hdr.e_phentsize as usize;
    let ph_count = hdr.e_phnum as usize;

    if ph_count == 0 {
        return Err(ElfError::NoProgramHeaders);
    }

    // ── [6+7] فحص حدود جدول PH ───────────────────────────────────────
    let table_size = ph_count.checked_mul(ph_size)
        .ok_or(ElfError::PhTableOverflow)?;
    let table_end = ph_off.checked_add(table_size)
        .ok_or(ElfError::PhTableOverflow)?;
    if table_end > data.len() {
        return Err(ElfError::PhTableOutOfBounds);
    }

    let mut info = ElfInfo {
        entry_point:   hdr.e_entry,
        segments:      [LoadSegment::zero(); MAX_SEGMENTS],
        segment_count: 0,
    };

    // ── حلقة تحليل مقاطع البرنامج ────────────────────────────────────
    for i in 0..ph_count {
        let offset = ph_off + i * ph_size;
        // Safety: تم التحقق أن (ph_off + ph_count*ph_size) ≤ data.len()
        let phdr = unsafe { read_phdr(data, offset) };

        // تخطي كل شيء ليس PT_LOAD (GNU_STACK, GNU_NOTE, إلخ)
        if phdr.p_type != PT_LOAD { continue; }

        // سعة المصفوفة
        if info.segment_count >= MAX_SEGMENTS {
            return Err(ElfError::TooManySegments);
        }

        // ── [8] filesz ≤ memsz ────────────────────────────────────────
        if phdr.p_filesz > phdr.p_memsz {
            return Err(ElfError::FileSzExceedsMemSz);
        }

        // ── [9] offset + filesz داخل الملف ───────────────────────────
        let file_end = phdr.p_offset.checked_add(phdr.p_filesz)
            .ok_or(ElfError::SegmentDataOverflow)?;
        if file_end > data.len() as u64 {
            return Err(ElfError::SegmentDataOutOfBounds);
        }

        // ── [10a] vaddr داخل النطاق المسموح ─────────────────────────
        if phdr.p_vaddr < valid_start || phdr.p_vaddr >= valid_end {
            return Err(ElfError::VaddrOutsideRange);
        }

        // ── [10b] vaddr + memsz بلا فيضان وداخل النطاق ───────────────
        let seg_end = phdr.p_vaddr.checked_add(phdr.p_memsz)
            .ok_or(ElfError::SegmentExceedsRange)?;
        if seg_end > valid_end {
            return Err(ElfError::SegmentExceedsRange);
        }

        // ── حماية PMM: memsz ≤ 16MB ──────────────────────────────────
        if phdr.p_memsz > MAX_SEGMENT_SIZE {
            return Err(ElfError::SegmentTooLarge);
        }

        info.segments[info.segment_count] = LoadSegment {
            vaddr:       phdr.p_vaddr,
            file_offset: phdr.p_offset,
            file_size:   phdr.p_filesz,
            mem_size:    phdr.p_memsz,
            writable:    phdr.p_flags & PF_W != 0,
            executable:  phdr.p_flags & PF_X != 0,
        };
        info.segment_count += 1;
    }

    if info.segment_count == 0 {
        return Err(ElfError::NoLoadSegments);
    }

    // ── P74-fix: تحقق أن e_entry داخل النطاق المسموح [valid_start, valid_end) ──
    // (spawn.rs يتحقق لاحقاً أن e_entry داخل مقطع تنفيذي — هذا فحص مبكر للنطاق فقط)
    if hdr.e_entry < valid_start || hdr.e_entry >= valid_end {
        return Err(ElfError::VaddrOutsideRange);
    }

    Ok(info)
}
