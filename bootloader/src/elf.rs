// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// bootloader/src/elf.rs
//
// محلل ELF64 للبوتلودر
// يقرأ qet4.elf من ESP ويحمّل كل PT_LOAD segment إلى عنوانه الفيزيائي
// ثم يُرجع عنوان نقطة الدخول (kernel_main_uefi)
//
// التحقق الدفاعي: يستخدم bootloader_core للتحقق من كل مدخل قبل معالجته

use crate::uefi_types::*;
use bootloader_core::{
    validate_elf_header, validate_segment, calc_ph_pos, ceil_div_4096,
};

// ── ثوابت ELF64 ──────────────────────────────────────────────────────────

const ELF_MAGIC:    u32 = 0x464C_457F;  // "\x7fELF" كـ u32 little-endian
const ET_EXEC:      u16 = 2;
const EM_X86_64:    u16 = 0x003E;
const PT_LOAD:      u32 = 1;

// ── هياكل ELF64 ──────────────────────────────────────────────────────────

#[repr(C)]
struct Elf64Header {
    e_ident:     [u8; 16],    // Magic + class + data + version + OS/ABI...
    e_type:      u16,         // ET_EXEC = 2
    e_machine:   u16,         // EM_X86_64 = 0x3E
    e_version:   u32,
    e_entry:     u64,         // ← عنوان kernel_main_uefi
    e_phoff:     u64,         // offset جدول Program Headers من بداية الملف
    e_shoff:     u64,
    e_flags:     u32,
    e_ehsize:    u16,
    e_phentsize: u16,         // حجم كل Program Header entry
    e_phnum:     u16,         // عدد Program Headers
    e_shentsize: u16,
    e_shnum:     u16,
    e_shstrndx:  u16,
}

#[repr(C)]
struct Elf64ProgramHeader {
    p_type:   u32,   // PT_LOAD = 1
    p_flags:  u32,   // R=4, W=2, X=1
    p_offset: u64,   // offset في الملف
    p_vaddr:  u64,   // عنوان افتراضي مطلوب
    p_paddr:  u64,   // عنوان فيزيائي مطلوب — نستخدم هذا
    p_filesz: u64,   // حجم البيانات في الملف
    p_memsz:  u64,   // حجم في الذاكرة (≥ filesz، الفرق = BSS)
    p_align:  u64,   // محاذاة
}

// ── تحميل الكرنل ─────────────────────────────────────────────────────────

