// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// bootloader/core/src/lib.rs
//
// 🔒 bootloader-core: مكتبة مشتركة بين البوتلودر وإثباتات Kani
//
// القاعدة الذهبية: كل دالة هنا هي pure function تُرجع Result<T, &'static str>
// — لا unsafe، لا UEFI calls، لا I/O
// — تستخدم checked_* لكل حسابات قد تفيض
// — إذا وافقت → شروط السلامة محققة رياضياً
// — إذا رفضت → المدخل تالف، البوتلودر يتوقف بأمان
//
// يستخدم هذا الكود كلٌّ من:
//   bootloader/src/elf.rs   → يستدعي validate_elf_header, validate_segment, calc_ph_pos
//   bootloader/src/gop.rs   → يستدعي validate_framebuffer
//   bootloader/src/mmap.rs  → يستدعي validate_mmap_descriptor
//   bootloader/proofs/src/  → Kani harnesses تثبت هذه الدوال مباشرةً

// no_std في UEFI وKani — std عند تشغيل #[test] على الـ host
#![cfg_attr(not(test), no_std)]

// ── ثوابت نطاق الكرنل — مستوردة من qet4_abi::layout ──────────────────────
// المصدر الوحيد للحقيقة: abi/src/layout.rs
pub use qet4_abi::layout::{KERNEL_AREA_START, KERNEL_AREA_END, PAGE_SIZE as PAGE_SIZE_U64};

/// حجم MMAP buffer (64KB)
pub const MMAP_BUFFER_SIZE: u64 = 0x1_0000;

/// الحد الأدنى لحجم EFI memory descriptor (EFI Spec 2.9)
pub const EFI_DESCRIPTOR_MIN_SIZE: u64 = 48;

/// الحد الأقصى لعدد مناطق الذاكرة في BootInfo
pub const MAX_MEMORY_REGIONS: usize = 256;

// ── [1] التحقق من ترويسة ELF ────────────────────────────────────────────────

/// التحقق من أن ترويسة ELF صالحة وآمنة قبل معالجتها
///
/// # Arguments
/// - `magic`      : أول 4 bytes من الملف (يجب = 0x7F ELF)
/// - `e_machine`  : معمارية الملف (يجب = 0x3E لـ x86_64)
/// - `e_type`     : نوع الملف (يجب = 2 لـ ET_EXEC)
/// - `ph_count`   : عدد Program Headers
/// - `ph_entsize` : حجم كل Program Header entry (بالبايت)
/// - `ph_offset`  : offset جدول PH من بداية الملف
/// - `file_size`  : الحجم الكلي للملف
///
/// # Returns
/// - `Ok(())` إذا كانت الترويسة صالحة تماماً
/// - `Err(&str)` مع وصف الخلل إذا كان الملف تالفاً
pub fn validate_elf_header(
    magic:      u32,
    e_machine:  u16,
    e_type:     u16,
    ph_count:   u16,
    ph_entsize: u16,
    ph_offset:  u64,
    file_size:  u64,
) -> Result<(), &'static str> {
    // [1] فحص ELF Magic
    if magic != 0x464C_457F {
        return Err("ELF: invalid magic (not an ELF file)");
    }

    // [2] فحص المعمارية
    if e_machine != 0x003E {
        return Err("ELF: not x86_64 architecture");
    }

    // [3] فحص نوع الملف
    if e_type != 2 {
        return Err("ELF: not an executable (ET_EXEC)");
    }

    // [4] يجب أن يكون هناك على الأقل Program Header واحد
    if ph_count == 0 {
        return Err("ELF: no program headers");
    }

    // [5] حجم Program Header يجب ≥ الحجم القياسي (56 bytes لـ ELF64)
    if ph_entsize < 56 {
        return Err("ELF: program header entry size too small");
    }

    // [6] التحقق من أن جدول Program Headers بالكامل يقع داخل الملف
    // ph_offset + (ph_count * ph_entsize) <= file_size
    let ph_count_u64 = ph_count as u64;
    let ph_entsize_u64 = ph_entsize as u64;

    let ph_table_size = ph_count_u64
        .checked_mul(ph_entsize_u64)
        .ok_or("ELF: program header table size overflow")?;

    let ph_table_end = ph_offset
        .checked_add(ph_table_size)
        .ok_or("ELF: program header table end overflow")?;

    if ph_table_end > file_size {
        return Err("ELF: program header table extends beyond file");
    }

    Ok(())
}

