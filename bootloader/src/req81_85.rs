// bootloader/src/req81_85.rs
// Req #81-#85: Watchdog, NVRAM, RAMDisk, SecureBoot, Arabic UI
// UEFI 2.10 Specification — Qet4 Microkernel Bootloader

use crate::uefi_types::*;

// ══════════════════════════════════════════════════════════════════════════════
// Req #81: UEFI Hardware Watchdog Timer Protection
// UEFI Spec 2.10 §7.5.1 — EFI_BOOT_SERVICES.SetWatchdogTimer
// ══════════════════════════════════════════════════════════════════════════════

/// تسليح حارس الجمود العتادي (5 دقائق = 300 ثانية)
///
/// يجب استدعاؤها في أول boot_main لحماية السيرفرات من التجمد الميت.
///
/// # Safety
/// يتطلب Boot Services نشطة
pub unsafe fn watchdog_arm(boot_sv: *mut EfiBootServices) {
    let s = ((*boot_sv).set_watchdog_timer)(
        300,            // 5 دقائق
        0x0000,         // رمز خطأ الإقلاع القياسي
        0,              // لا بيانات إضافية
        core::ptr::null(),
    );
    if s == EFI_SUCCESS {
        crate::early_log("[wdt] Watchdog armed: 300s\r\n");
    } else {
        // بعض الفيرميرات لا تدعم Watchdog — ليس خطأً فادحاً
        crate::early_log("[wdt] Watchdog not supported (ignored)\r\n");
    }
}

