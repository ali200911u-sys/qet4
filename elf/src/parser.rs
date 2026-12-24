// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// elf/src/parser.rs — محلل ومفحّص ELF64 النقي
//
// 10 صمامات أمان دفاعية — بدون panic — بدون alloc

use crate::error::ElfError;
use crate::header::{
    read_dyn, read_header, read_phdr, read_rela,
    DT_NULL, DT_RELA, DT_RELAENT, DT_RELASZ,
    ELF_MAGIC, EM_X86_64, ET_DYN, ET_EXEC,
    MAX_SEGMENT_SIZE, PF_W, PF_X,
    PT_DYNAMIC, PT_INTERP, PT_LOAD, PT_TLS,
};
use crate::segment::{DynamicSegment, ElfInfo, LoadSegment, TlsSegment, MAX_SEGMENTS};

/// تحليل ملف ELF64 من بايتات خام (`ET_EXEC` أو `ET_DYN` مقيم داخل النطاق)
pub fn parse_elf64(
    data:        &[u8],
    valid_start: u64,
    valid_end:   u64,
) -> Result<ElfInfo, ElfError> {
    parse_elf64_inner(data, valid_start, valid_end, EM_X86_64, false, None)
}

/// تحليل متعدد المعماريات مع فرض وقوع نقطة الدخول داخل مقطع تنفيذي محمّل فعلياً
pub fn parse_elf64_arch(
    data:             &[u8],
    valid_start:      u64,
    valid_end:        u64,
    expected_machine: u16,
) -> Result<ElfInfo, ElfError> {
    parse_elf64_inner(data, valid_start, valid_end, expected_machine, true, None)
}

/// تحليل ملف ELF64 مع دعم إعادة التموضع الاختياري لـ `ET_DYN` (PIE + ASLR)
pub fn parse_elf64_pie(
    data:             &[u8],
    valid_start:      u64,
    valid_end:        u64,
    expected_machine: u16,
    pie_load_base:    Option<u64>,
) -> Result<ElfInfo, ElfError> {
    parse_elf64_inner(data, valid_start, valid_end, expected_machine, true, pie_load_base)
}

