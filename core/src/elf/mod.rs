// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # محمل ELF64 — قراءة ملفات البرامج المجمعة
///
/// يقرأ رأس ELF64 ورؤوس البرنامج (Program Headers)
/// ويستخرج القطع القابلة للتحميل (PT_LOAD segments)
///
/// ## الحد الأدنى المطلوب:
/// - ELF64 (class=2, data=little-endian)
/// - x86_64 (machine=0x3E)
/// - قطعة واحدة على الأقل من نوع PT_LOAD

/// السحر: 0x7F 'E' 'L' 'F'
const ELF_MAGIC: [u8; 4] = [0x7F, b'E', b'L', b'F'];

/// نوع القطعة: قابلة للتحميل في الذاكرة
const PT_LOAD: u32 = 1;

/// أعلام القطعة
const PF_X: u32 = 1; // قابلة للتنفيذ
const PF_W: u32 = 2; // قابلة للكتابة
const PF_R: u32 = 4; // قابلة للقراءة

/// رأس ELF64
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Elf64Header {
    pub e_ident: [u8; 16],      // السحر + class + data + version + OS/ABI
    pub e_type: u16,             // نوع الملف (ET_EXEC=2)
    pub e_machine: u16,          // نوع المعالج (EM_X86_64=0x3E)
    pub e_version: u32,
    pub e_entry: u64,            // 🔴 نقطة الدخول — أهم حقل!
    pub e_phoff: u64,            // إزاحة رؤوس البرنامج
    pub e_shoff: u64,            // إزاحة رؤوس الأقسام
    pub e_flags: u32,
    pub e_ehsize: u16,
    pub e_phentsize: u16,        // حجم كل رأس برنامج
    pub e_phnum: u16,            // 🔴 عدد رؤوس البرنامج
    pub e_shentsize: u16,
    pub e_shnum: u16,
    pub e_shstrndx: u16,
}

/// رأس قطعة البرنامج (Program Header)
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Elf64Phdr {
    pub p_type: u32,     // نوع القطعة (PT_LOAD=1)
    pub p_flags: u32,    // أعلام (PF_R | PF_W | PF_X)
    pub p_offset: u64,   // إزاحة القطعة في الملف
    pub p_vaddr: u64,    // 🔴 العنوان الافتراضي المطلوب
    pub p_paddr: u64,    // العنوان الفيزيائي (نتجاهله)
    pub p_filesz: u64,   // 🔴 حجم البيانات في الملف
    pub p_memsz: u64,    // 🔴 حجم القطعة في الذاكرة (≥ filesz)
    pub p_align: u64,    // محاذاة
}

/// قطعة محملة — النتيجة النهائية
#[derive(Debug, Clone, Copy)]
pub struct LoadSegment {
    pub vaddr: u64,       // أين تُربط في الذاكرة الافتراضية
    pub file_offset: u64, // أين البيانات في ملف ELF
    pub file_size: u64,   // كم بايت ننسخ من الملف
    pub mem_size: u64,    // كم بايت نخصص (الباقي أصفار — BSS)
    pub writable: bool,   // قابلة للكتابة؟
    pub executable: bool, // قابلة للتنفيذ؟
}

/// نتيجة تحليل ملف ELF
pub struct ElfInfo {
    pub entry_point: u64,               // نقطة الدخول
    pub segments: [LoadSegment; 8],      // القطع القابلة للتحميل
    pub segment_count: usize,           // عدد القطع الفعلي
}

