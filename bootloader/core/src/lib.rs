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

pub mod ed25519;

// ── ثوابت نطاق الكرنل — مستوردة من qet4_abi::layout ──────────────────────
// المصدر الوحيد للحقيقة: abi/src/layout.rs
pub use qet4_abi::layout::{
    KERNEL_AREA_START, KERNEL_AREA_END, KERNEL_VIRT_BASE, KERNEL_DPM_BASE,
};

/// بداية مكدسات النواة في النصف العلوي (PDPT_KERN[510]) — سقف آمن لإزاحة KASLR الافتراضية
pub const KERNEL_KSTACK_BASE: u64 = 0xFFFF_FFFF_8000_0000;

/// محاذاة إزاحة KASLR (2MB huge-page alignment)
pub const KASLR_ALIGN: u64 = 2 * 1024 * 1024;

/// حجم MMAP buffer (64KB)
pub const MMAP_BUFFER_SIZE: u64 = 0x1_0000;

/// الحد الأدنى لحجم EFI memory descriptor (EFI Spec 2.9)
pub const EFI_DESCRIPTOR_MIN_SIZE: u64 = 48;

/// الحد الأقصى لعدد مناطق الذاكرة في BootInfo
pub const MAX_MEMORY_REGIONS: usize = 256;

// ── [1] التحقق من ترويسة ELF ────────────────────────────────────────────────

/// التحقق من ترويسة ELF مع تحديد رقم المعمارية المتوقع (`0x3E` x86_64, `0xB7` AArch64, `0xF3` RISC-V)
pub fn validate_elf_header_for_machine(
    expected_machine: u16,
    magic:      u32,
    e_machine:  u16,
    e_type:     u16,
    ph_count:   u16,
    ph_entsize: u16,
    ph_offset:  u64,
    file_size:  u64,
) -> Result<(), &'static str> {
    if magic != 0x464C_457F {
        return Err("ELF: invalid magic (not an ELF file)");
    }

    if e_machine != expected_machine {
        return Err("ELF: machine architecture mismatch");
    }

    // يقبل ET_EXEC=2 و ET_DYN=3 (PIE)
    if e_type != 2 && e_type != 3 {
        return Err("ELF: unsupported type (expected ET_EXEC=2 or ET_DYN=3)");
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

/// التحقق من ترويسة ELF لـ x86_64 (`EM_X86_64 = 0x3E`) — للتوافق مع Kani والمثبتات السابقة
pub fn validate_elf_header(
    magic:      u32,
    e_machine:  u16,
    e_type:     u16,
    ph_count:   u16,
    ph_entsize: u16,
    ph_offset:  u64,
    file_size:  u64,
) -> Result<(), &'static str> {
    validate_elf_header_for_machine(0x003E, magic, e_machine, e_type, ph_count, ph_entsize, ph_offset, file_size)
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

    // [5] Req #51: حساب نهاية القطعة في الذاكرة (فحص overflow فقط)
    // لا نفرض حداً أعلى صارماً — البوتلودر يتحقق من التوفر الفعلي عبر
    // allocate_kernel_segment_flexible (AllocateAddress → AllocateAnyPages fallback).
    // الكرنل القابل للنقل (Relocatable) قد يُحمَّل في أي موضع فيزيائي متاح.
    let _seg_end_in_mem = p_paddr
        .checked_add(p_memsz)
        .ok_or("ELF: segment memory range overflow")?;

    Ok(())
}

// ── [3] حساب موضع Program Header ──────────────────────────────────────────

