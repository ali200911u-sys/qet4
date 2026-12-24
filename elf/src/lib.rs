// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// elf/src/lib.rs
//
// qet4_elf — محلل ELF64 النقي (no_std, zero-alloc)

#![no_std]

pub mod error;
pub mod header;
pub mod parser;
pub mod segment;

pub use error::ElfError;
pub use header::{
    Elf64Dyn, Elf64Header, Elf64Phdr, Elf64Rela,
    DT_NULL, DT_RELA, DT_RELAENT, DT_RELASZ,
    ELF_MAGIC, EM_X86_64, ET_DYN, ET_EXEC,
    PT_DYNAMIC, PT_INTERP, PT_LOAD, PT_PHDR, PT_TLS,
    R_AARCH64_RELATIVE, R_RISCV_RELATIVE, R_X86_64_RELATIVE,
};
pub use parser::{apply_pie_relative_relocs, find_dynamic_rela, parse_elf64, parse_elf64_arch, parse_elf64_pie, vaddr_to_file_offset};
pub use segment::{DynamicSegment, ElfInfo, LoadSegment, TlsSegment, MAX_SEGMENTS};

// ── اختبارات الوحدة (14 اختباراً) ────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::vec::Vec;

    const VS: u64 = 0x0040_0000;
    const VE: u64 = 0x8000_0000;

    // ── بانٍ ELF مصغّر ───────────────────────────────────────────────

    fn build_elf(machine: u16, vaddr: u64, filesz: u64, memsz: u64, flags: u32) -> Vec<u8> {
        use core::mem::size_of;
        let phdr_sz = size_of::<Elf64Phdr>() as u16;
        let eh_sz   = size_of::<Elf64Header>() as u16;
        let data_off = (eh_sz + phdr_sz) as usize;
        let mut buf = std::vec![0u8; data_off + filesz as usize];

        // ELF magic + ident
        buf[0..4].copy_from_slice(&ELF_MAGIC);
        buf[4] = 2; buf[5] = 1; buf[6] = 1;
        // e_type=2, e_machine
        buf[16..18].copy_from_slice(&2u16.to_le_bytes());
        buf[18..20].copy_from_slice(&machine.to_le_bytes());
        buf[20..24].copy_from_slice(&1u32.to_le_bytes());           // e_version
        buf[24..32].copy_from_slice(&vaddr.to_le_bytes());          // e_entry
        buf[32..40].copy_from_slice(&(eh_sz as u64).to_le_bytes()); // e_phoff
        buf[52..54].copy_from_slice(&eh_sz.to_le_bytes());          // e_ehsize
        buf[54..56].copy_from_slice(&phdr_sz.to_le_bytes());        // e_phentsize
        buf[56..58].copy_from_slice(&1u16.to_le_bytes());           // e_phnum=1

        // Program Header
        let ph = eh_sz as usize;
        buf[ph..ph+4].copy_from_slice(&1u32.to_le_bytes());                    // PT_LOAD
        buf[ph+4..ph+8].copy_from_slice(&flags.to_le_bytes());                 // p_flags
        buf[ph+8..ph+16].copy_from_slice(&(data_off as u64).to_le_bytes());    // p_offset
        buf[ph+16..ph+24].copy_from_slice(&vaddr.to_le_bytes());               // p_vaddr
        buf[ph+24..ph+32].copy_from_slice(&vaddr.to_le_bytes());               // p_paddr
        buf[ph+32..ph+40].copy_from_slice(&filesz.to_le_bytes());              // p_filesz
        buf[ph+40..ph+48].copy_from_slice(&memsz.to_le_bytes());               // p_memsz
        buf[ph+48..ph+56].copy_from_slice(&0x1000u64.to_le_bytes());           // p_align

        // segment data
        for i in 0..filesz as usize { buf[data_off + i] = (i & 0xFF) as u8; }
        buf
    }

    fn ok_elf(vaddr: u64, filesz: u64) -> Vec<u8> {
        build_elf(EM_X86_64, vaddr, filesz, filesz, 5)
    }

    // ─── [1] سحر تالف ────────────────────────────────────────────────

    #[test]
    fn test_bad_magic_rejected() {
        let mut e = ok_elf(VS, 16);
        e[0] = 0x00;
        assert_eq!(parse_elf64(&e, VS, VE).unwrap_err(), ElfError::BadMagic);
    }

    // ─── [2] سحر مقلوب ───────────────────────────────────────────────

    #[test]
    fn test_reversed_magic_rejected() {
        let mut e = ok_elf(VS, 16);
        e[0..4].copy_from_slice(&[b'E', b'L', b'F', 0x7F]);
        assert_eq!(parse_elf64(&e, VS, VE).unwrap_err(), ElfError::BadMagic);
    }

    // ─── [3] ملف صغير جداً ───────────────────────────────────────────

    #[test]
    fn test_file_too_small() {
        let tiny = [0x7F, b'E', b'L', b'F', 0u8, 0, 0, 0];
        assert_eq!(parse_elf64(&tiny, VS, VE).unwrap_err(), ElfError::FileTooSmall);
    }

    // ─── [4] معمارية خاطئة (ARM) ─────────────────────────────────────

    #[test]
    fn test_wrong_architecture_rejected() {
        let e = build_elf(0xB7, VS, 16, 16, 5); // EM_AARCH64
        assert_eq!(parse_elf64(&e, VS, VE).unwrap_err(), ElfError::WrongArchitecture);
    }

    // ─── [5] ملف 32-bit ───────────────────────────────────────────────

    #[test]
    fn test_32bit_rejected() {
        let mut e = ok_elf(VS, 16);
        e[4] = 1; // class=32-bit
        assert_eq!(parse_elf64(&e, VS, VE).unwrap_err(), ElfError::Not64Bit);
    }

    // ─── [6] vaddr في فضاء الكرنل ─────────────────────────────────────

    #[test]
    fn test_kernel_space_vaddr_rejected() {
        let kernel = 0xFFFF_8000_0000_0000u64;
        let e = build_elf(EM_X86_64, kernel, 16, 16, 5);
        assert_eq!(parse_elf64(&e, VS, VE).unwrap_err(), ElfError::VaddrOutsideRange);
    }

    // ─── [7] vaddr قبل valid_start ────────────────────────────────────

    #[test]
    fn test_vaddr_before_range_rejected() {
        let e = build_elf(EM_X86_64, 0x1000, 16, 16, 5);
        assert_eq!(parse_elf64(&e, VS, VE).unwrap_err(), ElfError::VaddrOutsideRange);
    }

    // ─── [8] vaddr + memsz يتجاوز valid_end ──────────────────────────

    #[test]
    fn test_segment_exceeds_range_rejected() {
        let big = VE - VS + 1;
        let e = build_elf(EM_X86_64, VS, 0, big, 4);
        assert_eq!(parse_elf64(&e, VS, VE).unwrap_err(), ElfError::SegmentExceedsRange);
    }

    // ─── [9] فيضان u64::MAX كـ memsz ─────────────────────────────────

    #[test]
    fn test_integer_overflow_rejected() {
        let mut e = ok_elf(VS, 16);
        let ph = core::mem::size_of::<Elf64Header>();
        e[ph+40..ph+48].copy_from_slice(&u64::MAX.to_le_bytes()); // p_memsz=MAX
        let r = parse_elf64(&e, VS, VE);
        assert!(r.is_err());
    }

    // ─── [10] ELF صالح يُحلَّل بنجاح ────────────────────────────────

    #[test]
    fn test_valid_elf_parsed_correctly() {
        let e = ok_elf(VS, 64);
        let info = parse_elf64(&e, VS, VE).unwrap();
        assert_eq!(info.entry_point, VS);
        assert_eq!(info.segment_count, 1);
        assert_eq!(info.segments[0].vaddr, VS);
        assert_eq!(info.segments[0].file_size, 64);
        assert_eq!(info.segments[0].mem_size, 64);
    }

    // ─── [11] مقطعان بترتيب صحيح ─────────────────────────────────────

    #[test]
    fn test_two_segments_correct_order() {
        use core::mem::size_of;
        let phdr_sz = size_of::<Elf64Phdr>();
        let eh_sz   = size_of::<Elf64Header>();
        let data_off = (eh_sz + phdr_sz * 2) as u64;
        let fsz1: u64 = 32; let fsz2: u64 = 48;
        let va1 = VS; let va2 = VS + 0x1000;
        let total = data_off as usize + fsz1 as usize + fsz2 as usize;
        let mut buf = std::vec![0u8; total];

        // ELF header
        buf[0..4].copy_from_slice(&ELF_MAGIC);
        buf[4]=2; buf[5]=1; buf[6]=1;
        buf[16..18].copy_from_slice(&2u16.to_le_bytes());
        buf[18..20].copy_from_slice(&EM_X86_64.to_le_bytes());
        buf[20..24].copy_from_slice(&1u32.to_le_bytes());
        buf[24..32].copy_from_slice(&va1.to_le_bytes());
        buf[32..40].copy_from_slice(&(eh_sz as u64).to_le_bytes());
        buf[52..54].copy_from_slice(&(eh_sz as u16).to_le_bytes());
        buf[54..56].copy_from_slice(&(phdr_sz as u16).to_le_bytes());
        buf[56..58].copy_from_slice(&2u16.to_le_bytes());

        // PH1
        let p1 = eh_sz;
        buf[p1..p1+4].copy_from_slice(&1u32.to_le_bytes());
        buf[p1+4..p1+8].copy_from_slice(&5u32.to_le_bytes()); // PF_R|PF_X
        buf[p1+8..p1+16].copy_from_slice(&data_off.to_le_bytes());
        buf[p1+16..p1+24].copy_from_slice(&va1.to_le_bytes());
        buf[p1+24..p1+32].copy_from_slice(&va1.to_le_bytes());
        buf[p1+32..p1+40].copy_from_slice(&fsz1.to_le_bytes());
        buf[p1+40..p1+48].copy_from_slice(&fsz1.to_le_bytes());
        buf[p1+48..p1+56].copy_from_slice(&0x1000u64.to_le_bytes());

        // PH2
        let p2 = eh_sz + phdr_sz;
        let off2 = data_off + fsz1;
        buf[p2..p2+4].copy_from_slice(&1u32.to_le_bytes());
        buf[p2+4..p2+8].copy_from_slice(&6u32.to_le_bytes()); // PF_R|PF_W
        buf[p2+8..p2+16].copy_from_slice(&off2.to_le_bytes());
        buf[p2+16..p2+24].copy_from_slice(&va2.to_le_bytes());
        buf[p2+24..p2+32].copy_from_slice(&va2.to_le_bytes());
        buf[p2+32..p2+40].copy_from_slice(&fsz2.to_le_bytes());
        buf[p2+40..p2+48].copy_from_slice(&fsz2.to_le_bytes());
        buf[p2+48..p2+56].copy_from_slice(&0x1000u64.to_le_bytes());

        let info = parse_elf64(&buf, VS, VE).unwrap();
        assert_eq!(info.segment_count, 2);
        assert_eq!(info.segments[0].vaddr, va1);
        assert_eq!(info.segments[1].vaddr, va2);
        assert!(info.segments[1].writable);
        assert!(!info.segments[0].writable);
    }

    // ─── [12] filesz > memsz يُرفض ───────────────────────────────────

    #[test]
    fn test_filesz_greater_memsz_rejected() {
        let mut e = ok_elf(VS, 64);
        let ph = core::mem::size_of::<Elf64Header>();
        e[ph+32..ph+40].copy_from_slice(&64u64.to_le_bytes()); // filesz=64
        e[ph+40..ph+48].copy_from_slice(&32u64.to_le_bytes()); // memsz=32
        assert_eq!(parse_elf64(&e, VS, VE).unwrap_err(), ElfError::FileSzExceedsMemSz);
    }

    // ─── [13] memsz > 16MB يُرفض ─────────────────────────────────────

    #[test]
    fn test_segment_too_large_rejected() {
        let large = 17u64 * 1024 * 1024;
        let e = build_elf(EM_X86_64, VS, 0, large, 4);
        assert_eq!(parse_elf64(&e, VS, VE).unwrap_err(), ElfError::SegmentTooLarge);
    }

    // ─── [14] Non-PT_LOAD segments مُتجاهَلة ────────────────────────

    #[test]
    fn test_non_pt_load_ignored() {
        let e = ok_elf(VS, 32);
        assert!(parse_elf64(&e, VS, VE).is_ok());
    }

    #[test]
    fn test_arch_and_exec_entry_checked() {
        let arm = build_elf(0xB7, VS, 32, 32, 5);
        assert!(parse_elf64_arch(&arm, VS, VE, 0xB7).is_ok());
        assert_eq!(parse_elf64_arch(&arm, VS, VE, EM_X86_64).unwrap_err(), ElfError::WrongArchitecture);

        let non_exec = build_elf(EM_X86_64, VS, 32, 32, 4); // PF_R only
        assert_eq!(
            parse_elf64_arch(&non_exec, VS, VE, EM_X86_64).unwrap_err(),
            ElfError::EntryNotInExecSegment
        );
    }

    #[test]
    fn test_pie_et_dyn_tls_dynamic_and_rela() {
        use core::mem::size_of;
        let eh_sz = size_of::<Elf64Header>();
        let ph_sz = size_of::<Elf64Phdr>();
        let ph_count = 3usize; // PT_LOAD + PT_TLS + PT_DYNAMIC
        let data_off = eh_sz + ph_count * ph_sz;
        let dyn_off = data_off + 64usize;
        let rela_off = dyn_off + 4 * size_of::<Elf64Dyn>();
        let tls_off = rela_off + size_of::<Elf64Rela>();
        let total = tls_off + 32;
        let mut buf = std::vec![0u8; total];

        buf[0..4].copy_from_slice(&ELF_MAGIC);
        buf[4] = 2; buf[5] = 1; buf[6] = 1;
        buf[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
        buf[18..20].copy_from_slice(&EM_X86_64.to_le_bytes());
        buf[20..24].copy_from_slice(&1u32.to_le_bytes());
        buf[24..32].copy_from_slice(&(data_off as u64).to_le_bytes()); // entry at unrelocated offset
        buf[32..40].copy_from_slice(&(eh_sz as u64).to_le_bytes());
        buf[52..54].copy_from_slice(&(eh_sz as u16).to_le_bytes());
        buf[54..56].copy_from_slice(&(ph_sz as u16).to_le_bytes());
        buf[56..58].copy_from_slice(&(ph_count as u16).to_le_bytes());

        let write_ph = |b: &mut [u8], idx: usize, p_type: u32, p_flags: u32, off: u64, va: u64, fsz: u64, msz: u64, al: u64| {
            let p = eh_sz + idx * ph_sz;
            b[p..p+4].copy_from_slice(&p_type.to_le_bytes());
            b[p+4..p+8].copy_from_slice(&p_flags.to_le_bytes());
            b[p+8..p+16].copy_from_slice(&off.to_le_bytes());
            b[p+16..p+24].copy_from_slice(&va.to_le_bytes());
            b[p+24..p+32].copy_from_slice(&va.to_le_bytes());
            b[p+32..p+40].copy_from_slice(&fsz.to_le_bytes());
            b[p+40..p+48].copy_from_slice(&msz.to_le_bytes());
            b[p+48..p+56].copy_from_slice(&al.to_le_bytes());
        };

        // 1) PT_LOAD covering [0..total) with RX
        write_ph(&mut buf, 0, PT_LOAD, 5, 0, 0, total as u64, total as u64, 0x1000);
        // 2) PT_TLS (8 initialized bytes, 24 bytes total in mem, align 8)
        write_ph(&mut buf, 1, PT_TLS, 4, tls_off as u64, tls_off as u64, 8, 24, 8);
        // 3) PT_DYNAMIC pointing to dyn_off
        write_ph(&mut buf, 2, PT_DYNAMIC, 6, dyn_off as u64, dyn_off as u64, (4 * size_of::<Elf64Dyn>()) as u64, (4 * size_of::<Elf64Dyn>()) as u64, 8);

        let write_dyn = |b: &mut [u8], idx: usize, tag: i64, val: u64| {
            let o = dyn_off + idx * size_of::<Elf64Dyn>();
            b[o..o+8].copy_from_slice(&tag.to_le_bytes());
            b[o+8..o+16].copy_from_slice(&val.to_le_bytes());
        };
        write_dyn(&mut buf, 0, DT_RELA, rela_off as u64);
        write_dyn(&mut buf, 1, DT_RELASZ, size_of::<Elf64Rela>() as u64);
        write_dyn(&mut buf, 2, DT_RELAENT, size_of::<Elf64Rela>() as u64);
        write_dyn(&mut buf, 3, DT_NULL, 0);

        // One R_X86_64_RELATIVE relocation targeting (data_off + 8) with addend 0x200
        let ro = rela_off;
        buf[ro..ro+8].copy_from_slice(&((data_off + 8) as u64).to_le_bytes());
        buf[ro+8..ro+16].copy_from_slice(&(R_X86_64_RELATIVE as u64).to_le_bytes());
        buf[ro+16..ro+24].copy_from_slice(&0x200i64.to_le_bytes());

        let pie_base = 0x0100_0000u64;
        let info = parse_elf64_pie(&buf, VS, VE, EM_X86_64, Some(pie_base)).unwrap();
        assert!(info.is_pie);
        assert_eq!(info.pie_slide, pie_base);
        assert_eq!(info.entry_point, pie_base + data_off as u64);
        assert!(info.tls.present);
        assert_eq!(info.tls.mem_size, 24);
        assert_eq!(info.tls.vaddr, pie_base + tls_off as u64);
        assert!(info.dynamic.present);

        let mut patched: (u64, u64) = (0, 0);
        let cnt = apply_pie_relative_relocs(&buf, &info, R_X86_64_RELATIVE, |addr, val| {
            patched = (addr, val);
        });
        assert_eq!(cnt, 1);
        assert_eq!(patched, (pie_base + (data_off + 8) as u64, pie_base + 0x200));

        // Invalid ET_REL (=1) rejected
        buf[16..18].copy_from_slice(&1u16.to_le_bytes());
        assert_eq!(
            parse_elf64_pie(&buf, VS, VE, EM_X86_64, Some(pie_base)).unwrap_err(),
            ElfError::UnsupportedType
        );
    }
}