fn parse_elf64_inner(
    data:               &[u8],
    valid_start:        u64,
    valid_end:          u64,
    expected_machine:   u16,
    require_exec_entry: bool,
    pie_load_base:      Option<u64>,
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

    // ── [4] نوع الملف والمعمارية ──────────────────────────────────────
    if hdr.e_type != ET_EXEC && hdr.e_type != ET_DYN {
        return Err(ElfError::UnsupportedType);
    }
    if hdr.e_machine != expected_machine {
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

    let is_pie = hdr.e_type == ET_DYN;

    // ── جولة أولى: تحديد أدنى عنوان PT_LOAD لحساب إزاحة PIE ────────────
    let mut raw_vmin: u64 = u64::MAX;
    let mut load_count = 0usize;
    for i in 0..ph_count {
        let offset = ph_off + i * ph_size;
        // Safety: تم التحقق أن (ph_off + ph_count*ph_size) ≤ data.len()
        let phdr = unsafe { read_phdr(data, offset) };
        if phdr.p_type == PT_LOAD {
            load_count += 1;
            if phdr.p_memsz > 0 && phdr.p_vaddr < raw_vmin {
                raw_vmin = phdr.p_vaddr;
            }
        }
    }
    if load_count == 0 {
        return Err(ElfError::NoLoadSegments);
    }

    let raw_min_page = if raw_vmin == u64::MAX { 0 } else { raw_vmin & !0xFFFu64 };
    let target_base = if is_pie {
        match pie_load_base {
            Some(base) => {
                let aligned = (base.checked_add(0xFFF).ok_or(ElfError::VaddrOutsideRange)?) & !0xFFFu64;
                if aligned < valid_start || aligned >= valid_end {
                    return Err(ElfError::VaddrOutsideRange);
                }
                aligned
            }
            None => raw_min_page,
        }
    } else {
        raw_min_page
    };

    let slide = if is_pie && target_base >= raw_min_page {
        target_base - raw_min_page
    } else if is_pie && pie_load_base.is_some() {
        return Err(ElfError::VaddrOutsideRange);
    } else {
        0
    };

    let rebase = |orig_vaddr: u64| -> Result<u64, ElfError> {
        if is_pie {
            let off = orig_vaddr.checked_sub(raw_min_page).ok_or(ElfError::VaddrOutsideRange)?;
            target_base.checked_add(off).ok_or(ElfError::SegmentExceedsRange)
        } else {
            Ok(orig_vaddr)
        }
    };

    let mut info = ElfInfo {
        entry_point:   rebase(hdr.e_entry)?,
        segments:      [LoadSegment::zero(); MAX_SEGMENTS],
        segment_count: 0,
        is_pie,
        pie_slide:     slide,
        vaddr_min:     raw_min_page,
        vaddr_max:     target_base,
        tls:           TlsSegment::empty(),
        dynamic:       DynamicSegment::empty(),
        has_interp:    false,
    };

    // ── جولة ثانية: استخراج PT_LOAD و PT_TLS و PT_DYNAMIC و PT_INTERP ───
    for i in 0..ph_count {
        let offset = ph_off + i * ph_size;
        // Safety: تم التحقق أن (ph_off + ph_count*ph_size) ≤ data.len()
        let phdr = unsafe { read_phdr(data, offset) };

        match phdr.p_type {
            PT_LOAD => {
                if info.segment_count >= MAX_SEGMENTS {
                    return Err(ElfError::TooManySegments);
                }
                if phdr.p_filesz > phdr.p_memsz {
                    return Err(ElfError::FileSzExceedsMemSz);
                }
                let file_end = phdr.p_offset.checked_add(phdr.p_filesz)
                    .ok_or(ElfError::SegmentDataOverflow)?;
                if file_end > data.len() as u64 {
                    return Err(ElfError::SegmentDataOutOfBounds);
                }
                let eff_vaddr = rebase(phdr.p_vaddr)?;
                if eff_vaddr < valid_start || eff_vaddr >= valid_end {
                    return Err(ElfError::VaddrOutsideRange);
                }
                let seg_end = eff_vaddr.checked_add(phdr.p_memsz)
                    .ok_or(ElfError::SegmentExceedsRange)?;
                if seg_end > valid_end {
                    return Err(ElfError::SegmentExceedsRange);
                }
                if phdr.p_memsz > MAX_SEGMENT_SIZE {
                    return Err(ElfError::SegmentTooLarge);
                }
                if seg_end > info.vaddr_max {
                    info.vaddr_max = seg_end;
                }

                info.segments[info.segment_count] = LoadSegment {
                    vaddr:       eff_vaddr,
                    file_offset: phdr.p_offset,
                    file_size:   phdr.p_filesz,
                    mem_size:    phdr.p_memsz,
                    writable:    phdr.p_flags & PF_W != 0,
                    executable:  phdr.p_flags & PF_X != 0,
                };
                info.segment_count += 1;
            }
            PT_TLS => {
                if phdr.p_filesz > phdr.p_memsz || phdr.p_memsz > MAX_SEGMENT_SIZE {
                    return Err(ElfError::InvalidTlsSegment);
                }
                let file_end = phdr.p_offset.checked_add(phdr.p_filesz)
                    .ok_or(ElfError::InvalidTlsSegment)?;
                if file_end > data.len() as u64 {
                    return Err(ElfError::InvalidTlsSegment);
                }
                let eff_align = phdr.p_align.max(1);
                if !eff_align.is_power_of_two() || eff_align > 4096 {
                    return Err(ElfError::InvalidTlsSegment);
                }
                let tls_vaddr = if is_pie && phdr.p_vaddr >= raw_min_page {
                    rebase(phdr.p_vaddr).unwrap_or(phdr.p_vaddr)
                } else {
                    phdr.p_vaddr
                };
                info.tls = TlsSegment {
                    present:     true,
                    vaddr:       tls_vaddr,
                    file_offset: phdr.p_offset,
                    file_size:   phdr.p_filesz,
                    mem_size:    phdr.p_memsz,
                    align:       eff_align,
                };
            }
            PT_DYNAMIC => {
                let file_end = phdr.p_offset.checked_add(phdr.p_filesz)
                    .ok_or(ElfError::SegmentDataOverflow)?;
                if file_end <= data.len() as u64 {
                    let dyn_vaddr = if is_pie && phdr.p_vaddr >= raw_min_page {
                        rebase(phdr.p_vaddr).unwrap_or(phdr.p_vaddr)
                    } else {
                        phdr.p_vaddr
                    };
                    info.dynamic = DynamicSegment {
                        present:     true,
                        vaddr:       dyn_vaddr,
                        file_offset: phdr.p_offset,
                        mem_size:    phdr.p_filesz,
                    };
                }
            }
            PT_INTERP => {
                let file_end = phdr.p_offset.checked_add(phdr.p_filesz)
                    .ok_or(ElfError::SegmentDataOverflow)?;
                if phdr.p_filesz > 0 && file_end <= data.len() as u64 {
                    info.has_interp = true;
                }
            }
            _ => {}
        }
    }

    if info.segment_count == 0 {
        return Err(ElfError::NoLoadSegments);
    }

    if info.entry_point < valid_start || info.entry_point >= valid_end {
        return Err(ElfError::VaddrOutsideRange);
    }

    if require_exec_entry {
        let ep = info.entry_point;
        let entry_ok = info.segments[..info.segment_count].iter().any(|seg| {
            seg.executable && ep >= seg.vaddr && ep < seg.vaddr.saturating_add(seg.file_size)
        });
        if !entry_ok {
            return Err(ElfError::EntryNotInExecSegment);
        }
    }

    Ok(info)
}

/// تحويل عنوان افتراضي (سواء مُعاد تموضعه أم خام من ملف `ET_DYN`) إلى إزاحة في `data`
pub fn vaddr_to_file_offset(info: &ElfInfo, vaddr: u64, is_rebased: bool) -> Option<usize> {
    let target = if is_rebased || !info.is_pie {
        vaddr
    } else {
        vaddr.checked_add(info.pie_slide)?
    };
    for seg in &info.segments[..info.segment_count] {
        let end = seg.vaddr.saturating_add(seg.file_size);
        if target >= seg.vaddr && target < end {
            let delta = target - seg.vaddr;
            return Some((seg.file_offset + delta) as usize);
        }
    }
    None
}

/// استخراج معلومات جدول `DT_RELA` (`rela_file_off`, `rela_bytes`, `rela_ent_size`) من `PT_DYNAMIC`
pub fn find_dynamic_rela(data: &[u8], info: &ElfInfo) -> Option<(usize, usize, usize)> {
    if !info.dynamic.present || info.dynamic.mem_size == 0 {
        return None;
    }
    let dyn_off = info.dynamic.file_offset as usize;
    let dyn_len = info.dynamic.mem_size as usize;
    let dyn_end = dyn_off.checked_add(dyn_len)?;
    if dyn_end > data.len() {
        return None;
    }
    let entry_sz = core::mem::size_of::<crate::header::Elf64Dyn>();
    let mut dt_rela: Option<u64> = None;
    let mut dt_relasz: usize = 0;
    let mut dt_relaent: usize = core::mem::size_of::<crate::header::Elf64Rela>();

    let mut pos = dyn_off;
    while pos + entry_sz <= dyn_end {
        // SAFETY: `pos + entry_sz <= dyn_end <= data.len()`.
        let d = unsafe { read_dyn(data, pos) };
        if d.d_tag == DT_NULL {
            break;
        }
        match d.d_tag {
            DT_RELA => dt_rela = Some(d.d_val),
            DT_RELASZ => dt_relasz = d.d_val as usize,
            DT_RELAENT => dt_relaent = d.d_val as usize,
            _ => {}
        }
        pos += entry_sz;
    }

    let rela_vaddr = dt_rela?;
    if dt_relasz == 0 || dt_relaent < core::mem::size_of::<crate::header::Elf64Rela>() {
        return None;
    }
    // Note: in ET_DYN ELF binaries, DT_RELA in file header holds the unrelocated file vaddr
    let rela_off = vaddr_to_file_offset(info, rela_vaddr, false)
        .or_else(|| vaddr_to_file_offset(info, rela_vaddr, true))?;
    let rela_end = rela_off.checked_add(dt_relasz)?;
    if rela_end > data.len() {
        return None;
    }
    Some((rela_off, dt_relasz, dt_relaent))
}

/// تطبيق إعادة التموضع النسبي (`R_*_RELATIVE`) عبر دالة كتابة آمنة `(rebased_vaddr, value)`
pub fn apply_pie_relative_relocs(
    data: &[u8],
    info: &ElfInfo,
    expected_reloc_type: u32,
    mut write_u64: impl FnMut(u64, u64),
) -> usize {
    if !info.is_pie || info.pie_slide == 0 {
        return 0;
    }
    let (rela_off, rela_bytes, ent_sz) = match find_dynamic_rela(data, info) {
        Some(v) => v,
        None => return 0,
    };
    let reloc_base = info.pie_slide as i64;
    let mut applied = 0usize;
    let mut off = rela_off;
    let end = rela_off + rela_bytes;
    while off + ent_sz <= end {
        // SAFETY: `off + ent_sz <= end <= data.len()` and `ent_sz >= size_of::<Elf64Rela>()`.
        let r = unsafe { read_rela(data, off) };
        let r_type = (r.r_info & 0xFFFF_FFFF) as u32;
        if r_type == expected_reloc_type {
            if let Some(target_vaddr) = r.r_offset.checked_add(info.pie_slide) {
                let relocated = (reloc_base.wrapping_add(r.r_addend)) as u64;
                write_u64(target_vaddr, relocated);
                applied += 1;
            }
        }
        off += ent_sz;
    }
    applied
}
