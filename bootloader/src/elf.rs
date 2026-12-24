// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// bootloader/src/elf.rs
//
// محلل ELF64 للبوتلودر — يدعم ET_EXEC و ET_DYN (PIE)
//
// لكل PT_LOAD:
//   1. حجز صفحات عند (p_paddr + kaslr_slide) أو AnyPages fallback
//   2. نسخ البيانات من الملف + تصفير BSS
//   3. تسجيل الصلاحيات (W^X) في KERNEL_SEGS*
//
// بعد تحميل كل القطاعات:
//   4. معالجة R_X86_64_RELATIVE من .rela.dyn:
//      *ptr = load_base + r_addend    (حيث load_base = عنوان التحميل الفعلي)
//
// التحقق الدفاعي: يستخدم bootloader_core للتحقق من كل مدخل قبل معالجته

use crate::uefi_types::*;
use bootloader_core::{
    validate_segment, validate_pie_segment,
    validate_pie_virtual_window, validate_pie_entry, calc_ph_pos, ceil_div_4096,
    KERNEL_KSTACK_BASE, KASLR_ALIGN,
};
use qet4_abi::layout::{KERNEL_VIRT_BASE, KERNEL_DPM_BASE};

// ── ثوابت ELF64 ──────────────────────────────────────────────────────────

const ELF_MAGIC:  u32 = 0x464C_457F; // "\x7fELF"
const ET_EXEC:    u16 = 2;
const ET_DYN:     u16 = 3;           // PIE / Shared Object
const PT_LOAD:    u32 = 1;

// p_flags bits (ELF spec)
const PF_X: u32 = 0x1; // Execute
const PF_W: u32 = 0x2; // Write
const PF_R: u32 = 0x4; // Read

// relocation types (R_X86_64_*)
const R_X86_64_NONE:     u32 = 0; // No-op relocation

// ── هياكل ELF64 ──────────────────────────────────────────────────────────

#[repr(C)]
struct Elf64Header {
    e_ident:     [u8; 16],
    e_type:      u16,   // ET_EXEC=2, ET_DYN=3
    e_machine:   u16,   // EM_X86_64=0x3E
    e_version:   u32,
    e_entry:     u64,   // virtual entry point (يُصحَّح بعد تطبيق relocations)
    e_phoff:     u64,   // Program Header table offset
    e_shoff:     u64,
    e_flags:     u32,
    e_ehsize:    u16,
    e_phentsize: u16,
    e_phnum:     u16,
    e_shentsize: u16,
    e_shnum:     u16,
    e_shstrndx:  u16,
}

#[repr(C)]
struct Elf64ProgramHeader {
    p_type:   u32,
    p_flags:  u32,   // PF_R=4, PF_W=2, PF_X=1
    p_offset: u64,   // offset في الملف
    p_vaddr:  u64,   // VMA (= 0-based في PIE linker.ld)
    p_paddr:  u64,   // LMA = VMA في PIE (p_paddr ≡ p_vaddr)
    p_filesz: u64,
    p_memsz:  u64,
    p_align:  u64,
}

/// مدخل relocation مع إزاحة صريحة (Rela)
/// الحجم = 24 bytes: r_offset(8) + r_info(8) + r_addend(8)
#[repr(C)]
struct Elf64Rela {
    r_offset: u64, // العنوان الافتراضي للمكان المراد تصحيحه (VMA)
    r_info:   u64, // نوع الـ relocation في bits[31:0] (R_X86_64_RELATIVE=8)
    r_addend: i64, // addend صريح (في PIE: عادةً = VMA الأصلي للرمز)
}

// ── حالة الكرنل المُحمَّل المشتركة مع main.rs ──────────────────────────────────
pub(crate) struct KernelLoadState {
    pub phys_base:        u64,
    pub size:             u64,
    pub file_size:        u64,
    pub phys_span:        u64,
    pub virt_base_stored: u64,
    pub virt_slide:       u64,
    pub seg_count:        u32,
    pub segs_phys:        [u64; 8],
    pub segs_size:        [u64; 8],
    pub segs_flags:       [u8; 8],
    pub pre_rela_sha256:  [u8; 32],
    pub file_sha256:      [u8; 32],
    pub file_crc32:       u32,
}

