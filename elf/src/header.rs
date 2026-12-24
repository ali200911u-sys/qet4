// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// elf/src/header.rs — هياكل ELF64 المحاذاة بدقة

/// السحر: 0x7F 'E' 'L' 'F'
pub const ELF_MAGIC: [u8; 4] = [0x7F, b'E', b'L', b'F'];

/// EM_X86_64 — المعمارية المدعومة
pub const EM_X86_64: u16 = 0x3E;

/// أنواع ملف ELF (`e_type`)
pub const ET_EXEC: u16 = 2;
pub const ET_DYN:  u16 = 3;

/// أنواع مقاطع Program Header (`p_type`)
pub const PT_LOAD:    u32 = 1;
pub const PT_DYNAMIC: u32 = 2;
pub const PT_INTERP:  u32 = 3;
pub const PT_PHDR:    u32 = 6;
pub const PT_TLS:     u32 = 7;

/// وسوم `.dynamic` الأساسية لإعادة التموضع
pub const DT_NULL:      i64 = 0;
pub const DT_RELA:      i64 = 7;
pub const DT_RELASZ:    i64 = 8;
pub const DT_RELAENT:   i64 = 9;
pub const DT_RELACOUNT: i64 = 0x6FFF_FFF9;

/// أنواع إعادة التموضع النسبية PIE عبر المعماريات
pub const R_X86_64_RELATIVE:  u32 = 8;
pub const R_AARCH64_RELATIVE: u32 = 1027;
pub const R_RISCV_RELATIVE:   u32 = 3;

/// أعلام حماية القطعة
pub const PF_X: u32 = 1; // تنفيذ
pub const PF_W: u32 = 2; // كتابة
pub const PF_R: u32 = 4; // قراءة

/// الحد الأقصى لحجم قطعة واحدة (16 MB) — حماية PMM
pub const MAX_SEGMENT_SIZE: u64 = 16 * 1024 * 1024;

/// رأس ELF64 — تخطيط C دقيق
///
/// ⚠️ يُقرأ دائماً بـ `read_unaligned` لأن الـ `data` قد تكون غير محاذاة
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Elf64Header {
    pub e_ident:     [u8; 16], // السحر + class + data + version + OS/ABI
    pub e_type:      u16,       // نوع الملف (ET_EXEC=2 / ET_DYN=3)
    pub e_machine:   u16,       // المعمارية (EM_X86_64=0x3E)
    pub e_version:   u32,
    pub e_entry:     u64,       // نقطة الدخول
    pub e_phoff:     u64,       // إزاحة Program Headers
    pub e_shoff:     u64,
    pub e_flags:     u32,
    pub e_ehsize:    u16,
    pub e_phentsize: u16,       // حجم كل Program Header
    pub e_phnum:     u16,       // عدد Program Headers
    pub e_shentsize: u16,
    pub e_shnum:     u16,
    pub e_shstrndx:  u16,
}

/// Program Header (Segment Header) — تخطيط C دقيق
///
/// ⚠️ يُقرأ دائماً بـ `read_unaligned`
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Elf64Phdr {
    pub p_type:   u32, // نوع القطعة (PT_LOAD=1, PT_DYNAMIC=2, PT_INTERP=3, PT_TLS=7)
    pub p_flags:  u32, // أعلام (PF_R | PF_W | PF_X)
    pub p_offset: u64, // إزاحة في الملف
    pub p_vaddr:  u64, // العنوان الافتراضي المطلوب
    pub p_paddr:  u64, // العنوان الفيزيائي (مُهمَل)
    pub p_filesz: u64, // حجم البيانات في الملف
    pub p_memsz:  u64, // حجم القطعة في الذاكرة (≥ filesz)
    pub p_align:  u64, // محاذاة
}

/// مدخل جدول `.dynamic` لملفات ELF64
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Elf64Dyn {
    pub d_tag: i64,
    pub d_val: u64,
}

/// مدخل إعادة التموضع ELF64 RELA
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Elf64Rela {
    pub r_offset: u64,
    pub r_info:   u64,
    pub r_addend: i64,
}

/// قراءة آمنة لـ Elf64Header من بايتات (بدون alignment requirement)
///
/// # Safety
/// `data` يجب أن يحتوي على `size_of::<Elf64Header>()` بايتاً على الأقل
pub unsafe fn read_header(data: &[u8]) -> Elf64Header {
    core::ptr::read_unaligned(data.as_ptr() as *const Elf64Header)
}

/// قراءة آمنة لـ Elf64Phdr من إزاحة محددة (بدون alignment requirement)
///
/// # Safety
/// `offset + size_of::<Elf64Phdr>()` يجب أن يكون داخل حدود `data`
pub unsafe fn read_phdr(data: &[u8], offset: usize) -> Elf64Phdr {
    core::ptr::read_unaligned(data.as_ptr().add(offset) as *const Elf64Phdr)
}

/// # Safety
/// `offset + size_of::<Elf64Dyn>()` must be within `data`.
pub unsafe fn read_dyn(data: &[u8], offset: usize) -> Elf64Dyn {
    core::ptr::read_unaligned(data.as_ptr().add(offset) as *const Elf64Dyn)
}

/// # Safety
/// `offset + size_of::<Elf64Rela>()` must be within `data`.
pub unsafe fn read_rela(data: &[u8], offset: usize) -> Elf64Rela {
    core::ptr::read_unaligned(data.as_ptr().add(offset) as *const Elf64Rela)
}