/// تحميل qet4.elf من ESP وإرجاع عنوان نقطة الدخول
///
/// الخطوات:
/// 1. فتح الملف من مجلد الجذر في ESP
/// 2. قراءة ترويسة ELF والتحقق منها
/// 3. لكل PT_LOAD: حجز صفحات عند العنوان الفيزيائي ونسخ البيانات
/// 4. إرجاع e_entry
///
/// # Safety
/// يكتب مباشرة على العناوين الفيزيائية — يجب أن تكون حرة وغير محجوزة
pub unsafe fn load_kernel(
    st:      *mut crate::uefi_types::EfiSystemTable,
    root:    *mut EfiFileProtocol,
    boot_sv: *mut EfiBootServices,
) -> Result<u64, &'static str> {
    // [1] فتح ملف qet4.elf من ESP
    let filename: [u16; 9] = [
        b'q' as u16, b'e' as u16, b't' as u16, b'4' as u16,
        b'.' as u16, b'e' as u16, b'l' as u16, b'f' as u16,
        0u16,  // null terminator
    ];

    let mut file_handle: *mut EfiFileProtocol = core::ptr::null_mut();
    let status = ((*root).open)(
        root,
        &mut file_handle,
        filename.as_ptr(),
        EFI_FILE_MODE_READ,
        0,
    );
    if status != 0 {
        return Err("Cannot open qet4.elf from ESP");
    }

    // [1b] جلب الحجم الفعلي للملف عبر UEFI
    // seek لـ MAX_U64 ثم get_position — UEFI يُعيد آخر offset صالح (الحجم الفعلي)
    let seek_status = ((*file_handle).set_position)(file_handle, 0xFFFF_FFFF_FFFF_FFFF);
    if seek_status != 0 {
        return Err("qet4.elf: failed to seek to end of file");
    }
    let mut actual_file_size: u64 = 0;
    let pos_status = ((*file_handle).get_position)(file_handle, &mut actual_file_size);
    if pos_status != 0 || actual_file_size == 0 {
        return Err("qet4.elf: cannot determine valid file size");
    }
    // العودة لبداية الملف
    set_file_position(file_handle, 0)?;

    // [2] قراءة ترويسة ELF (64 bytes)
    let mut header = Elf64Header {
        e_ident: [0u8; 16],
        e_type: 0, e_machine: 0, e_version: 0,
        e_entry: 0, e_phoff: 0, e_shoff: 0, e_flags: 0,
        e_ehsize: 0, e_phentsize: 0, e_phnum: 0,
        e_shentsize: 0, e_shnum: 0, e_shstrndx: 0,
    };
    let expected_header_size = core::mem::size_of::<Elf64Header>() as u64;
    let mut header_size = expected_header_size;

    read_file(file_handle, &mut header_size, &mut header as *mut _ as *mut u8)?;

    // التحقق من أن القراءة اكتملت — ملف مقطوع = خطأ صريح
    if header_size != expected_header_size {
        return Err("qet4.elf: truncated or incomplete ELF header read");
    }

    // [3] التحقق من ELF magic
    let magic = u32::from_le_bytes([
        header.e_ident[0], header.e_ident[1],
        header.e_ident[2], header.e_ident[3],
    ]);
    if magic != ELF_MAGIC {
        return Err("qet4.elf: invalid ELF magic");
    }
    if header.e_machine != EM_X86_64 {
        return Err("qet4.elf: not x86_64 ELF");
    }
    if header.e_type != ET_EXEC {
        return Err("qet4.elf: not executable ELF");
    }

    let entry_point = header.e_entry;
    let ph_offset   = header.e_phoff;
    let ph_count    = header.e_phnum as usize;
    let ph_entsize  = header.e_phentsize as usize;

    // [جديد] التحقق الكامل من الترويسة عبر bootloader_core
    // يستخدم actual_file_size الحقيقي — لا رقم وهمي
    let magic = u32::from_le_bytes([
        header.e_ident[0], header.e_ident[1],
        header.e_ident[2], header.e_ident[3],
    ]);
    validate_elf_header(
        magic,
        header.e_machine,
        header.e_type,
        header.e_phnum,
        header.e_phentsize,
        header.e_phoff,
        actual_file_size,  // ← الحجم الفعلي من الـ firmware
    ).map_err(|e| e)?;

    // [4] قراءة ومعالجة Program Headers
    for i in 0..ph_count {
        // [جديد] حساب آمن عبر bootloader_core
        let ph_pos = calc_ph_pos(ph_offset, i, ph_entsize)
            .map_err(|e| e)?;
        set_file_position(file_handle, ph_pos)?;

        let mut ph = Elf64ProgramHeader {
            p_type: 0, p_flags: 0, p_offset: 0, p_vaddr: 0,
            p_paddr: 0, p_filesz: 0, p_memsz: 0, p_align: 0,
        };
        let mut ph_size = core::mem::size_of::<Elf64ProgramHeader>() as u64;
        read_file(file_handle, &mut ph_size, &mut ph as *mut _ as *mut u8)?;

        // تخطي كل شيء غير PT_LOAD
        if ph.p_type != PT_LOAD { continue; }
        if ph.p_memsz == 0      { continue; }

        // [جديد] التحقق الدفاعي من القطعة عبر bootloader_core
        // يتحقق: filesz≤memsz، داخل الملف (الحجم الحقيقي)، paddr∈[1MB,4MB)، محاذاة 4096
        validate_segment(
            ph.p_type,
            ph.p_offset,
            ph.p_filesz,
            ph.p_memsz,
            ph.p_paddr,
            actual_file_size,  // ← الحجم الفعلي — لا رقم وهمي
        ).map_err(|e| e)?;

        let paddr   = ph.p_paddr;
        let filesz  = ph.p_filesz as usize;
        let memsz   = ph.p_memsz  as usize;
        let file_of = ph.p_offset;

        // [جديد] حساب عدد الصفحات بأمان
        let pages = ceil_div_4096(ph.p_memsz).map_err(|e| e)?;

        // [4a] حجز صفحات عند العنوان الفيزيائي
        let mut phys_addr = paddr;
        let alloc_status = ((*boot_sv).allocate_pages)(
            crate::uefi_types::AllocateType::AllocateAddress, // تحديداً عند phys_addr
            2, // EfiLoaderData
            pages,
            &mut phys_addr,
        );
        // رفض صارم: أي كود غير EFI_SUCCESS = العنوان ليس ملكنا
        // فرضية معمارية صريحة: النطاق الفيزيائي [1MB, 4MB) حر عند الإقلاع
        // الكتابة على ذاكرة محجوزة للفيرموير = memory corruption على الأجهزة الحقيقية
        if alloc_status != 0 {
            // طباعة تشخيصية: كود الخطأ والعنوان الفيزيائي
            crate::print_str(st, "FATAL: allocate_pages failed! Status=0x");
            crate::print_hex(st, alloc_status as u64);
            crate::print_str(st, " paddr=0x");
            crate::print_hex(st, paddr);
            crate::print_str(st, "\r\n");
            return Err("allocate_pages failed: physical memory range [1MB, 4MB) not available");
        }

        // [4b] نسخ بيانات الـ segment من الملف إلى الذاكرة
        let dest = core::slice::from_raw_parts_mut(paddr as *mut u8, memsz);

        if filesz > 0 {
            set_file_position(file_handle, file_of)?;
            let mut read_sz = filesz as u64;
            read_file(file_handle, &mut read_sz, dest.as_mut_ptr())?;
        }

        // [4c] تصفير BSS
        if memsz > filesz {
            dest[filesz..].fill(0);
        }
    }

    // إغلاق الملف
    ((*file_handle).close)(file_handle);

    Ok(entry_point)
}

// ── دوال مساعدة لـ EFI File I/O ─────────────────────────────────────────

unsafe fn set_file_position(
    file:     *mut EfiFileProtocol,
    position: u64,
) -> Result<(), &'static str> {
    let status = ((*file).set_position)(file, position);
    if status != 0 {
        Err("EFI: set_position failed")
    } else {
        Ok(())
    }
}

unsafe fn read_file(
    file:    *mut EfiFileProtocol,
    size:    &mut u64,
    buffer:  *mut u8,
) -> Result<(), &'static str> {
    let status = ((*file).read)(file, size, buffer as *mut core::ffi::c_void);
    if status != 0 {
        Err("EFI: read failed")
    } else {
        Ok(())
    }
}