impl KernelLoadState {
    const fn empty() -> Self {
        Self {
            phys_base:        0,
            size:             0,
            file_size:        0,
            phys_span:        0,
            virt_base_stored: 0,
            virt_slide:       0,
            seg_count:        0,
            segs_phys:        [0u64; 8],
            segs_size:        [0u64; 8],
            segs_flags:       [0u8; 8],
            pre_rela_sha256:  [0u8; 32],
            file_sha256:      [0u8; 32],
            file_crc32:       0,
        }
    }
}

pub(crate) static LOADED_KERNEL: crate::StaticCell<KernelLoadState> =
    crate::StaticCell::new(KernelLoadState::empty());

// ── نقاط الدخول العامة ───────────────────────────────────────────────────

/// تحميل الكرنل من مسار محدد في ESP
///
/// يدعم ET_EXEC (slide يُهمَل) و ET_DYN / PIE (تُطبَّق إزاحتا الفيزيائي والافتراضي + relocations).
///
/// # Safety
/// يكتب مباشرة على العناوين الفيزيائية
pub unsafe fn load_kernel_from_path(
    st:               *mut crate::uefi_types::EfiSystemTable,
    root:             *mut EfiFileProtocol,
    boot_sv:          *mut EfiBootServices,
    path:             &str,
    kaslr_phys_slide: u64,
    kaslr_virt_slide: u64,
) -> Result<u64, &'static str> {

    // تصفير حالة الكرنل لضمان عدم تراكم قطاعات مسار فاشل سابق.
    let kstate = &mut *LOADED_KERNEL.get();
    *kstate = KernelLoadState::empty();

    // ── [1] فتح الملف ────────────────────────────────────────────────────
    let mut filename = [0u16; 128];
    let mut idx = 0usize;
    for ch in path.chars() {
        if idx >= 127 { break; }
        filename[idx] = ch as u16;
        idx += 1;
    }
    filename[idx] = 0;

    let mut file_handle: *mut EfiFileProtocol = core::ptr::null_mut();
    let status = ((*root).open)(
        root, &mut file_handle, filename.as_ptr(), EFI_FILE_MODE_READ, 0,
    );
    if status != 0 {
        return Err("Cannot open qet4.elf from ESP");
    }

    // ── [1b] حجم الملف الحقيقي عبر seek ─────────────────────────────────
    let seek_s = ((*file_handle).set_position)(file_handle, 0xFFFF_FFFF_FFFF_FFFF);
    if seek_s != 0 { return Err("qet4.elf: failed to seek to end"); }
    let mut actual_file_size: u64 = 0;
    let pos_s = ((*file_handle).get_position)(file_handle, &mut actual_file_size);
    if pos_s != 0 || actual_file_size == 0 {
        return Err("qet4.elf: cannot determine file size");
    }
    set_file_position(file_handle, 0)?;

    // ── [2] قراءة ترويسة ELF ─────────────────────────────────────────────
    let mut hdr = Elf64Header {
        e_ident: [0u8; 16],
        e_type: 0, e_machine: 0, e_version: 0,
        e_entry: 0, e_phoff: 0, e_shoff: 0, e_flags: 0,
        e_ehsize: 0, e_phentsize: 0, e_phnum: 0,
        e_shentsize: 0, e_shnum: 0, e_shstrndx: 0,
    };
    let hdr_sz = core::mem::size_of::<Elf64Header>() as u64;
    let mut rd = hdr_sz;
    read_file(file_handle, &mut rd, &mut hdr as *mut _ as *mut u8)?;
    if rd != hdr_sz { return Err("qet4.elf: truncated ELF header"); }

    // ── [3] التحقق ────────────────────────────────────────────────────────
    let magic = u32::from_le_bytes([
        hdr.e_ident[0], hdr.e_ident[1], hdr.e_ident[2], hdr.e_ident[3],
    ]);
    if magic != ELF_MAGIC { return Err("qet4.elf: invalid ELF magic"); }
    if hdr.e_machine != crate::arch::ELF_MACHINE { return Err("qet4.elf: architecture mismatch"); }

    let is_pie = match hdr.e_type {
        ET_DYN  => true,
        ET_EXEC => false,
        _       => return Err("qet4.elf: unsupported ELF type (expected ET_EXEC or ET_DYN)"),
    };

    bootloader_core::validate_elf_header_for_machine(
        crate::arch::ELF_MACHINE,
        magic, hdr.e_machine, hdr.e_type,
        hdr.e_phnum, hdr.e_phentsize, hdr.e_phoff, actual_file_size,
    )?;

    // ── [4] مسح PT_LOAD — الجولة الأولى: نعرف كم نحتاج ─────────────────
    // لـ PIE: نجمع أول p_vaddr وآخر (p_vaddr + p_memsz) لنعرف الحجم الكلي
    let ph_offset  = hdr.e_phoff;
    let ph_count   = hdr.e_phnum as usize;
    let ph_entsize = hdr.e_phentsize as usize;

    // حجز الكرنل PIE في نافذة واحدة متصلة:
    // load_base = KASLR_BASE (2MB) + kaslr_slide (محاذاة 2MB)
    // لـ ET_EXEC: نستخدم p_paddr مباشرة (العنوان مطلق في الملف)
    let kaslr_base: u64 = 0x20_0000; // 2MB — أدنى عنوان آمن (فوق BIOS IVT)

    // ── [4a] بالنسبة لـ PIE: احسب span كامل القطاعات (vaddr_min → vaddr_max) ──
    let mut vaddr_min: u64 = u64::MAX;
    let mut vaddr_max: u64 = 0;

    if is_pie {
        for i in 0..ph_count {
            let ph_pos = calc_ph_pos(ph_offset, i, ph_entsize).map_err(|e| e)?;
            set_file_position(file_handle, ph_pos)?;
            let mut ph = zero_ph();
            let mut sz = core::mem::size_of::<Elf64ProgramHeader>() as u64;
            read_file(file_handle, &mut sz, &mut ph as *mut _ as *mut u8)?;
            if ph.p_type != PT_LOAD || ph.p_memsz == 0 { continue; }
            if ph.p_vaddr < vaddr_min { vaddr_min = ph.p_vaddr; }
            let end = ph.p_vaddr.checked_add(ph.p_memsz)
                .ok_or("ELF PIE: vaddr + memsz overflow")?;
            if end > vaddr_max { vaddr_max = end; }
        }
        if vaddr_min == u64::MAX { return Err("qet4.elf: no PT_LOAD segments"); }
        // نحاذي البداية لـ 4096 والنهاية كذلك
        vaddr_min = vaddr_min & !0xFFF;
        vaddr_max = (vaddr_max + 0xFFF) & !0xFFF;
    }

    // التحقق من نطاق Virtual KASLR وضبط الإزاحة الافتراضية ضمن النافذة الآمنة
    let (eff_virt_base, eff_virt_end, eff_virt_slide) = if is_pie {
        let headroom = KERNEL_KSTACK_BASE.saturating_sub(vaddr_max);
        let max_slide = headroom & !(KASLR_ALIGN - 1);
        let slide = if max_slide == 0 {
            0
        } else if kaslr_virt_slide <= max_slide {
            kaslr_virt_slide & !(KASLR_ALIGN - 1)
        } else {
            let slots = (max_slide / KASLR_ALIGN).saturating_add(1);
            ((kaslr_virt_slide / KASLR_ALIGN) % slots) * KASLR_ALIGN
        };
        let (vb, ve) = validate_pie_virtual_window(
            vaddr_min, vaddr_max, slide, KERNEL_VIRT_BASE, KERNEL_DPM_BASE,
        )?;
        (vb, ve, slide)
    } else {
        (0u64, 0u64, 0u64)
    };

    // ── [4a-bis] حساب SHA-256 وCRC32 لكامل ملف ELF الخام على القرص ─────────
    let (file_sha256, file_crc32) = hash_elf_file(file_handle, actual_file_size)?;
    kstate.file_sha256 = file_sha256;
    kstate.file_crc32  = file_crc32;

    // ── [4b] حجز النافذة الكاملة لـ PIE بحجز واحد ───────────────────────
    // هذا يضمن أن القطاعات متصلة في الذاكرة بنفس الترتيب كما في الملف.
    // load_base = العنوان الفيزيائي الفعلي لبداية الكرنل في الذاكرة
    let load_base: u64;

    if is_pie {
        let total_size = vaddr_max - vaddr_min;
        let total_pages = (total_size + 0xFFF) / 0x1000;
        // نطلب من UEFI حجز النافذة عند (kaslr_base + phys_slide) أو أي مكان متاح
        let preferred = kaslr_base + kaslr_phys_slide;
        load_base = allocate_contiguous_window(boot_sv, preferred, total_pages)?;
        crate::serial_print("[boot] PIE: kernel window allocated at phys=0x");
        crate::serial_print_hex(load_base);
        crate::serial_print(" virt_slide=0x");
        crate::serial_print_hex(eff_virt_slide);
        crate::serial_print("\r\n");
        // [Issue-1 Fix]: تصفير كامل النافذة المحجوزة (يُزيل البايتات العشوائية في الفجوات بين القطاعات)
        // allocate_contiguous_window لا يصفّر الذاكرة، لذا نصفّرها صراحةً لضمان حدود نظيفة W^X
        unsafe {
            core::ptr::write_bytes(load_base as *mut u8, 0, total_size as usize);
        }
    } else {
        load_base = 0; // ET_EXEC: سنحجز كل قطاع منفرداً بـ p_paddr
    }

    // ── [5] تحميل القطاعات ───────────────────────────────────────────────
    let mut kernel_phys_base: u64 = 0;
    let mut first_seg = true;
    let mut kernel_mem_size: u64 = 0;

    // [Issue-1 Fix]: نجمع PT_DYNAMIC من الملف أثناء مسح PHT قبل إغلاقه
    // rela_vma/rela_sz = ما نجده في DT_RELA/DT_RELASZ داخل PT_DYNAMIC
    // phys_span = vaddr_max - vaddr_min (محسوب مسبقاً)
    let phys_span: u64 = if is_pie { vaddr_max - vaddr_min } else { 0 };

    // نقرأ PT_DYNAMIC من الملف مباشرة (قبل إغلاقه) لاستخراج DT_RELA/DT_RELASZ
    let mut dyn_rela_vma: u64 = 0;
    let mut dyn_rela_sz:  u64 = 0;

    if is_pie {
        // ثوابت Dynamic entry
        const PT_DYNAMIC:  u32 = 2;
        const DT_NULL:     i64 = 0;
        const DT_RELA:     i64 = 7;
        const DT_RELASZ:   i64 = 8;

        // ابحث عن PT_DYNAMIC في PHT
        'dyn_search: for i in 0..ph_count {
            let ph_pos = calc_ph_pos(ph_offset, i, ph_entsize).map_err(|e| e)?;
            set_file_position(file_handle, ph_pos)?;
            let mut dh = zero_ph();
            let mut sz = core::mem::size_of::<Elf64ProgramHeader>() as u64;
            read_file(file_handle, &mut sz, &mut dh as *mut _ as *mut u8)?;
            if dh.p_type != PT_DYNAMIC { continue; }

            // [Issue-1 Fix]: تحقق من حدود PT_DYNAMIC ضد حجم الملف
            let dyn_end = dh.p_offset.checked_add(dh.p_filesz)
                .ok_or("ELF PIE: PT_DYNAMIC file range overflow")?;
            if dyn_end > actual_file_size {
                return Err("ELF PIE: PT_DYNAMIC extends beyond EOF");
            }
            if dh.p_filesz % 16 != 0 {
                return Err("ELF PIE: PT_DYNAMIC size not multiple of 16");
            }

            // اقرأ كل Dynamic entry (d_tag: i64 + d_val: u64 = 16 bytes)
            let dyn_count = (dh.p_filesz / 16) as usize;
            set_file_position(file_handle, dh.p_offset)?;
            for _j in 0..dyn_count {
                let mut entry = [0u8; 16];
                let mut esz = 16u64;
                read_file(file_handle, &mut esz, entry.as_mut_ptr())?;
                let d_tag = i64::from_le_bytes([
                    entry[0], entry[1], entry[2], entry[3],
                    entry[4], entry[5], entry[6], entry[7],
                ]);
                let d_val = u64::from_le_bytes([
                    entry[8],  entry[9],  entry[10], entry[11],
                    entry[12], entry[13], entry[14], entry[15],
                ]);
                match d_tag {
                    DT_RELA   => { dyn_rela_vma = d_val; }
                    DT_RELASZ => { dyn_rela_sz  = d_val; }
                    DT_NULL   => { break; }
                    _         => {}
                }
            }
            break 'dyn_search;
        }
    }

    for i in 0..ph_count {
        let ph_pos = calc_ph_pos(ph_offset, i, ph_entsize).map_err(|e| e)?;
        set_file_position(file_handle, ph_pos)?;
        let mut ph = zero_ph();
        let mut sz = core::mem::size_of::<Elf64ProgramHeader>() as u64;
        read_file(file_handle, &mut sz, &mut ph as *mut _ as *mut u8)?;

        if ph.p_type != PT_LOAD || ph.p_memsz == 0 { continue; }

        // العنوان الفيزيائي الفعلي لهذا القطاع:
        let actual_paddr: u64 = if is_pie {
            // [Issue-1 Fix]: validate_pie_segment في bootloader-core (متاحة لبراهين Kani)
            // ترجع vaddr_offset = p_vaddr - vaddr_min، أو Err إذا كان القطاع غير صالح
            let vaddr_offset = validate_pie_segment(
                ph.p_flags, ph.p_vaddr, ph.p_offset,
                ph.p_filesz, ph.p_memsz, vaddr_min, actual_file_size,
            ).map_err(|e| e)?;
            load_base + vaddr_offset
        } else {
            // ET_EXEC: نستخدم p_paddr من الملف (عنوان مطلق)
            validate_segment(
                ph.p_type, ph.p_offset, ph.p_filesz,
                ph.p_memsz, ph.p_paddr, actual_file_size,
            ).map_err(|e| e)?;
            let pages = ceil_div_4096(ph.p_memsz).map_err(|e| e)?;
            allocate_kernel_segment_flexible(st, boot_sv, ph.p_paddr, pages)?
        };

        if first_seg {
            kernel_phys_base = actual_paddr;
            first_seg = false;
        }
        kernel_mem_size = kernel_mem_size.saturating_add(ph.p_memsz);

        // NQ[6]: تسجيل بيانات W^X
        {
            // [Issue-1 Fix]: إذا تجاوز عدد القطاعات 8 نرفض لا نكتب فوق [7] بصمت
            if kstate.seg_count as usize >= 8 {
                return Err("ELF: too many PT_LOAD segments (max 8)");
            }
            let idx = kstate.seg_count as usize;
            kstate.segs_phys[idx] = actual_paddr;
            kstate.segs_size[idx] = ph.p_memsz;
            let mut f: u8 = 0;
            if ph.p_flags & PF_R != 0 { f |= 0x01; }
            if ph.p_flags & PF_W != 0 { f |= 0x02; }
            if ph.p_flags & PF_X != 0 { f |= 0x04; }
            // [Issue-1 Fix]: W^X — رفض صريح لأي قطاع يجمع PF_W | PF_X (لا قص صامت)
            if f & 0x06 == 0x06 {
                return Err("ELF: W+X segment rejected — W^X policy violation");
            }
            kstate.segs_flags[idx] = f;
            kstate.seg_count += 1;
        }

        // نسخ بيانات الملف
        let dest = core::slice::from_raw_parts_mut(actual_paddr as *mut u8, ph.p_memsz as usize);
        if ph.p_filesz > 0 {
            set_file_position(file_handle, ph.p_offset)?;
            let mut rd_sz = ph.p_filesz;
            read_file(file_handle, &mut rd_sz, dest.as_mut_ptr())?;
        }
        // تصفير BSS
        if ph.p_memsz > ph.p_filesz {
            dest[ph.p_filesz as usize..].fill(0);
        }
    }

    ((*file_handle).close)(file_handle);

    // ── [6a] حساب SHA-256 للكرنل قبل apply_rela_relocations ─────────────
    // [Issue-1 Fix]: نحسب الهاش على RAM بعد تحميل القطاعات وقبل التوطين.
    // هذا يضمن أن SHA-256 يقيس بيانات الكرنل الثابتة (بدون إزاحة KASLR).
    // kstate.pre_rela_sha256 يُستخدم لاحقاً في check_secure_boot وmeasure_kernel_into_tpm.
    if is_pie && load_base != 0 && phys_span > 0 {
        kstate.pre_rela_sha256 = crate::req66_70::sha256_kernel(load_base, phys_span);
        let digest_snap = kstate.pre_rela_sha256;
        crate::serial_print("[boot] Pre-rela SHA-256: ");
        for b in digest_snap.iter().take(4) {
            crate::serial_print_hex(*b as u64);
        }
        crate::serial_print("...\r\n");
    } else if !is_pie && kernel_phys_base != 0 && kernel_mem_size > 0 {
        kstate.pre_rela_sha256 = crate::req66_70::sha256_kernel(kernel_phys_base, kernel_mem_size);
    }

    // ── [6b] معالجة R_X86_64_RELATIVE (PIE فقط + Virtual KASLR slide) ─────
    if is_pie && dyn_rela_vma != 0 && dyn_rela_sz != 0 {
        apply_rela_relocations(
            load_base, vaddr_min, dyn_rela_vma, dyn_rela_sz, phys_span, eff_virt_slide,
        )?;
    } else if is_pie {
        crate::serial_print("[boot] PIE: no RELA table found — skipping relocations\r\n");
    }

    // ── [7] تخزين النتائج ────────────────────────────────────────────────
    // SAFETY: single-threaded bootloader — لا data race
    kstate.phys_base        = if is_pie { load_base } else { kernel_phys_base };
    kstate.size             = kernel_mem_size;  // مجموع p_memsz لكل PT_LOAD
    kstate.file_size        = actual_file_size; // حجم ملف ELF الخام
    kstate.phys_span        = if is_pie { vaddr_max - vaddr_min } else { kernel_mem_size };
    kstate.virt_base_stored = if is_pie { eff_virt_base } else { 0 };
    kstate.virt_slide       = if is_pie { eff_virt_slide } else { 0 };

    // نقطة الدخول الفعلية بعد التوطين الافتراضي:
    let entry_point = if is_pie {
        let relocated_entry = hdr.e_entry.wrapping_add(eff_virt_slide);
        validate_pie_entry(relocated_entry, eff_virt_base, eff_virt_end)?
    } else {
        hdr.e_entry
    };

    crate::serial_print("[boot] Kernel entry_virt=0x");
    crate::serial_print_hex(entry_point);
    crate::serial_print(" load_base_phys=0x");
    crate::serial_print_hex(load_base);
    crate::serial_print(" virt_base=0x");
    crate::serial_print_hex(kstate.virt_base_stored);
    crate::serial_print("\r\n");

    Ok(entry_point)
}