/// إلغاء تسليح حارس الجمود (timeout=0) قبل ExitBootServices
///
/// يجب استدعاؤها مباشرة قبل exit_boot_services لمنع إعادة تشغيل النواة.
///
/// # Safety
/// يتطلب Boot Services نشطة
pub unsafe fn watchdog_disarm(boot_sv: *mut EfiBootServices) {
    ((*boot_sv).set_watchdog_timer)(0, 0x0000, 0, core::ptr::null());
    crate::early_log("[wdt] Watchdog disarmed\r\n");
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #82: NVRAM BootOrder & BootNext Manager
// UEFI Spec 2.10 §3.3 — Boot Manager Variables
// ══════════════════════════════════════════════════════════════════════════════

/// تحويل سلسلة ASCII إلى UTF-16 على المكدس (buffer 64 u16)
#[inline]
fn ascii_to_utf16(s: &str, buf: &mut [u16; 64]) -> usize {
    let mut i = 0usize;
    for ch in s.chars() {
        if i >= 63 { break; }
        buf[i] = ch as u16;
        i += 1;
    }
    buf[i] = 0;
    i
}

/// قراءة متغير NVRAM عام
///
/// يُرجع عدد البايتات المقروءة (0 عند الفشل أو عدم الوجود).
///
/// # Safety
/// يتطلب Runtime Services صالحة
pub unsafe fn nvram_get(
    rt:       *mut EfiRuntimeServices,
    var_name: &str,
    data:     &mut [u8],
) -> usize {
    let mut name16 = [0u16; 64];
    ascii_to_utf16(var_name, &mut name16);

    let mut attr:      u32 = 0;
    let mut data_size: u64 = data.len() as u64;

    let s = ((*rt).get_variable)(
        name16.as_ptr(),
        &EFI_GLOBAL_VARIABLE_GUID,
        &mut attr,
        &mut data_size,
        data.as_mut_ptr() as *mut core::ffi::c_void,
    );

    // [Issue-3 Fix]: EFI_BUFFER_TOO_SMALL -- buffer smaller than actual variable size
    if s == EFI_SUCCESS {
        data_size as usize
    } else if s == EFI_BUFFER_TOO_SMALL {
        crate::early_log("[nvram] get_variable: EFI_BUFFER_TOO_SMALL\r\n");
        0
    } else {
        0
    }
}

/// كتابة متغير NVRAM عام
///
/// # Safety
/// يتطلب Runtime Services صالحة
pub unsafe fn nvram_set(
    rt:       *mut EfiRuntimeServices,
    var_name: &str,
    data:     &[u8],
    attrs:    u32,
) -> bool {
    let mut name16 = [0u16; 64];
    ascii_to_utf16(var_name, &mut name16);

    let s = ((*rt).set_variable)(
        name16.as_ptr(),
        &EFI_GLOBAL_VARIABLE_GUID,
        attrs,
        data.len() as u64,
        data.as_ptr() as *const core::ffi::c_void,
    );
    s == EFI_SUCCESS
}

/// تسجيل QOS في BootOrder كأول خيار إقلاع دائم
///
/// يبني خيار EFI_LOAD_OPTION مبسطاً:
///  `Attributes(4) + FilePathListLength(2) + Description(UTF-16) + EndPath`
/// ثم يكتبه في Boot0001 ويُحدّث BootOrder.
///
/// # Safety
/// يتطلب Runtime Services صالحة
pub unsafe fn nvram_register_qos_boot_entry(rt: *mut EfiRuntimeServices) {
    // [Issue-3 Fix]: Add real File Path Device Path node instead of End-of-Path only
    // EFI_LOAD_OPTION format (UEFI Spec S3.1.3):
    //   Attributes(u32) + FilePathListLength(u16) + Description(UTF-16) + FilePathList + OptionalData

    // 1. Build UTF-16 description "QOS (Qet4 Kernel)\0"
    let desc_ascii = "QOS (Qet4 Kernel)";
    let mut desc16 = [0u16; 32];
    let desc_len = {
        let mut i = 0usize;
        for ch in desc_ascii.chars() {
            if i >= 31 { break; }
            desc16[i] = ch as u16;
            i += 1;
        }
        desc16[i] = 0;
        i + 1 // including null terminator
    };
    let _desc_bytes = desc_len * 2; // UTF-16 bytes

    // 2. Build File Path Media Device Path for QOS EFI binary
    //    Type=4 (Media), SubType=4 (File Path)
    //    PathString = "\EFI\QOS\qet4.efi" in UTF-16
    let file_path_ascii = "\\EFI\\QOS\\qet4.efi";
    let mut fp16 = [0u16; 64];
    let fp_chars = {
        let mut i = 0usize;
        for ch in file_path_ascii.chars() {
            if i >= 63 { break; }
            fp16[i] = ch as u16;
            i += 1;
        }
        fp16[i] = 0;
        i + 1 // including null terminator
    };
    let fp_string_bytes = fp_chars * 2;

    // FilePathNode = header(4) + path string
    // Type=0x04, SubType=0x04, Length = 4 + fp_string_bytes
    let fp_node_len: u16 = (4 + fp_string_bytes) as u16;

    // End-of-Path node: Type=0x7F, SubType=0xFF, Length=4
    let end_path: [u8; 4] = [0x7F, 0xFF, 0x04, 0x00];

    // FilePathListLength = fp_node + end_path
    let fp_list_len: u16 = fp_node_len + 4;

    // 3. Build EFI_LOAD_OPTION buffer
    let mut opt_buf = [0u8; 256];
    let mut pos = 0usize;

    // Attributes = LOAD_OPTION_ACTIVE (0x1)
    let attrs: u32 = 0x0000_0001;
    opt_buf[pos..pos+4].copy_from_slice(&attrs.to_le_bytes()); pos += 4;

    // FilePathListLength
    opt_buf[pos..pos+2].copy_from_slice(&fp_list_len.to_le_bytes()); pos += 2;

    // Description UTF-16
    for i in 0..desc_len {
        let bytes = desc16[i].to_le_bytes();
        if pos + 2 > opt_buf.len() { break; }
        opt_buf[pos]   = bytes[0];
        opt_buf[pos+1] = bytes[1];
        pos += 2;
    }

    // File Path node header: Type(1) + SubType(1) + Length(2)
    if pos + 4 <= opt_buf.len() {
        opt_buf[pos]   = 0x04; // Media Device Path
        opt_buf[pos+1] = 0x04; // File Path
        let len_bytes = fp_node_len.to_le_bytes();
        opt_buf[pos+2] = len_bytes[0];
        opt_buf[pos+3] = len_bytes[1];
        pos += 4;
    }

    // File Path string (UTF-16)
    for i in 0..fp_chars {
        let bytes = fp16[i].to_le_bytes();
        if pos + 2 > opt_buf.len() { break; }
        opt_buf[pos]   = bytes[0];
        opt_buf[pos+1] = bytes[1];
        pos += 2;
    }

    // End-of-Path
    if pos + 4 <= opt_buf.len() {
        opt_buf[pos..pos+4].copy_from_slice(&end_path);
        pos += 4;
    }

    // 4. Write Boot0001
    let ok = nvram_set(rt, "Boot0001", &opt_buf[..pos], EFI_VARIABLE_ATTRS_STD);
    if !ok {
        crate::early_log("[nvram] Boot0001 write failed\r\n");
        return;
    }

    // 5. Update BootOrder: [0x0001, ...existing...] (without duplicating 0x0001)
    let mut order_buf = [0u8; 64];
    let n = nvram_get(rt, "BootOrder", &mut order_buf);

    let mut new_order = [0u8; 66];
    new_order[0] = 0x01;
    new_order[1] = 0x00; // 0x0001 LE
    let mut new_len = 2usize;

    let mut i = 0usize;
    while i + 1 < n && new_len + 2 <= new_order.len() {
        let entry = u16::from_le_bytes([order_buf[i], order_buf[i+1]]);
        if entry != 0x0001 {
            new_order[new_len]   = order_buf[i];
            new_order[new_len+1] = order_buf[i+1];
            new_len += 2;
        }
        i += 2;
    }

    let ok2 = nvram_set(rt, "BootOrder", &new_order[..new_len], EFI_VARIABLE_ATTRS_STD);
    if ok2 {
        crate::early_log("[nvram] BootOrder updated: QOS first\r\n");
    } else {
        crate::early_log("[nvram] BootOrder update failed\r\n");
    }
}


// ══════════════════════════════════════════════════════════════════════════════
// Req #83: RAMDisk & Virtual ISO Loopback Engine
// تحميل صورة قرص من ESP إلى ذاكرة متصلة وتمريرها للنواة عبر BootInfo
// ══════════════════════════════════════════════════════════════════════════════

/// نوع صورة القرص الافتراضي
#[repr(u32)]
#[derive(Clone, Copy)]
pub enum RamdiskType {
    RawFat  = 1,
    Iso9660 = 2,
}

/// نتيجة تحميل القرص الافتراضي
pub struct RamdiskInfo {
    pub phys_addr: u64,
    pub size:      u64,
    pub kind:      RamdiskType,
}

/// أسماء الصور المحتملة (بالترتيب)
const RAMDISK_NAMES: &[(&str, RamdiskType)] = &[
    ("ramdisk.img",          RamdiskType::RawFat),
    ("EFI\\qet4\\ramdisk.img", RamdiskType::RawFat),
    ("live.iso",             RamdiskType::Iso9660),
    ("EFI\\qet4\\live.iso",    RamdiskType::Iso9660),
];

/// تحميل أول صورة قرص متاحة من ESP إلى ذاكرة متصلة
///
/// يستخدم AllocateAnyPages لحجز صفحات متصلة ثم يقرأ الملف بكتل 512KB.
///
/// # Safety
/// يتطلب Boot Services نشطة + root صالح
pub unsafe fn load_ramdisk(
    root:    *mut EfiFileProtocol,
    boot_sv: *mut EfiBootServices,
) -> Option<RamdiskInfo> {
    for &(name, kind) in RAMDISK_NAMES {
        if let Some(info) = try_load_ramdisk_file(root, boot_sv, name, kind) {
            return Some(info);
        }
    }
    crate::early_log("[ramdisk] No ramdisk image found (OK)\r\n");
    None
}

/// محاولة تحميل ملف صورة قرص واحد
///
/// # Safety
/// يتطلب Boot Services نشطة + root صالح
unsafe fn try_load_ramdisk_file(
    root:    *mut EfiFileProtocol,
    boot_sv: *mut EfiBootServices,
    name:    &str,
    kind:    RamdiskType,
) -> Option<RamdiskInfo> {
    // بناء اسم الملف كـ UTF-16
    let mut name16 = [0u16; 64];
    let mut ni = 0usize;
    for ch in name.chars() {
        if ni >= 63 { break; }
        name16[ni] = ch as u16;
        ni += 1;
    }
    name16[ni] = 0;

    // فتح الملف
    let mut fh: *mut EfiFileProtocol = core::ptr::null_mut();
    let s = ((*root).open)(root, &mut fh, name16.as_ptr(), 1, 0);
    if s != EFI_SUCCESS || fh.is_null() {
        return None;
    }

    // جلب حجم الملف عبر GetInfo
    let file_size = {
        let mut info_buf = [0u64; 16];
        let mut info_sz = 128u64;
        let gs = ((*fh).get_info)(
            fh,
            &crate::uefi_types::EFI_FILE_INFO_GUID,
            &mut info_sz,
            info_buf.as_mut_ptr() as *mut core::ffi::c_void,
        );
        if gs != EFI_SUCCESS {
            ((*fh).close)(fh);
            return None;
        }
        info_buf[1]
    };

    if file_size == 0 {
        ((*fh).close)(fh);
        return None;
    }

    // حجز صفحات متصلة
    let pages = (file_size + 4095) / 4096;
    let mut paddr: u64 = 0;
    let as_ = ((*boot_sv).allocate_pages)(
        AllocateType::AllocateAnyPages,
        2, // EfiLoaderData
        pages,
        &mut paddr,
    );
    if as_ != EFI_SUCCESS || paddr == 0 {
        ((*fh).close)(fh);
        return None;
    }

    // قراءة كتلية بحجم 512KB لكل كتلة (Chunked DMA Read)
    const CHUNK: u64 = 512 * 1024; // 512KB
    let mut offset: u64 = 0;
    let mut ok = true;

    while offset < file_size {
        let remaining = file_size - offset;
        let chunk = remaining.min(CHUNK);
        let mut sz = chunk;
        let rs = ((*fh).read)(
            fh,
            &mut sz,
            (paddr + offset) as *mut core::ffi::c_void,
        );
        if rs != EFI_SUCCESS || sz == 0 {
            ok = false;
            break;
        }
        offset += sz;
    }

    ((*fh).close)(fh);

    if !ok {
        crate::early_log("[ramdisk] Read error\r\n");
        return None;
    }

    crate::early_log("[ramdisk] Loaded: ");
    crate::early_log(name);
    crate::early_log("\r\n");

    Some(RamdiskInfo { phys_addr: paddr, size: file_size, kind })
}

/// نسخ بيانات القرص الافتراضي إلى BootInfo
///
/// # Safety
/// يتطلب `boot_info` صالحاً
pub unsafe fn fill_boot_info_ramdisk(
    boot_info: &mut crate::boot_info::BootInfo,
    info:      &RamdiskInfo,
) {
    boot_info.ramdisk_addr = info.phys_addr;
    boot_info.ramdisk_size = info.size;
    boot_info.ramdisk_type = info.kind as u32;
    crate::early_log("[ramdisk] RAMDisk info → BootInfo\r\n");
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #84: Secure Boot Status Check & Public-Key Hash Verification
// UEFI Spec 2.10 §32 — Secure Boot & Driver Signing
// ══════════════════════════════════════════════════════════════════════════════

/// نتيجة فحص Secure Boot
#[derive(Clone, Copy, PartialEq)]
pub enum SecureBootResult {
    /// Secure Boot مُعطَّل — لا قيود
    Disabled,
    /// Secure Boot مُفعَّل والهاش مطابق
    Verified,
    /// Secure Boot مُفعَّل لكن الهاش غير مطابق — REJECTION
    Violation,
}

/// استخراج البصمة المعتمدة للنواة المدمجة وقت البناء (`QET4_KERNEL_SHA256`)
///
/// [Issue-4 Fix]: غياب البصمة لا يعني "قبول" — إذا Secure Boot مُفعَّل بدون بصمة مدمجة ← Violation.
pub fn embedded_approved_kernel_hash() -> Option<[u8; 32]> {
    match option_env!("QET4_KERNEL_SHA256") {
        Some(hex) => bootloader_core::parse_sha256_hex(hex.trim()).ok(),
        None      => None,
    }
}

/// فحص حالة Secure Boot وتحقق الهاش للنواة — fail-closed باستخدام ct_eq_32
///
/// # السلوك:
/// - إذا Secure Boot مُعطَّل → `Disabled`
/// - إذا Secure Boot مُفعَّل بدون `QET4_KERNEL_SHA256` صالحة → `Violation`
/// - إذا Secure Boot مُفعَّل + تطابق `digest` ثابت زمنياً → `Verified`، وإلا `Violation`
///
/// # Safety
/// يتطلب Runtime Services صالحة
pub unsafe fn check_secure_boot_with_digest(
    rt:     *mut EfiRuntimeServices,
    digest: &[u8; 32],
) -> SecureBootResult {
    let mut sb_val = [0u8; 1];
    let n = nvram_get(rt, "SecureBoot", &mut sb_val);
    let secure_boot_active = n == 1 && sb_val[0] == 1;

    if !secure_boot_active {
        crate::early_log("[secboot] Secure Boot: DISABLED\r\n");
        return SecureBootResult::Disabled;
    }

    crate::early_log("[secboot] Secure Boot: ACTIVE — verifying kernel SHA-256\r\n");

    let expected = match embedded_approved_kernel_hash() {
        Some(h) => h,
        None => {
            crate::early_log("[secboot] REJECT: embedded QET4_KERNEL_SHA256 not configured\r\n");
            return SecureBootResult::Violation;
        }
    };

    if bootloader_core::ct_eq_32(digest, &expected) {
        crate::early_log("[secboot] Kernel hash: VERIFIED OK\r\n");
        SecureBootResult::Verified
    } else {
        crate::early_log("[secboot] SECURITY VIOLATION: kernel SHA-256 mismatch!\r\n");
        SecureBootResult::Violation
    }
}

/// طباعة رسالة انتهاك أمني باللون الأحمر وإيقاف الإقلاع
///
/// # Safety
/// يتطلب System Table صالحة
pub unsafe fn halt_security_violation(st: *mut EfiSystemTable) -> ! {
    crate::early_log("[secboot] HALTED: Security violation — untrusted kernel rejected\r\n");
    crate::print_str(st, "\r\n\r\n*** SECURITY VIOLATION ***\r\n");
    crate::print_str(st, "Kernel signature verification FAILED.\r\n");
    crate::print_str(st, "Boot halted to protect system integrity.\r\n");
    crate::arch::halt_forever();
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #85: Native Arabic UEFI Bootsplash & RTL UI
// محرك خطوط نقطية عربية مدمجة + قائمة إقلاع عربية RTL تفاعلية
// ══════════════════════════════════════════════════════════════════════════════

// ── خط نقطي عربي مبسط 8×16 ──────────────────────────────────────────────────
// كل حرف = 16 بايت (بت لكل بكسل، LSB = يسار)
// نُعرّف الحروف الأساسية للقائمة (شكل isolated فقط للبوتلودر)
// الترميز: Unicode code points المُشكَّلة مسبقاً (Presentation Forms)

// جدول الخطوط: index → 16 bytes glyph
// نُعرّف 12 حرفاً كافياً لعرض قائمة الإقلاع:
//   Arabic letters: ن، ظ، ا، م، ت، ش، غ، ي، ل، ق، و، ب
// + أرقام عربية: ١، ٢، ٣
// + علامات: ] [ ،

/// حرف عربي واحد مع كوده ونقطة بته
struct ArabicGlyph {
    codepoint: u16,
    bitmap:    [u8; 16],
}

/// جدول الخط العربي المدمج (8×16، RTL-ready)
const ARABIC_FONT: &[ArabicGlyph] = &[
    // ن — Noon
    ArabicGlyph { codepoint: 0x0646, bitmap: [
        0x00,0x00,0x18,0x24,0x24,0x18,0x00,0x08,
        0x08,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ظ — Zah
    ArabicGlyph { codepoint: 0x0638, bitmap: [
        0x00,0x08,0x1C,0x08,0x3E,0x08,0x08,0x36,
        0x36,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ا — Alef
    ArabicGlyph { codepoint: 0x0627, bitmap: [
        0x00,0x08,0x08,0x08,0x08,0x08,0x08,0x08,
        0x08,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // م — Meem
    ArabicGlyph { codepoint: 0x0645, bitmap: [
        0x00,0x1C,0x22,0x22,0x1C,0x08,0x08,0x08,
        0x08,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ت — Ta
    ArabicGlyph { codepoint: 0x062A, bitmap: [
        0x00,0x14,0x00,0x3E,0x20,0x20,0x1E,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ش — Shin
    ArabicGlyph { codepoint: 0x0634, bitmap: [
        0x00,0x2A,0x00,0x1C,0x22,0x3E,0x20,0x1E,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // غ — Ghain
    ArabicGlyph { codepoint: 0x063A, bitmap: [
        0x08,0x00,0x1C,0x22,0x20,0x1E,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ي — Ya
    ArabicGlyph { codepoint: 0x064A, bitmap: [
        0x00,0x14,0x00,0x1E,0x20,0x1E,0x02,0x1C,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ل — Lam
    ArabicGlyph { codepoint: 0x0644, bitmap: [
        0x00,0x18,0x08,0x08,0x08,0x08,0x08,0x0E,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ق — Qaf
    ArabicGlyph { codepoint: 0x0642, bitmap: [
        0x00,0x14,0x1C,0x22,0x22,0x1C,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // و — Waw
    ArabicGlyph { codepoint: 0x0648, bitmap: [
        0x00,0x1C,0x22,0x22,0x1C,0x08,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ب — Ba
    ArabicGlyph { codepoint: 0x0628, bitmap: [
        0x00,0x08,0x00,0x3E,0x20,0x20,0x1E,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ك — Kaf
    ArabicGlyph { codepoint: 0x0643, bitmap: [
        0x00,0x3E,0x20,0x10,0x08,0x10,0x20,0x1E,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ع — Ain
    ArabicGlyph { codepoint: 0x0639, bitmap: [
        0x00,0x0C,0x12,0x0C,0x08,0x08,0x0E,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ر — Ra
    ArabicGlyph { codepoint: 0x0631, bitmap: [
        0x00,0x08,0x08,0x08,0x08,0x0C,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // د — Dal
    ArabicGlyph { codepoint: 0x062F, bitmap: [
        0x00,0x1C,0x08,0x08,0x08,0x0C,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ه — Ha
    ArabicGlyph { codepoint: 0x0647, bitmap: [
        0x00,0x1C,0x22,0x22,0x1C,0x00,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ف — Fa
    ArabicGlyph { codepoint: 0x0641, bitmap: [
        0x00,0x08,0x1C,0x22,0x1C,0x08,0x3E,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ح — Hha
    ArabicGlyph { codepoint: 0x062D, bitmap: [
        0x00,0x08,0x14,0x22,0x22,0x1C,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ص — Sad
    ArabicGlyph { codepoint: 0x0635, bitmap: [
        0x00,0x1E,0x22,0x22,0x1E,0x20,0x1C,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // إ — Alef with Hamza below
    ArabicGlyph { codepoint: 0x0625, bitmap: [
        0x00,0x08,0x08,0x08,0x08,0x0C,0x04,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // أ — Alef with Hamza above
    ArabicGlyph { codepoint: 0x0623, bitmap: [
        0x00,0x04,0x00,0x08,0x08,0x08,0x08,0x0C,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ط — Ta (heavy)
    ArabicGlyph { codepoint: 0x0637, bitmap: [
        0x00,0x1E,0x22,0x22,0x22,0x1E,0x08,0x08,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // س — Sin
    ArabicGlyph { codepoint: 0x0633, bitmap: [
        0x00,0x00,0x2A,0x2A,0x2A,0x1E,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ج — Jim
    ArabicGlyph { codepoint: 0x062C, bitmap: [
        0x00,0x08,0x1C,0x22,0x20,0x10,0x08,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ز — Zain
    ArabicGlyph { codepoint: 0x0632, bitmap: [
        0x00,0x04,0x08,0x08,0x08,0x0C,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // خ — Kha
    ArabicGlyph { codepoint: 0x062E, bitmap: [
        0x08,0x00,0x1C,0x22,0x20,0x1E,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ض — Dhad
    ArabicGlyph { codepoint: 0x0636, bitmap: [
        0x08,0x00,0x1E,0x22,0x22,0x1E,0x20,0x1C,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // آ — Alef Madda
    ArabicGlyph { codepoint: 0x0622, bitmap: [
        0x1C,0x00,0x08,0x08,0x08,0x08,0x08,0x0C,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ة — Ta Marbuta
    ArabicGlyph { codepoint: 0x0629, bitmap: [
        0x14,0x00,0x1C,0x22,0x22,0x1C,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ء — Hamza
    ArabicGlyph { codepoint: 0x0621, bitmap: [
        0x00,0x00,0x0C,0x12,0x0C,0x00,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ذ — Dhal
    ArabicGlyph { codepoint: 0x0630, bitmap: [
        0x08,0x00,0x1C,0x08,0x08,0x0C,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ث — Tha
    ArabicGlyph { codepoint: 0x062B, bitmap: [
        0x2A,0x00,0x1C,0x20,0x20,0x1E,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ظ — Zha (redo as variant)
    // --- فاصل: أحرف للاستخدام في القائمة ومفاتيح الاختصار ---
    // Space (0x0020)
    ArabicGlyph { codepoint: 0x0020, bitmap: [0u8; 16] },
    // [ bracket
    ArabicGlyph { codepoint: 0x005B, bitmap: [
        0x00,0x0E,0x08,0x08,0x08,0x08,0x08,0x0E,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ] bracket
    ArabicGlyph { codepoint: 0x005D, bitmap: [
        0x00,0x0E,0x02,0x02,0x02,0x02,0x02,0x0E,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // 1
    ArabicGlyph { codepoint: 0x0031, bitmap: [
        0x00,0x08,0x18,0x08,0x08,0x08,0x1C,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // 2
    ArabicGlyph { codepoint: 0x0032, bitmap: [
        0x00,0x1C,0x22,0x02,0x0C,0x10,0x3E,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // 3
    ArabicGlyph { codepoint: 0x0033, bitmap: [
        0x00,0x1C,0x02,0x0C,0x02,0x22,0x1C,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // Q
    ArabicGlyph { codepoint: 0x0051, bitmap: [
        0x00,0x1C,0x22,0x22,0x2A,0x1C,0x02,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // O
    ArabicGlyph { codepoint: 0x004F, bitmap: [
        0x00,0x1C,0x22,0x22,0x22,0x22,0x1C,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // S
    ArabicGlyph { codepoint: 0x0053, bitmap: [
        0x00,0x1E,0x20,0x1C,0x02,0x22,0x1C,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ( )
    ArabicGlyph { codepoint: 0x0028, bitmap: [
        0x00,0x04,0x08,0x08,0x08,0x08,0x04,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    ArabicGlyph { codepoint: 0x0029, bitmap: [
        0x00,0x08,0x04,0x04,0x04,0x04,0x08,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // / خط مائل
    ArabicGlyph { codepoint: 0x002F, bitmap: [
        0x00,0x02,0x04,0x08,0x10,0x20,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // 4
    ArabicGlyph { codepoint: 0x0034, bitmap: [
        0x00,0x04,0x0C,0x14,0x3E,0x04,0x04,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // e
    ArabicGlyph { codepoint: 0x0065, bitmap: [
        0x00,0x00,0x1C,0x22,0x3E,0x20,0x1C,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // t
    ArabicGlyph { codepoint: 0x0074, bitmap: [
        0x00,0x08,0x1C,0x08,0x08,0x08,0x06,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // K
    ArabicGlyph { codepoint: 0x004B, bitmap: [
        0x00,0x22,0x24,0x18,0x18,0x24,0x22,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // علامة ← (Arrow right → في RTL = "اختر")
    ArabicGlyph { codepoint: 0x25BA, bitmap: [
        0x00,0x08,0x0C,0x0E,0x0C,0x08,0x00,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
    // ► (selected indicator)
    ArabicGlyph { codepoint: 0x2192, bitmap: [
        0x00,0x00,0x08,0x04,0x3E,0x04,0x08,0x00,
        0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,
    ]},
];

/// البحث عن glyph في جدول الخط
fn find_glyph(codepoint: u16) -> &'static [u8; 16] {
    for g in ARABIC_FONT {
        if g.codepoint == codepoint {
            return &g.bitmap;
        }
    }
    // glyph افتراضي (صندوق فارغ)
    static EMPTY: [u8; 16] = [
        0x3E, 0x22, 0x22, 0x22, 0x22, 0x22, 0x22, 0x3E,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    &EMPTY
}

/// رسم حرف 8×16 من الجدول العربي (RTL — x يتناقص)
///
/// # Safety
/// يتطلب `fb_base` صالح
/// [Issue-5 Fix]: يستخدم saturating_mul/add لمنع integer overflow في حساب الـ offset
unsafe fn draw_arabic_char(
    fb_base:    u64,
    pitch:      u32,
    x:          u32, // x = موضع الحرف (نبدأ من اليمين وننقص)
    y:          u32,
    codepoint:  u16,
    color:      u32,
) {
    let bmp = find_glyph(codepoint);
    // [Issue-5 Fix]: حارس حدود — pitch/4 = عدد البكسلات في الصف
    let max_x = pitch / 4;
    for row in 0..16u32 {
        let bits = bmp[row as usize];
        for col in 0..8u32 {
            if bits & (0x80 >> col) != 0 {
                let px = x.saturating_add(col);
                let py = y.saturating_add(row);
                if px >= max_x { continue; } // OOB على العرض — تخطَّ
                // SAFETY: saturating_mul/add يمنع overflow — fb_base من GOP صالح
                let offset = (py as u64).saturating_mul(pitch as u64)
                    .saturating_add((px as u64).saturating_mul(4));
                let ptr = (fb_base).wrapping_add(offset) as *mut u32;
                ptr.write_volatile(color);
            }
        }
    }
}

/// رسم نص Unicode من اليمين إلى اليسار (RTL)
///
/// يبدأ من `right_x` وينتقل يساراً بمقدار 9 بكسل لكل حرف.
///
/// # Safety
/// يتطلب `fb_base` صالح
pub unsafe fn draw_rtl_text(
    fb_base:  u64,
    pitch:    u32,
    right_x:  u32,  // x اليميني للبداية
    y:        u32,
    text:     &[u16], // نص Unicode
    color:    u32,
) {
    // RTL: نرسم من اليمين إلى اليسار
    // نعكس الترتيب: نرسم الحرف الأول في أقصى اليمين
    let n = text.len();
    for (i, &cp) in text.iter().enumerate() {
        if cp == 0 { break; }
        // الحرف i يُرسم في right_x - i*9
        let x = right_x.saturating_sub(i as u32 * 9);
        draw_arabic_char(fb_base, pitch, x, y, cp, color);
    }
    let _ = n;
}

/// الألوان الموحدة للقائمة العربية
const MENU_COLOR_BG:       u32 = 0xFF0B_1230; // أزرق نيلي غامق
const MENU_COLOR_TITLE:    u32 = 0xFF22_C3FF; // أزرق نيون — العنوان
const MENU_COLOR_NORMAL:   u32 = 0xFFF2_F8FF; // أبيض عاجي — خيار عادي
const MENU_COLOR_SELECTED: u32 = 0xFF00_FF88; // أخضر نيون — الخيار المحدد
const MENU_COLOR_KEY:      u32 = 0xFFFF_D700; // ذهبي — مفتاح الاختصار

/// خيار قائمة الإقلاع العربي
struct ArabicMenuEntry {
    /// النص بـ Unicode code points (محدودة 48 حرف)
    text: &'static [u16],
    /// مفتاح الاختصار ASCII
    key:  u8,
}

// ── نصوص القائمة بـ Unicode ──────────────────────────────────────────────────
// نُمثّل الأحرف العربية بـ codepoints مباشرة (نموذج isolated)

// "نظام تشغيل كتوم (QOS / Qet4)"
static TITLE_TEXT: &[u16] = &[
    0x0646,0x0638,0x0627,0x0645,0x0020,0x062A,0x0634,0x063A,0x064A,0x0644,0x0020,
    0x0643,0x062A,0x0648,0x0645,0x0020,0x0028,0x0051,0x004F,0x0053,0x0020,0x002F,
    0x0020,0x0051,0x0065,0x0074,0x0034,0x0029,0x0000,
];

// "[1] إقلاع النظام الطبيعي (افتراضي)"
static MENU1_TEXT: &[u16] = &[
    0x0031,0x005D,0x0020,
    0x0625,0x0642,0x0644,0x0627,0x0639,0x0020,
    0x0627,0x0644,0x0646,0x0638,0x0627,0x0645,0x0020,
    0x0627,0x0644,0x0637,0x0628,0x064A,0x0639,0x064A,
    0x0000,
];

// "[2] وضع الأمان والطوارئ"
static MENU2_TEXT: &[u16] = &[
    0x0032,0x005D,0x0020,
    0x0648,0x0636,0x0639,0x0020,
    0x0627,0x0644,0x0623,0x0645,0x0627,0x0646,0x0020,
    0x0648,0x0627,0x0644,0x0637,0x0648,0x0627,0x0631,0x0626,0x0020,
    0x0000,
];

// "[3] وضع التشخيص الموسع"
static MENU3_TEXT: &[u16] = &[
    0x0033,0x005D,0x0020,
    0x0648,0x0636,0x0639,0x0020,
    0x0627,0x0644,0x062A,0x0634,0x062E,0x064A,0x0635,0x0020,
    0x0627,0x0644,0x0645,0x0648,0x0633,0x0639,0x0020,
    0x0000,
];

// "[ط] تعديل سطر الأوامر"
static MENU4_TEXT: &[u16] = &[
    0x0637,0x005D,0x0020,
    0x062A,0x0639,0x062F,0x064A,0x0644,0x0020,
    0x0633,0x0637,0x0631,0x0020,
    0x0627,0x0644,0x0623,0x0648,0x0627,0x0645,0x0631,0x0020,
    0x0000,
];

// "[ع] إعادة تشغيل الجهاز"
static MENU5_TEXT: &[u16] = &[
    0x0639,0x005D,0x0020,
    0x0625,0x0639,0x0627,0x062F,0x0629,0x0020,
    0x062A,0x0634,0x063A,0x064A,0x0644,0x0020,
    0x0627,0x0644,0x062C,0x0647,0x0627,0x0632,0x0020,
    0x0000,
];

// "[إ] إيقاف تشغيل الجهاز"
static MENU6_TEXT: &[u16] = &[
    0x0625,0x005D,0x0020,
    0x0625,0x064A,0x0642,0x0627,0x0641,0x0020,
    0x062A,0x0634,0x063A,0x064A,0x0644,0x0020,
    0x0627,0x0644,0x062C,0x0647,0x0627,0x0632,0x0020,
    0x0000,
];

// "[ب] إعدادات اللوحة الأم (BIOS)"
static MENU7_TEXT: &[u16] = &[
    0x0628,0x005D,0x0020,
    0x0625,0x0639,0x062F,0x0627,0x062F,0x0627,0x062A,0x0020,
    0x0627,0x0644,0x0644,0x0648,0x062D,0x0629,0x0020,
    0x0000,
];

/// جدول خيارات القائمة العربية
static ARABIC_MENU_ENTRIES: &[ArabicMenuEntry] = &[
    ArabicMenuEntry { text: MENU1_TEXT, key: b'1' },
    ArabicMenuEntry { text: MENU2_TEXT, key: b'2' },
    ArabicMenuEntry { text: MENU3_TEXT, key: b'3' },
    ArabicMenuEntry { text: MENU4_TEXT, key: b't' },
    ArabicMenuEntry { text: MENU5_TEXT, key: b'r' },
    ArabicMenuEntry { text: MENU6_TEXT, key: b's' },
    ArabicMenuEntry { text: MENU7_TEXT, key: b'b' },
];

/// رسم مستطيل مملوء (للخلفية)
/// [Issue-5 Fix]: saturating_mul/add لمنع integer overflow في حساب offset
unsafe fn fill_rect_menu(fb_base: u64, pitch: u32, x: u32, y: u32, w: u32, h: u32, color: u32) {
    // [Issue-5 Fix]: حارس حدود — pitch/4 = عدد الأعمدة القصوى في الصف
    let max_x = pitch / 4;
    for row in 0..h {
        for col in 0..w {
            let px = x.saturating_add(col);
            if px >= max_x { break; } // OOB على العرض — توقف عن رسم بقية الصف
            // SAFETY: saturating يمنع overflow — fb_base من GOP صالح
            let off = (y.saturating_add(row) as u64).saturating_mul(pitch as u64)
                .saturating_add((px as u64).saturating_mul(4));
            let ptr = (fb_base).wrapping_add(off) as *mut u32;
            ptr.write_volatile(color);
        }
    }
}

/// نطاق نص Unicode (للحساب)
fn ustr_len(s: &[u16]) -> usize {
    s.iter().position(|&c| c == 0).unwrap_or(s.len())
}

/// عرض القائمة العربية التفاعلية RTL مع دعم مفاتيح الأسهم
///
/// يرسم قائمة على GOP Framebuffer ويقرأ مفاتيح الأسهم (أعلى/أسفل/Enter)
/// والأحرف الاختصارية. يُرجع رقم الخيار المحدد (0-indexed).
///
/// # Safety
/// يتطلب System Table صالحة + Framebuffer مهيَّأة
/// [Issue-4 Fix]: يستقبل boot_sv ويستخدم stall بدل busy-poll nop
pub unsafe fn arabic_boot_menu(
    st:      *mut EfiSystemTable,
    boot_sv: *mut crate::uefi_types::EfiBootServices,
    fb_base: u64,
    pitch:   u32,
    width:   u32,
    height:  u32,
) -> usize {
    if fb_base == 0 || width == 0 || height == 0 {
        // Headless: أعد الخيار الأول مباشرة
        return 0;
    }

    // ── [1] خلفية القائمة ────────────────────────────────────────────────
    let menu_x  = width / 8;
    let menu_w  = width * 3 / 4;
    let menu_y  = height / 6;
    let menu_h  = height * 2 / 3;
    fill_rect_menu(fb_base, pitch, menu_x, menu_y, menu_w, menu_h, MENU_COLOR_BG);

    // ── [2] رسم العنوان (RTL) ────────────────────────────────────────────
    let title_len = ustr_len(TITLE_TEXT) as u32;
    let title_right_x = menu_x + menu_w - 4;
    draw_rtl_text(fb_base, pitch, title_right_x, menu_y + 8, TITLE_TEXT, MENU_COLOR_TITLE);
    let _ = title_len;

    // ── [3] رسم خط فاصل ─────────────────────────────────────────────────
    fill_rect_menu(fb_base, pitch, menu_x + 4, menu_y + 28, menu_w - 8, 1, MENU_COLOR_TITLE);

    // ── [4] حلقة القائمة التفاعلية ──────────────────────────────────────
    let n_entries = ARABIC_MENU_ENTRIES.len();
    let mut selected = 0usize;
    // [Issue-4 Fix]: timeout_ticks = ثوانٍ × 100 (كل tick = 10ms stall بدل nop)
    let timeout_ticks = 300u64; // 300 × 10ms = 3 ثوانٍ
    let mut tick = 0u64;

    loop {
        // رسم الخيارات
        for (i, entry) in ARABIC_MENU_ENTRIES.iter().enumerate() {
            let item_y = menu_y + 36 + i as u32 * 20;
            let color = if i == selected { MENU_COLOR_SELECTED } else { MENU_COLOR_NORMAL };

            // رسم مؤشر الاختيار ◄
            if i == selected {
                fill_rect_menu(fb_base, pitch, menu_x + 4, item_y, menu_w - 8, 18, 0xFF0D_1A3F);
                // رسم ► باللون الذهبي
                draw_arabic_char(fb_base, pitch, menu_x + 8, item_y + 1, 0x25BA, MENU_COLOR_KEY);
            }

            // رسم النص RTL
            let right_x = menu_x + menu_w - 20;
            draw_rtl_text(fb_base, pitch, right_x, item_y + 1, entry.text, color);
        }

        // رسم مؤشت الوقت (timeout bar)
        if tick < timeout_ticks {
            let bar_w = (menu_w - 8) * (timeout_ticks - tick) as u32 / timeout_ticks as u32;
            fill_rect_menu(fb_base, pitch, menu_x + 4, menu_y + menu_h - 6, bar_w, 4, MENU_COLOR_TITLE);
        }

        // ── قراءة مفتاح ─────────────────────────────────────────────────
        if !(*st).con_in.is_null() {
            let con_in = (*st).con_in as *mut EfiSimpleTextInputProtocol;
            let mut key = EfiInputKey { scan_code: 0, unicode_char: 0 };
            let ks = ((*con_in).read_key_stroke)(con_in, &mut key);

            if ks == EFI_SUCCESS {
                tick = 0; // إعادة ضبط الـ timeout عند أي ضغطة
                match key.scan_code {
                    // Up Arrow = 0x01
                    0x01 => {
                        if selected > 0 { selected -= 1; }
                        else { selected = n_entries - 1; }
                    }
                    // Down Arrow = 0x02
                    0x02 => {
                        selected = (selected + 1) % n_entries;
                    }
                    // Enter = scan_code 0, unicode_char 0x0D
                    _ => {
                        if key.unicode_char == 0x000D {
                            // Enter — تأكيد الاختيار
                            break;
                        }
                        // فحص الأحرف الاختصارية
                        if key.unicode_char > 0 && key.unicode_char < 128 {
                            let ch = key.unicode_char as u8;
                            for (i, entry) in ARABIC_MENU_ENTRIES.iter().enumerate() {
                                if entry.key == ch {
                                    selected = i;
                                    break;
                                }
                            }
                            // Enter بعد الاختصار أو مباشرة
                            if key.unicode_char == b'\r' as u16 || key.unicode_char == b'\n' as u16 {
                                break;
                            }
                        }
                    }
                }
            }
        }

        // ── Timeout ────────────────────────────────────────────────────────
        tick += 1;
        if tick >= timeout_ticks {
            // انتهاء الوقت — تنفيذ الخيار الافتراضي
            break;
        }

        // ── [Issue-4 Fix]: stall 10ms بدل حلقة nop ─────────────────────────
        ((*boot_sv).stall)(10_000); // 10ms — لا busy-poll
    }

    // مسح القائمة قبل المتابعة
    fill_rect_menu(fb_base, pitch, menu_x, menu_y, menu_w, menu_h, 0xFF0B_1230);

    crate::early_log("[arabic-menu] Selected option\r\n");
    selected
}