// ── [2] التحقق من قطاع ELF ────────────────────────────────────────────────

/// التحقق من أن قطاع ELF PT_LOAD آمن قبل نسخه إلى الذاكرة
///
/// # Arguments
/// - `p_type`   : نوع القطاع (1 = PT_LOAD)
/// - `p_offset` : offset القطاع من بداية الملف
/// - `p_filesz` : حجم القطاع في الملف
/// - `p_memsz`  : حجم القطاع في الذاكرة (≥ p_filesz)
/// - `p_paddr`  : العنوان الفيزيائي لنسخ القطاع
/// - `file_size`: حجم الملف الكلي
///
/// # Returns
/// - `Ok(())` إذا كان القطاع صالحاً
/// - `Err(&str)` مع وصف إذا كان سيتسبب بتجاوز حدود
pub fn validate_segment(
    p_type:    u32,
    p_offset:  u64,
    p_filesz:  u64,
    p_memsz:   u64,
    p_paddr:   u64,
    file_size: u64,
) -> Result<(), &'static str> {
    // فقط PT_LOAD يهمنا
    if p_type != 1 {
        return Ok(());  // تجاهل القطعات الأخرى بأمان
    }

    // قطعة فارغة — آمنة
    if p_memsz == 0 {
        return Ok(());
    }

    // [1] filesz ≤ memsz (شرط BSS من spec)
    if p_filesz > p_memsz {
        return Err("ELF: filesz > memsz (invalid BSS)");
    }

    // [2] لا قراءة خارج الملف: p_offset + p_filesz ≤ file_size
    if p_filesz > 0 {
        let seg_end_in_file = p_offset
            .checked_add(p_filesz)
            .ok_or("ELF: segment file range overflow")?;

        if seg_end_in_file > file_size {
            return Err("ELF: segment reads beyond end of file");
        }
    }

    // [3] العنوان الفيزيائي داخل نطاق الكرنل [1MB, 4MB)
    if p_paddr < KERNEL_AREA_START {
        return Err("ELF: segment physical address below 1MB");
    }

    // [4] محاذاة العنوان الفيزيائي لحدود الصفحة (4096)
    // AllocateAddress وحساب عدد الصفحات يفترضان محاذاة كاملة
    if p_paddr % 4096 != 0 {
        return Err("ELF: segment physical address not 4096-byte page aligned");
    }

    // [5] لا كتابة خارج نطاق الكرنل: p_paddr + p_memsz ≤ 4MB
    let seg_end_in_mem = p_paddr
        .checked_add(p_memsz)
        .ok_or("ELF: segment memory range overflow")?;

    if seg_end_in_mem > KERNEL_AREA_END {
        return Err("ELF: segment writes beyond kernel area (32MB)");
    }

    Ok(())
}

// ── [3] حساب موضع Program Header ──────────────────────────────────────────

/// حساب offset القطاع i في جدول Program Headers
///
/// # Returns
/// - `Ok(offset)` العنوان الصحيح
/// - `Err` إذا كان الحساب سيُسبب overflow
pub fn calc_ph_pos(
    ph_offset:  u64,
    index:      usize,
    ph_entsize: usize,
) -> Result<u64, &'static str> {
    let index_u64 = index as u64;
    let entsize_u64 = ph_entsize as u64;

    let table_offset = index_u64
        .checked_mul(entsize_u64)
        .ok_or("ELF: program header index*size overflow")?;

    ph_offset
        .checked_add(table_offset)
        .ok_or("ELF: program header position overflow")
}

// ── [4] حساب عدد الصفحات ─────────────────────────────────────────────────

/// حساب عدد صفحات 4KB اللازمة لحجم معيّن (ceiling division)
///
/// `pages = ceil(size / 4096) = (size + 4095) / 4096`
///
/// # Returns
/// - `Ok(pages)` عدد الصفحات
/// - `Err` إذا كان الحساب سيُسبب overflow
pub fn ceil_div_4096(size: u64) -> Result<u64, &'static str> {
    size.checked_add(0xFFF)
        .ok_or("ELF: page count calculation overflow")
        .map(|v| v / 0x1000)
}