// ── معالجة R_X86_64_RELATIVE ─────────────────────────────────────────────

/// تطبيق R_X86_64_RELATIVE relocations مع دعم Virtual KASLR
///
/// النواة Higher-Half PIE:
///   - `r_offset`: VMA عند الربط → `target_phys = load_base + (r_offset - vaddr_min)`
///   - `new_value = (r_addend as u64).wrapping_add(virt_slide)`
///
/// # Safety
/// يكتب على ذاكرة الكرنل المحمّلة — يجب استدعاؤها بعد نسخ كل القطاعات
unsafe fn apply_rela_relocations(
    load_base:  u64,
    vaddr_min:  u64,
    rela_vma:   u64, // من DT_RELA (VMA للجدول)
    rela_sz:    u64, // من DT_RELASZ (حجم الجدول بالبايت)
    phys_span:  u64, // vaddr_max - vaddr_min (النطاق الكلي للكرنل)
    virt_slide: u64, // إزاحة Virtual KASLR بالبايت
) -> Result<(), &'static str> {
    if rela_sz % core::mem::size_of::<Elf64Rela>() as u64 != 0 {
        return Err("ELF PIE: DT_RELASZ not multiple of Elf64Rela size");
    }
    if rela_vma < vaddr_min {
        return Err("ELF PIE: rela_vma < vaddr_min");
    }
    let rela_offset = rela_vma - vaddr_min;
    let rela_end = rela_offset.checked_add(rela_sz)
        .ok_or("ELF PIE: rela table range overflow")?;
    if rela_end > phys_span {
        return Err("ELF PIE: RELA table extends beyond kernel phys_span");
    }

    let rela_phys  = load_base.wrapping_add(rela_offset);
    let rela_count = rela_sz / core::mem::size_of::<Elf64Rela>() as u64;
    let mut applied: u64 = 0;

    crate::serial_print("[boot] PIE: applying RELA relocations (Higher-Half + Virtual KASLR)\r\n");

    for k in 0..rela_count {
        let entry_phys = rela_phys.wrapping_add(k * 24);
        let entry_off = entry_phys.wrapping_sub(load_base);
        if entry_off.saturating_add(24) > phys_span {
            return Err("ELF PIE: RELA entry out of phys_span");
        }

        let rela = &*(entry_phys as *const Elf64Rela);
        let rel_type = (rela.r_info & 0xFFFF_FFFF) as u32;
        if rel_type == R_X86_64_NONE {
            continue;
        }
        if rel_type != crate::arch::ELF_RELOC_RELATIVE {
            return Err("ELF PIE: unsupported dynamic relocation type");
        }

        // r_offset هو VMA → يجب أن يقع داخل [vaddr_min, vaddr_min+phys_span)
        if rela.r_offset < vaddr_min {
            return Err("ELF PIE: RELA r_offset below vaddr_min");
        }
        let target_offset = rela.r_offset - vaddr_min;
        if target_offset.saturating_add(8) > phys_span {
            return Err("ELF PIE: RELA target exceeds phys_span");
        }

        let target_phys = load_base.wrapping_add(target_offset);
        let new_value: u64 = (rela.r_addend as u64).wrapping_add(virt_slide);

        // SAFETY: target_phys .. target_phys+8 ⊂ [load_base, load_base+phys_span)
        (target_phys as *mut u64).write_unaligned(new_value);
        applied += 1;
    }

    crate::serial_print("[boot] PIE: RELA applied=");
    crate::serial_print_hex(applied);
    crate::serial_print(" virt_slide=0x");
    crate::serial_print_hex(virt_slide);
    crate::serial_print("\r\n");
    Ok(())
}