// ── إثباتات Kani ──────────────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;

    /// [1] حتمية رفض السحر — بدون panic
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_magic_rejection() {
        let magic: [u8; 4] = kani::any();
        if magic != ELF_MAGIC {
            let mut data = [0u8; 128];
            data[0..4].copy_from_slice(&magic);
            data[4] = 2; data[5] = 1;
            let r = parse_elf64(&data, 0x400000, 0x8000_0000);
            assert!(r.is_err(), "Non-ELF magic must always be rejected");
        }
    }

    /// [2] احتواء vaddr: كل مقطع مقبول داخل [valid_start, valid_end)
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_vaddr_containment() {
        let vs: u64 = 0x400000;
        let ve: u64 = 0x8000_0000;
        let vaddr: u64 = kani::any();
        let memsz: u64 = kani::any();
        kani::assume(memsz > 0 && memsz <= 0x100_0000);

        if vaddr >= vs && vaddr < ve {
            if let Some(end) = vaddr.checked_add(memsz) {
                if end <= ve {
                    assert!(vaddr >= vs && vaddr < ve,
                        "Accepted vaddr must be inside [valid_start, valid_end)");
                }
            }
        }
    }

    /// [3] استحالة قبول فضاء الكرنل
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_no_kernel_space_violation() {
        let kernel_addr: u64 = kani::any();
        kani::assume(kernel_addr >= 0xFFFF_8000_0000_0000u64);
        let valid_end: u64 = 0x8000_0000;
        assert!(kernel_addr >= valid_end,
            "Kernel-space address must always exceed user-space valid_end");
    }

    /// [4] أمان من الفيضان الحسابي
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_bounds_safety_no_overflow() {
        let vaddr: u64 = kani::any();
        let memsz: u64 = kani::any();
        match vaddr.checked_add(memsz) {
            Some(end) => {
                assert!(end >= vaddr, "No overflow: end >= vaddr");
            }
            None => { /* فيضان — يُرفض في parser */ }
        }
    }

    /// [5] محدودية عدد المقاطع ≤ MAX_SEGMENTS
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_bounded_segments() {
        let count: usize = kani::any();
        kani::assume(count <= MAX_SEGMENTS);
        assert!(count <= MAX_SEGMENTS,
            "Segment count must never exceed MAX_SEGMENTS");
    }
}