/// [Issue-1 Fix]: التحقق من صلاحية قطاع PIE (PT_LOAD في ELF ET_DYN).
///
/// هذه الفحوص مطلوبة في براهين Kani ← يجب أن تكون في bootloader-core لا في elf.rs.
///
/// # Arguments
/// - `p_flags`     : أعلام الصلاحيات (PF_R=4, PF_W=2, PF_X=1 من ELF spec)
/// - `p_vaddr`     : العنوان الافتراضي للقطاع في الملف
/// - `p_offset`    : إزاحة القطاع في الملف
/// - `p_filesz`    : حجم القطاع في الملف
/// - `p_memsz`     : حجم القطاع في الذاكرة (≥ p_filesz للـ BSS)
/// - `vaddr_min`   : أدنى عنوان افتراضي مُحسوب من جميع PT_LOAD (= KERNEL_VIRT_BASE)
/// - `file_size`   : حجم ملف ELF الكلي
///
/// # Returns
/// - `Ok(vaddr_offset)` : الإزاحة عن vaddr_min (= p_vaddr - vaddr_min) لحساب paddr
/// - `Err(&str)`        : وصف الخطأ إذا كان القطاع غير صالح
pub fn validate_pie_segment(
    p_flags:   u32,
    p_vaddr:   u64,
    p_offset:  u64,
    p_filesz:  u64,
    p_memsz:   u64,
    vaddr_min: u64,
    file_size: u64,
) -> Result<u64, &'static str> {
    // [1] filesz ≤ memsz (شرط BSS من ELF spec)
    if p_filesz > p_memsz {
        return Err("ELF PIE: filesz > memsz in segment");
    }

    // [2] p_vaddr محاذٍ لـ 4096 (شرط page-mapping صحيح)
    if p_vaddr % 4096 != 0 {
        return Err("ELF PIE: segment p_vaddr not 4KB-aligned");
    }

    // [3] p_vaddr ≥ vaddr_min (القطاع داخل النافذة المحجوزة)
    if p_vaddr < vaddr_min {
        return Err("ELF PIE: segment vaddr below vaddr_min");
    }

    // [4] لا قراءة خارج الملف: p_offset + p_filesz ≤ file_size
    if p_filesz > 0 {
        let seg_end = p_offset
            .checked_add(p_filesz)
            .ok_or("ELF PIE: segment file range overflow")?;
        if seg_end > file_size {
            return Err("ELF PIE: segment reads beyond end of file");
        }
    }

    // [5] رفض قاطع لأي قطاع W+X (W^X policy)
    // PF_W=0x2, PF_X=0x1 من ELF spec
    if (p_flags & 0x2 != 0) && (p_flags & 0x1 != 0) {
        return Err("ELF PIE: W+X segment rejected — W^X policy violation");
    }

    // [6] vaddr_offset + memsz لا يتجاوز u64 (overflow check)
    let vaddr_offset = p_vaddr - vaddr_min;
    vaddr_offset
        .checked_add(p_memsz)
        .ok_or("ELF PIE: segment vaddr+memsz overflow")?;

    Ok(vaddr_offset)
}

/// التحقق من سلامة النافذة الافتراضية للنواة بعد تطبيق إزاحة Virtual KASLR.
///
/// يضمن:
/// - `vaddr_max > vaddr_min` و`vaddr_min == kernel_virt_base`
/// - `vaddr_min >= kernel_dpm_base` (داخل النصف العلوي الكانوني)
/// - `virt_slide % KASLR_ALIGN == 0` (محاذاة 2MB)
/// - لا overflow ولا تصادم مع مكدسات النواة (`KERNEL_KSTACK_BASE`)
///
/// يُعيد `(eff_virt_base, eff_virt_end)` النهائية بعد التوطين.
pub fn validate_pie_virtual_window(
    vaddr_min:        u64,
    vaddr_max:        u64,
    virt_slide:       u64,
    kernel_virt_base: u64,
    kernel_dpm_base:  u64,
) -> Result<(u64, u64), &'static str> {
    if vaddr_max <= vaddr_min {
        return Err("ELF PIE: empty or inverted virtual range");
    }
    if vaddr_min < kernel_dpm_base {
        return Err("ELF PIE: vaddr_min below canonical upper half");
    }
    if vaddr_min != kernel_virt_base {
        return Err("ELF PIE: vaddr_min != KERNEL_VIRT_BASE");
    }
    if vaddr_max > KERNEL_KSTACK_BASE {
        return Err("ELF PIE: vaddr_max overlaps KERNEL_KSTACK_BASE");
    }
    if virt_slide % KASLR_ALIGN != 0 {
        return Err("KASLR: virtual slide not 2MB-aligned");
    }
    let eff_start = vaddr_min
        .checked_add(virt_slide)
        .ok_or("KASLR: effective virt start overflow")?;
    let eff_end = vaddr_max
        .checked_add(virt_slide)
        .ok_or("KASLR: effective virt end overflow")?;
    if eff_end > KERNEL_KSTACK_BASE {
        return Err("KASLR: virtual slide pushes kernel into KERNEL_KSTACK_BASE");
    }
    Ok((eff_start, eff_end))
}