/// التحقق التشفيري غير المتماثل (Ed25519 RFC 8032) لملف على قرص ESP بالتدفق (8KB buffer, zero heap alloc).
pub unsafe fn verify_file_ed25519(
    root:       *mut EfiFileProtocol,
    file_path:  &str,
    sig_paths:  &[&str],
    pubkey:     &[u8; 32],
    inline_sig: Option<&[u8; 64]>,
) -> Result<(), &'static str> {
    let sig_buf: [u8; 64] = if let Some(s) = inline_sig {
        *s
    } else {
        let mut found_sig = None;
        for &sp in sig_paths {
            let mut s16 = [0u16; 128];
            for (i, ch) in sp.chars().enumerate() {
                if i >= 127 { break; }
                s16[i] = ch as u16;
            }
            let mut sf: *mut EfiFileProtocol = core::ptr::null_mut();
            if ((*root).open)(root, &mut sf, s16.as_ptr(), EFI_FILE_MODE_READ, 0) == 0 && !sf.is_null() {
                let mut raw = [0u8; 64];
                let mut sz = 64u64;
                let rs = ((*sf).read)(sf, &mut sz, raw.as_mut_ptr() as *mut core::ffi::c_void);
                ((*sf).close)(sf);
                if rs == 0 && sz == 64 {
                    found_sig = Some(raw);
                    break;
                }
            }
        }
        found_sig.ok_or("Ed25519: missing or truncated .sig file on ESP")?
    };

    let mut f16 = [0u16; 128];
    for (i, ch) in file_path.chars().enumerate() {
        if i >= 127 { break; }
        f16[i] = ch as u16;
    }
    let mut fh: *mut EfiFileProtocol = core::ptr::null_mut();
    if ((*root).open)(root, &mut fh, f16.as_ptr(), EFI_FILE_MODE_READ, 0) != 0 || fh.is_null() {
        return Err("Ed25519: cannot open signed file");
    }
    if ((*fh).set_position)(fh, 0xFFFF_FFFF_FFFF_FFFF) != 0 {
        ((*fh).close)(fh);
        return Err("Ed25519: seek failed");
    }
    let mut fsize = 0u64;
    if ((*fh).get_position)(fh, &mut fsize) != 0 || fsize == 0 {
        ((*fh).close)(fh);
        return Err("Ed25519: cannot read file size");
    }
    if set_file_position(fh, 0).is_err() {
        ((*fh).close)(fh);
        return Err("Ed25519: rewind failed");
    }

    let mut verifier = bootloader_core::ed25519::Ed25519Verifier::new(pubkey, &sig_buf);
    let mut buf = [0u8; 8192];
    let mut left = fsize;
    while left > 0 {
        let mut chunk = left.min(buf.len() as u64);
        if read_file(fh, &mut chunk, buf.as_mut_ptr()).is_err() || chunk == 0 {
            ((*fh).close)(fh);
            return Err("Ed25519: read error while streaming signed file");
        }
        verifier.update(&buf[..chunk as usize]);
        left -= chunk;
    }
    ((*fh).close)(fh);

    if verifier.verify() {
        Ok(())
    } else {
        Err("Ed25519 signature verification FAILED")
    }
}