// ── [5] التحقق من Framebuffer ─────────────────────────────────────────────

/// التحقق من أن معلومات الـ Framebuffer صالحة وآمنة
///
/// # Arguments
/// - `phys_base`: العنوان الفيزيائي للـ Framebuffer
/// - `pitch`    : عدد bytes لكل صف
/// - `width`    : عرض الشاشة بالـ pixels
/// - `height`   : ارتفاع الشاشة بالـ pixels
///
/// # Returns
/// - `Ok(())` إذا كان الـ Framebuffer صالحاً ولا يتداخل مع الكرنل
/// - `Err` إذا كان فارغاً أو غير محاذٍ أو يتداخل مع ذاكرة الكرنل
pub fn validate_framebuffer(
    phys_base: u64,
    pitch:     u32,
    width:     u32,
    height:    u32,
) -> Result<(), &'static str> {
    // [1] العنوان يجب أن يكون غير صفر
    if phys_base == 0 {
        return Err("GOP: framebuffer base is null");
    }

    // [2] يجب أن يكون محاذياً لـ 4096 (صفحة)
    if phys_base % 4096 != 0 {
        return Err("GOP: framebuffer base not page-aligned");
    }

    // [3] الأبعاد يجب أن تكون غير صفرية
    if width == 0 || height == 0 || pitch == 0 {
        return Err("GOP: framebuffer dimensions are zero");
    }

    // [4] حساب حجم الـ Framebuffer الكلي (لا overflow)
    let pitch_u64 = pitch as u64;
    let height_u64 = height as u64;

    let fb_size = pitch_u64
        .checked_mul(height_u64)
        .ok_or("GOP: framebuffer size overflow")?;

    // [5] pitch يجب أن يغطي على الأقل عرض البيكسلات (width * 4 bytes)
    // UEFI GOP يستخدم 32 bits لكل pixel دائماً
    let min_pitch = (width as u64)
        .checked_mul(4)
        .ok_or("GOP: width * 4 overflow")?;
    if (pitch as u64) < min_pitch {
        return Err("GOP: pitch is smaller than width * 4 bytes");
    }

    // [6] التحقق من نهاية الـ Framebuffer (لا overflow)
    let fb_end = phys_base
        .checked_add(fb_size)
        .ok_or("GOP: framebuffer end address overflow")?;

    // [7] لا تداخل مع نطاق الكرنل [KERNEL_START, KERNEL_END)
    let overlaps_kernel = !(fb_end <= KERNEL_AREA_START || phys_base >= KERNEL_AREA_END);
    if overlaps_kernel {
        return Err("GOP: framebuffer overlaps kernel memory region");
    }

    Ok(())
}

// ── [6] التحقق من واصف خريطة الذاكرة ─────────────────────────────────────

/// التحقق من أن واصف EFI Memory Map صالح قبل قراءته
///
/// # Arguments
/// - `descriptor_size`: حجم كل واصف بالبايت (من UEFI firmware)
/// - `offset`         : الـ offset الحالي داخل MMAP buffer
/// - `buffer_size`    : الحجم الكلي لـ MMAP buffer
///
/// # Returns
/// - `Ok(())` إذا كانت القراءة ستقع داخل الـ buffer
/// - `Err` إذا كانت ستتجاوز الحدود
pub fn validate_mmap_descriptor(
    descriptor_size: u64,
    offset:          u64,
    buffer_size:     u64,
) -> Result<(), &'static str> {
    // [1] حجم الواصف يجب ≥ 48 bytes (EFI spec minimum)
    if descriptor_size < EFI_DESCRIPTOR_MIN_SIZE {
        return Err("MMAP: descriptor size below EFI minimum (48 bytes)");
    }

    // [2] لا تجاوز: offset + descriptor_size ≤ buffer_size
    let end = offset
        .checked_add(descriptor_size)
        .ok_or("MMAP: descriptor offset overflow")?;

    if end > buffer_size {
        return Err("MMAP: descriptor read beyond buffer bounds");
    }

    Ok(())
}