/// التحقق من أن نقطة دخول النواة `e_entry` بعد التوطين تقع داخل [eff_virt_min, eff_virt_max).
pub fn validate_pie_entry(
    eff_entry:    u64,
    eff_virt_min: u64,
    eff_virt_max: u64,
) -> Result<u64, &'static str> {
    if eff_entry < eff_virt_min || eff_entry >= eff_virt_max {
        return Err("ELF PIE: relocated entry_point outside kernel virtual span");
    }
    Ok(eff_entry)
}

#[inline]
fn decode_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// فك سلسلة hex بطول `N*2` محرفاً إلى مصفوفة بايت ثابتة `[u8; N]`.
pub fn parse_hex_exact<const N: usize>(hex: &str, err_len: &'static str, err_digit: &'static str) -> Result<[u8; N], &'static str> {
    let bytes = hex.as_bytes();
    if bytes.len() != N * 2 {
        return Err(err_len);
    }
    let mut out = [0u8; N];
    let mut i = 0usize;
    while i < N {
        let hi = decode_hex_nibble(bytes[i * 2]).ok_or(err_digit)?;
        let lo = decode_hex_nibble(bytes[i * 2 + 1]).ok_or(err_digit)?;
        out[i] = (hi << 4) | lo;
        i += 1;
    }
    Ok(out)
}

/// تحليل سلسلة SHA-256 (64 حرف hex) إلى `[u8; 32]`.
pub fn parse_sha256_hex(hex: &str) -> Result<[u8; 32], &'static str> {
    parse_hex_exact::<32>(
        hex,
        "SHA256: expected exactly 64 hex characters",
        "SHA256: invalid hex digit",
    )
}

/// تحليل توقيع Ed25519 (128 حرف hex) إلى `[u8; 64]`.
pub fn parse_ed25519_sig_hex(hex: &str) -> Result<[u8; 64], &'static str> {
    parse_hex_exact::<64>(
        hex,
        "ED25519: expected exactly 128 hex characters",
        "ED25519: invalid hex digit",
    )
}

/// تحليل سلسلة CRC32 (حتى 8 أحرف hex، مع أو بدون `0x`) إلى `u32`.
pub fn parse_crc32_hex(hex: &str) -> Result<u32, &'static str> {
    let raw = hex.trim();
    let body = if let Some(s) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        s
    } else {
        raw
    };
    let bytes = body.as_bytes();
    if bytes.is_empty() || bytes.len() > 8 {
        return Err("CRC32: expected 1..8 hex digits");
    }
    let mut val = 0u32;
    for &b in bytes {
        let nib = decode_hex_nibble(b).ok_or("CRC32: invalid hex digit")?;
        val = (val << 4) | (nib as u32);
    }
    Ok(val)
}