/// حساب SHA-256 وCRC32 لكامل ملف ELF الخام على القرص بتدفق (8KB buffer)
unsafe fn hash_elf_file(
    file:      *mut EfiFileProtocol,
    file_size: u64,
) -> Result<([u8; 32], u32), &'static str> {
    set_file_position(file, 0)?;
    let mut sha = crate::req66_70::Sha256::new();
    let mut crc = crate::req66_70::Crc32::new();
    let mut buf = [0u8; 8192];
    let mut left = file_size;

    while left > 0 {
        let mut chunk = left.min(buf.len() as u64);
        read_file(file, &mut chunk, buf.as_mut_ptr())?;
        if chunk == 0 {
            return Err("ELF: unexpected EOF while hashing kernel file");
        }
        let slice = &buf[..chunk as usize];
        sha.update(slice);
        crc.update(slice);
        left -= chunk;
    }

    Ok((sha.finalize(), crc.finalize()))
}

// ── دوال مساعدة ──────────────────────────────────────────────────────────

/// إنشاء Elf64ProgramHeader فارغة (لأن Rust لا يدعم zero-init لـ structs بلا Default)
#[inline(always)]
fn zero_ph() -> Elf64ProgramHeader {
    Elf64ProgramHeader {
        p_type: 0, p_flags: 0, p_offset: 0,
        p_vaddr: 0, p_paddr: 0, p_filesz: 0, p_memsz: 0, p_align: 0,
    }
}