/// تحليل ملف ELF64 من بايتات خام
///
/// ## معاملات الأمان:
/// - `valid_start`: بداية النطاق المسموح لـ vaddr (مثل USER_CODE_BASE)
/// - `valid_end`: نهاية النطاق المسموح لـ vaddr (مثل USER_SPACE_END)
///
/// ## الفحوصات الأمنية (10 فحوصات):
/// 1. read_unaligned لمنع alignment UB
/// 2. e_phentsize == sizeof(Elf64Phdr)
/// 3. ph_off + ph_count * ph_size overflow check
/// 4. p_filesz ≤ p_memsz
/// 5. offset + filesz داخل حدود الملف
/// 6. vaddr داخل النطاق المسموح
/// 7. vaddr + memsz لا يفيض ولا يتجاوز النطاق
/// 8. memsz ≤ 16MB (حد لمنع استهلاك كل الإطارات)
///
/// ⚠️ فحوصات vaddr تُطبق **فقط** بعد `p_type == PT_LOAD`
/// لأن GNU_STACK (نوع 0x6474e551) له vaddr=0 وهو طبيعي
pub fn parse_elf64(
    data: &[u8],
    valid_start: u64,
    valid_end: u64,
) -> Result<ElfInfo, &'static str> {
    if data.len() < 64 {
        return Err("ELF: file too small");
    }

    // التحقق من السحر
    if data[0..4] != ELF_MAGIC {
        return Err("ELF: bad magic");
    }

    // التحقق من class=64bit و data=little-endian
    if data[4] != 2 { return Err("ELF: not 64-bit"); }
    if data[5] != 1 { return Err("ELF: not little-endian"); }

    // 🔴 أمان: قراءة الرأس بـ read_unaligned (data قد تكون غير محاذاة)
    let hdr: Elf64Header = unsafe {
        core::ptr::read_unaligned(data.as_ptr() as *const Elf64Header)
    };

    if hdr.e_machine != crate::arch::ELF_MACHINE {
        return Err("ELF: wrong architecture");
    }

    // 🔴 أمان: فحص حجم Program Header
    if hdr.e_phentsize as usize != core::mem::size_of::<Elf64Phdr>() {
        return Err("ELF: unexpected phentsize");
    }

    let ph_off = hdr.e_phoff as usize;
    let ph_size = hdr.e_phentsize as usize;
    let ph_count = hdr.e_phnum as usize;

    if ph_count == 0 {
        return Err("ELF: no program headers");
    }

    // 🔴 أمان: فحص أن كل program headers داخل الملف
    let ph_table_end = ph_off.checked_add(ph_count.checked_mul(ph_size)
        .ok_or("ELF: ph_count*ph_size overflow")?)
        .ok_or("ELF: ph_off+table overflow")?;
    if ph_table_end > data.len() {
        return Err("ELF: program headers out of file bounds");
    }

    let mut info = ElfInfo {
        entry_point: hdr.e_entry,
        segments: [LoadSegment {
            vaddr: 0, file_offset: 0, file_size: 0,
            mem_size: 0, writable: false, executable: false,
        }; 8],
        segment_count: 0,
    };

    // الحد الأقصى لحجم قطعة واحدة (16MB)
    const MAX_SEGMENT_SIZE: u64 = 16 * 1024 * 1024;

    // قراءة رؤوس البرنامج
    for i in 0..ph_count {
        let offset = ph_off + i * ph_size;
        // الحدود مفحوصة أعلاه (ph_table_end ≤ data.len)

        // 🔴 أمان: قراءة بـ read_unaligned
        let phdr: Elf64Phdr = unsafe {
            core::ptr::read_unaligned(data.as_ptr().add(offset) as *const Elf64Phdr)
        };

        // ⚠️ تخطي كل شيء غير PT_LOAD أولاً!
        // GNU_STACK (نوع 0x6474e551) له vaddr=0 — طبيعي
        if phdr.p_type != PT_LOAD { continue; }

        // ── كل الفحوصات التالية تُطبّق فقط على PT_LOAD ──

        if info.segment_count >= 8 {
            return Err("ELF: too many LOAD segments");
        }

        // 🔴 أمان: filesz ≤ memsz
        if phdr.p_filesz > phdr.p_memsz {
            return Err("ELF: filesz > memsz");
        }

        // 🔴 أمان: offset + filesz داخل الملف
        let file_end = phdr.p_offset.checked_add(phdr.p_filesz)
            .ok_or("ELF: offset+filesz overflow")?;
        if file_end > data.len() as u64 {
            return Err("ELF: segment data out of file bounds");
        }

        // 🔴 أمان: vaddr داخل النطاق المسموح
        if phdr.p_vaddr < valid_start || phdr.p_vaddr >= valid_end {
            return Err("ELF: vaddr outside user space");
        }

        // 🔴 أمان: vaddr + memsz لا يفيض ولا يتجاوز النطاق
        let seg_end = phdr.p_vaddr.checked_add(phdr.p_memsz)
            .ok_or("ELF: vaddr+memsz overflow")?;
        if seg_end > valid_end {
            return Err("ELF: segment exceeds user space");
        }

        // 🔴 أمان: حد على memsz (يمنع استهلاك كل إطارات PMM)
        if phdr.p_memsz > MAX_SEGMENT_SIZE {
            return Err("ELF: segment too large");
        }

        info.segments[info.segment_count] = LoadSegment {
            vaddr: phdr.p_vaddr,
            file_offset: phdr.p_offset,
            file_size: phdr.p_filesz,
            mem_size: phdr.p_memsz,
            writable: phdr.p_flags & PF_W != 0,
            executable: phdr.p_flags & PF_X != 0,
        };
        info.segment_count += 1;
    }

    if info.segment_count == 0 {
        return Err("ELF: no LOAD segments");
    }

    // P132-fix: التحقق من نقطة الدخول e_entry:
    // 1. يجب أن تقع داخل [valid_start, valid_end) كسائر مقاطع المستخدم.
    //    عنوان غير كانوني (مثلاً ≥ 0x8000_0000_0000_0000) يُطلق #GP(0) في Ring 0 عند sysretq.
    // 2. يجب أن تقع داخل أحد مقاطع PT_LOAD القابلة للتنفيذ (executable=true).
    if info.entry_point < valid_start || info.entry_point >= valid_end {
        return Err("ELF: e_entry outside user space");
    }
    let entry_in_exec_segment = {
        let ep = info.entry_point;
        let mut found = false;
        for seg in &info.segments[..info.segment_count] {
            if seg.executable
                && ep >= seg.vaddr
                && ep < seg.vaddr.saturating_add(seg.mem_size)
            {
                found = true;
                break;
            }
        }
        found
    };
    if !entry_in_exec_segment {
        return Err("ELF: e_entry not inside any executable PT_LOAD segment");
    }

    Ok(info)
}