/// مقارنة ثابتة الزمن (constant-time) لمصادقة بصمتَي SHA-256.
#[inline]
pub fn ct_eq_32(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    let mut i = 0usize;
    while i < 32 {
        diff |= a[i] ^ b[i];
        i += 1;
    }
    diff == 0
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
        // Req #51: الحد الأعلى لم يعد قيداً صارماً — البوتلودر يتحقق من التوفر الفعلي
        // الفحص الوحيد المتبقي هو overflow لـ p_paddr + p_memsz
        // p_paddr=0x1F00_0000 (31MB) + p_memsz=0x0200_0000 (2MB) = 33MB — يجب أن ينجح الآن
        assert!(validate_segment(
            1, 0, 0x1000, 0x0200_0000, 0x1F00_0000, 0x1F00_0000
        ).is_ok());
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

    #[test]
    fn test_virtual_kaslr_window_valid() {
        let vmin = KERNEL_VIRT_BASE;
        let vmax = vmin + 0x0240_0000;
        let slide = 64 * KASLR_ALIGN;
        let (s, e) = validate_pie_virtual_window(
            vmin, vmax, slide, KERNEL_VIRT_BASE, KERNEL_DPM_BASE,
        ).unwrap();
        assert_eq!(s, vmin + slide);
        assert_eq!(e, vmax + slide);
    }

    #[test]
    fn test_virtual_kaslr_rejects_unaligned_and_kstack_overlap() {
        let vmin = KERNEL_VIRT_BASE;
        let vmax = vmin + 0x0240_0000;
        assert!(validate_pie_virtual_window(
            vmin, vmax, 0x1000, KERNEL_VIRT_BASE, KERNEL_DPM_BASE,
        ).is_err());
        let huge_slide = KERNEL_KSTACK_BASE - vmin;
        assert!(validate_pie_virtual_window(
            vmin, vmax, huge_slide, KERNEL_VIRT_BASE, KERNEL_DPM_BASE,
        ).is_err());
    }

    #[test]
    fn test_pie_entry_bounds() {
        let s = KERNEL_VIRT_BASE + KASLR_ALIGN;
        let e = s + 0x10_0000;
        assert_eq!(validate_pie_entry(s + 0x1234, s, e).unwrap(), s + 0x1234);
        assert!(validate_pie_entry(s - 1, s, e).is_err());
        assert!(validate_pie_entry(e, s, e).is_err());
    }

    #[test]
    fn test_parse_sha256_and_crc32_and_ct_eq() {
        let hex = "0123456789abcdefABCDEF012345678900112233445566778899aabbccddeeff";
        let d = parse_sha256_hex(hex).unwrap();
        assert_eq!(d[0], 0x01);
        assert_eq!(d[15], 0x89);
        assert_eq!(d[31], 0xff);
        assert!(ct_eq_32(&d, &d));
        let mut other = d;
        other[31] ^= 1;
        assert!(!ct_eq_32(&d, &other));
        assert!(parse_sha256_hex("deadbeef").is_err());
        assert_eq!(parse_crc32_hex("0xdeadBEEF").unwrap(), 0xDEAD_BEEF);
        assert_eq!(parse_crc32_hex("1a2b").unwrap(), 0x1A2B);
        assert!(parse_crc32_hex("zzzz").is_err());
    }

    #[test]
    fn test_multi_arch_elf_validation() {
        // AArch64 (0x00B7) & RISC-V (0x00F3) & x86_64 (0x003E)
        assert!(validate_elf_header_for_machine(0x00B7, 0x464C_457F, 0x00B7, 3, 2, 56, 64, 4096).is_ok());
        assert!(validate_elf_header_for_machine(0x00F3, 0x464C_457F, 0x00F3, 3, 2, 56, 64, 4096).is_ok());
        assert!(validate_elf_header_for_machine(0x00B7, 0x464C_457F, 0x003E, 3, 2, 56, 64, 4096).is_err());
    }

    #[test]
    fn test_ed25519_rfc8032_vectors_and_tamper_rejection() {
        use ed25519::{Ed25519Verifier, ed25519_verify};

        // RFC 8032 §7.1 TEST 1 (empty message)
        let pk1 = parse_sha256_hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a").unwrap();
        let sig1 = parse_ed25519_sig_hex(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155\
             5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        ).unwrap();
        assert!(ed25519_verify(&pk1, b"", &sig1));
        assert!(!ed25519_verify(&pk1, b"x", &sig1)); // tampered message

        // RFC 8032 §7.1 TEST 2 (1-byte message 0x72)
        let pk2 = parse_sha256_hex("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c").unwrap();
        let sig2 = parse_ed25519_sig_hex(
            "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da\
             085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"
        ).unwrap();
        assert!(ed25519_verify(&pk2, &[0x72], &sig2));

        // RFC 8032 §7.1 TEST 3 (2-byte message 0xaf 0x82, streamed byte-by-byte)
        let pk3 = parse_sha256_hex("fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025").unwrap();
        let sig3 = parse_ed25519_sig_hex(
            "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac\
             18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a"
        ).unwrap();
        let mut verifier = Ed25519Verifier::new(&pk3, &sig3);
        verifier.update(&[0xaf]);
        verifier.update(&[0x82]);
        assert!(verifier.verify());

        // Flip 1 bit in signature → must reject
        let mut bad_sig = sig3;
        bad_sig[63] ^= 0x01;
        assert!(!ed25519_verify(&pk3, &[0xaf, 0x82], &bad_sig));
    }
}