/// حجز نافذة ذاكرة متصلة لـ PIE kernel
///
/// يجرب AllocateAddress عند preferred، ثم AllocateAnyPages fallback
unsafe fn allocate_contiguous_window(
    boot_sv:   *mut EfiBootServices,
    preferred: u64,
    pages:     u64,
) -> Result<u64, &'static str> {
    // محاذاة preferred لـ 2MB (KASLR alignment)
    let preferred_aligned = (preferred + 0x1F_FFFF) & !0x1F_FFFFu64;

    // [1] AllocateAddress عند preferred
    let mut addr = preferred_aligned;
    let s = ((*boot_sv).allocate_pages)(
        crate::uefi_types::AllocateType::AllocateAddress,
        2, // EfiLoaderData
        pages,
        &mut addr,
    );
    if s == 0 { return Ok(addr); }

    // [2] AllocateMaxAddress — يقيّد الحجز تحت 4GB لأن build_canonical_boot_pml4
    //     تُخطط identity map لـ 0..4GB فقط؛ أي تخصيص فوق 4GB لن يُربط
    crate::serial_print("[boot] PIE: preferred address busy, using MaxAddress<4GB\r\n");
    let mut any: u64 = 0xFFFF_FFFF; // أقصى عنوان مقبول = 4GB - 1
    let s2 = ((*boot_sv).allocate_pages)(
        crate::uefi_types::AllocateType::AllocateMaxAddress,
        2,
        pages,
        &mut any,
    );
    if s2 == 0 && any != 0 { return Ok(any); }

    Err("allocate_pages: no memory for kernel PIE window below 4GB")
}