/// حساب حجم منطقة ذاكرة EFI بالبايت من عدد الصفحات
///
/// # Returns
/// - `Ok(bytes)` حجم المنطقة
/// - `Err` إذا تجاوز u64
pub fn calc_region_bytes(number_of_pages: u64) -> Result<u64, &'static str> {
    number_of_pages
        .checked_mul(0x1000)
        .ok_or("MMAP: region size overflow (pages * 4096)")
}

// ── اختبارات وحدوية (تعمل على الـ host بدون UEFI) ─────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_valid_elf_header() {
        assert!(validate_elf_header(
            0x464C_457F, 0x003E, 2, 1, 56, 64, 1024
        ).is_ok());
    }

    #[test]
    fn test_invalid_magic() {
        assert!(validate_elf_header(
            0xDEAD_BEEF, 0x003E, 2, 1, 56, 64, 1024
        ).is_err());
    }

    #[test]
    fn test_valid_segment() {
        assert!(validate_segment(
            1, 0x1000, 0x5000, 0x6000, 0x100000, 0x10000
        ).is_ok());
    }

    #[test]
    fn test_segment_beyond_file() {
        // p_offset=0x9000 + p_filesz=0x2000 = 0xB000 > file_size=0xA000
        assert!(validate_segment(
            1, 0x9000, 0x2000, 0x2000, 0x100000, 0xA000
        ).is_err());
    }

    #[test]
    fn test_segment_beyond_kernel_area() {
        // p_paddr=0x1F00_0000 (31MB) + p_memsz=0x200_0000 (2MB) = 33MB > KERNEL_AREA_END (32MB)
        // كان: 0x300000 + 0x200000 = 5MB > 4MB — لكن 5MB الآن ضمن النطاق بعد رفع الحد لـ 32MB
        assert!(validate_segment(
            1, 0, 0x1000, 0x0200_0000, 0x1F00_0000, 0x1F00_0000
        ).is_err());
    }

    #[test]
    fn test_valid_framebuffer() {
        // FB عند 0x8000_0000، بعيد عن الكرنل
        assert!(validate_framebuffer(0x8000_0000, 4096, 1024, 768).is_ok());
    }

    #[test]
    fn test_framebuffer_overlaps_kernel() {
        // FB عند 0x100000 يتداخل مع الكرنل
        assert!(validate_framebuffer(0x100000, 4096, 1024, 768).is_err());
    }

    #[test]
    fn test_valid_mmap_descriptor() {
        assert!(validate_mmap_descriptor(48, 0, 65536).is_ok());
        assert!(validate_mmap_descriptor(64, 64, 65536).is_ok());
    }

    #[test]
    fn test_mmap_descriptor_beyond_buffer() {
        assert!(validate_mmap_descriptor(48, 65520, 65536).is_err());
    }

    #[test]
    fn test_ceil_div_4096() {
        assert_eq!(ceil_div_4096(0x1000).unwrap(), 1);
        assert_eq!(ceil_div_4096(0x1001).unwrap(), 2);
        assert_eq!(ceil_div_4096(0).unwrap(), 0);
    }

    #[test]
    fn test_segment_rejects_unaligned_paddr() {
        // عنوان غير محاذٍ لـ 4096
        assert!(validate_segment(
            1, 0, 0x1000, 0x1000, 0x100001, 0x1000000
        ).is_err());
        assert!(validate_segment(
            1, 0, 0x1000, 0x1000, 0x101000 + 1, 0x1000000
        ).is_err());
    }

    #[test]
    fn test_segment_accepts_aligned_paddr() {
        // عنوان محاذٍ لـ 4096 بالضبط
        assert!(validate_segment(
            1, 0, 0x1000, 0x1000, 0x100000, 0x1000000
        ).is_ok());
    }

    #[test]
    fn test_framebuffer_rejects_small_pitch() {
        // pitch = 1024 < width * 4 = 1024 * 4 = 4096
        assert!(validate_framebuffer(0x8000_0000, 1024, 1024, 768).is_err());
    }

    #[test]
    fn test_framebuffer_accepts_correct_pitch() {
        // pitch = 4096 = width * 4 بالضبط
        assert!(validate_framebuffer(0x8000_0000, 4096, 1024, 768).is_ok());
    }
}