/// حجز صفحات ET_EXEC segment (AllocateAddress → AnyPages fallback)
unsafe fn allocate_kernel_segment_flexible(
    _st:     *mut crate::uefi_types::EfiSystemTable,
    boot_sv: *mut EfiBootServices,
    paddr:   u64,
    pages:   u64,
) -> Result<u64, &'static str> {
    let mut phys = paddr;
    let s = ((*boot_sv).allocate_pages)(
        crate::uefi_types::AllocateType::AllocateAddress,
        2,
        pages,
        &mut phys,
    );
    if s == 0 { return Ok(phys); }

    crate::serial_print("[boot] ET_EXEC: AllocateAddress failed, trying AnyPages\r\n");
    let mut any: u64 = 0;
    let s2 = ((*boot_sv).allocate_pages)(
        crate::uefi_types::AllocateType::AllocateAnyPages,
        2,
        pages,
        &mut any,
    );
    if s2 == 0 && any != 0 { return Ok(any); }

    Err("allocate_pages failed: no memory for kernel segment")
}

// ── EFI File I/O ──────────────────────────────────────────────────────────

unsafe fn set_file_position(file: *mut EfiFileProtocol, pos: u64) -> Result<(), &'static str> {
    if ((*file).set_position)(file, pos) != 0 {
        Err("EFI: set_position failed")
    } else { Ok(()) }
}

unsafe fn read_file(file: *mut EfiFileProtocol, size: &mut u64, buf: *mut u8) -> Result<(), &'static str> {
    if ((*file).read)(file, size, buf as *mut core::ffi::c_void) != 0 {
        Err("EFI: read failed")
    } else { Ok(()) }
}
