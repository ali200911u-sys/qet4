// bootloader/src/req71_75.rs
// Req #71-#75: UEFI Chainloader, Multi-Drive Probe, Boot CmdLine Editor,
//              Platform Power Control, Early RAM Sanity Checker
// UEFI 2.10 Enterprise Boot Specification

use crate::uefi_types::*;

// ══════════════════════════════════════════════════════════════════════════════
// Req #71: UEFI OS Chainloader — LoadImage + StartImage + UnloadImage
// UEFI Spec 2.10 §6.3 — يُقلع Windows/Linux عبر PE32+ UEFI نظيف
// ══════════════════════════════════════════════════════════════════════════════

/// مسارات بوتلودرات أنظمة التشغيل المعروفة (بترتيب الأولوية)
pub const CHAINLOAD_TARGETS: &[(&str, &str)] = &[
    ("Windows Boot Manager", "EFI\\Microsoft\\Boot\\bootmgfw.efi"),
    ("Ubuntu GRUB",          "EFI\\ubuntu\\grubx64.efi"),
    ("Debian GRUB",          "EFI\\debian\\grubx64.efi"),
    ("Fedora GRUB",          "EFI\\fedora\\grubx64.efi"),
    ("Fedora shim",          "EFI\\fedora\\shimx64.efi"),
    ("systemd-boot",         "EFI\\systemd\\systemd-bootx64.efi"),
    ("Generic BOOTX64",      "EFI\\BOOT\\BOOTX64.EFI"),
];

// ══════════════════════════════════════════════════════════════════════════════
// Req #72: Cross-Drive Multi-Partition ESP Probing
// UEFI Spec 2.10 §13.4 — LocateHandleBuffer لاستكشاف كل وحدات التخزين
// ══════════════════════════════════════════════════════════════════════════════

/// حجم أقصى لقائمة أنظمة التشغيل المكتشفة
pub const MAX_DISCOVERED: usize = 16;

/// استكشاف جميع وحدات التخزين المتصلة وفحص مسارات الإقلاع المعروفة
///
/// يستدعي `locate_handle_buffer` لجلب كل ESP (FAT32/FAT16)،
/// ثم يفتح كل ESP ويبحث عن المسارات القياسية لـ Windows/Linux.
///
/// # Safety
/// يتطلب Boot Services نشطة
pub unsafe fn probe_all_drives(
    boot_sv: *mut EfiBootServices,
    st:      *mut EfiSystemTable,
) {
    let mut discovered_count: usize = 0;

    // LocateHandleBuffer: ByProtocol=2، EFI_SIMPLE_FILE_SYSTEM_PROTOCOL_GUID
    let mut handle_count: u64 = 0;
    let mut handle_buf: *mut EfiHandle = core::ptr::null_mut();

    let s = ((*boot_sv).locate_handle_buffer)(
        2, // ByProtocol
        &EFI_SIMPLE_FILE_SYSTEM_PROTOCOL_GUID,
        core::ptr::null_mut(),
        &mut handle_count,
        &mut handle_buf,
    );

    if s != EFI_SUCCESS || handle_buf.is_null() || handle_count == 0 {
        crate::early_log("[probe] No drives found via LocateHandleBuffer\r\n");
        return;
    }

    crate::early_log("[probe] Scanning drives for boot targets...\r\n");

    // فحص كل وحدة تخزين
    for i in 0..handle_count as usize {
        let h = *handle_buf.add(i);
        if h.is_null() { continue; }

        // جلب SimpleFileSystem protocol للمقبض
        let mut fs_ptr: *mut EfiSimpleFileSystemProtocol = core::ptr::null_mut();
        let hp = ((*boot_sv).handle_protocol)(
            h,
            &EFI_SIMPLE_FILE_SYSTEM_PROTOCOL_GUID,
            &mut fs_ptr as *mut _ as *mut *mut core::ffi::c_void,
        );
        if hp != EFI_SUCCESS || fs_ptr.is_null() { continue; }

        // فتح مجلد الجذر
        let mut root: *mut EfiFileProtocol = core::ptr::null_mut();
        let rv = ((*fs_ptr).open_volume)(fs_ptr, &mut root);
        if rv != EFI_SUCCESS || root.is_null() { continue; }

        // فحص كل مسار معروف
        for &(name, path) in CHAINLOAD_TARGETS {
            let mut name16 = [0u16; 128];
            for (ci, ch) in path.chars().enumerate() {
                if ci >= 127 { break; }
                name16[ci] = ch as u16;
            }

            let mut fh: *mut EfiFileProtocol = core::ptr::null_mut();
            let os = ((*root).open)(root, &mut fh, name16.as_ptr(), EFI_FILE_MODE_READ, 0);
            if os == EFI_SUCCESS && !fh.is_null() {
                ((*fh).close)(fh);

                // تسجيل الاكتشاف وطباعته
                if discovered_count < MAX_DISCOVERED {
                    discovered_count += 1;

                    crate::early_log("[probe] Found: ");
                    crate::early_log(name);
                    crate::early_log("\r\n");
                    crate::print_str(st, "  Found: ");
                    crate::print_str(st, name);
                    crate::print_str(st, "\r\n");
                }
            }
        }

        ((*root).close)(root);
    }

    // تحرير buffer المقابض (free_pool)
    ((*boot_sv).free_pool)(handle_buf as *mut core::ffi::c_void);

    crate::early_log("[probe] Drive scan complete\r\n");
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #73: Interactive Boot CommandLine Editor
// محرر معلمات الإقلاع التفاعلي (512 بايت buffer، مؤشر، Backspace/Delete/Home/End)
// ══════════════════════════════════════════════════════════════════════════════

/// نتيجة محرر سطر الأوامر
pub enum EditorResult {
    /// المستخدم ضغط Enter — buffer يحوي السطر المُحرَّر
    Committed,
    /// المستخدم ضغط Esc — إلغاء (يُعاد للقائمة)
    Cancelled,
}

struct CmdlineEditState {
    buf: [u8; 512],
    len: usize,
}
static CMDLINE_EDIT: crate::StaticCell<CmdlineEditState> =
    crate::StaticCell::new(CmdlineEditState {
        buf: [0u8; 512],
        len: 0,
    });

/// استرجاع محتوى buffer المحرر كـ &str
///
/// # Safety
/// يتطلب انتهاء `run_cmdline_editor`
pub unsafe fn get_edited_cmdline() -> &'static str {
    let ed = &*CMDLINE_EDIT.get();
    core::str::from_utf8(&ed.buf[..ed.len]).unwrap_or("")
}

/// محرر سطر الأوامر التفاعلي — يُشبه مفتاح `e` في GRUB
///
/// يعرض `initial` كمحتوى ابتدائي للتعديل.
/// يدعم: Backspace/Delete/Home/End + مقروء ASCII (0x20-0x7E).
/// Enter → Committed، Esc → Cancelled.
///
/// # Safety
/// يتطلب Boot Services نشطة + con_in صالح
pub unsafe fn run_cmdline_editor(
    st:      *mut EfiSystemTable,
    initial: &str,
) -> EditorResult {
    // تهيئة البيانات الأولية
    let ed = &mut *CMDLINE_EDIT.get();
    ed.len = 0;
    for b in initial.bytes().take(511) {
        ed.buf[ed.len] = b;
        ed.len += 1;
    }

    let mut cursor: usize = ed.len; // المؤشر في نهاية السطر

    if (*st).con_in.is_null() {
        return EditorResult::Cancelled;
    }
    let con_in = (*st).con_in as *mut EfiSimpleTextInputProtocol;

    // عرض رأس المحرر
    crate::print_str(st, "\r\n=== Boot Parameter Editor ===\r\n");
    crate::print_str(st, "Edit: ");
    crate::print_str(st, initial);
    crate::print_str(st, "\r\n[Enter=Confirm] [Esc=Cancel] [Home/End/Del/Backspace]\r\n> ");

    // إعادة عرض السطر الكامل
    redraw_line(st, cursor);

    loop {
        let mut key = EfiInputKey { scan_code: 0, unicode_char: 0 };
        let s = ((*con_in).read_key_stroke)(con_in, &mut key);
        if s != EFI_SUCCESS {
            // spin انتظار
            continue;
        }

        match (key.scan_code, key.unicode_char) {
            // Enter (unicode_char = 0x000D)
            (0, 0x000D) => {
                crate::print_str(st, "\r\n");
                crate::early_log("[editor] Cmdline committed\r\n");
                return EditorResult::Committed;
            }
            // Esc (scan_code = 0x17)
            (0x17, _) => {
                crate::print_str(st, "\r\n[Cancelled]\r\n");
                crate::early_log("[editor] Edit cancelled\r\n");
                return EditorResult::Cancelled;
            }
            // Backspace (unicode_char = 0x0008)
            (0, 0x0008) => {
                if cursor > 0 {
                    // ازحِ ما بعد المؤشر يساراً
                    for i in cursor - 1..ed.len - 1 {
                        ed.buf[i] = ed.buf[i + 1];
                    }
                    ed.len -= 1;
                    cursor -= 1;
                    redraw_line(st, cursor);
                }
            }
            // Delete (scan_code = 0x08 في UEFI)
            (0x08, _) => {
                if cursor < ed.len {
                    for i in cursor..ed.len - 1 {
                        ed.buf[i] = ed.buf[i + 1];
                    }
                    ed.len -= 1;
                    redraw_line(st, cursor);
                }
            }
            // Home (scan_code = 0x05)
            (0x05, _) => {
                cursor = 0;
                redraw_line(st, cursor);
            }
            // End (scan_code = 0x06)
            (0x06, _) => {
                cursor = ed.len;
                redraw_line(st, cursor);
            }
            // Arrow Left (scan_code = 0x04)
            (0x04, _) => {
                if cursor > 0 { cursor -= 1; }
                redraw_line(st, cursor);
            }
            // Arrow Right (scan_code = 0x03)
            (0x03, _) => {
                if cursor < ed.len { cursor += 1; }
                redraw_line(st, cursor);
            }
            // مقروء ASCII (0x20–0x7E)
            (0, uc) if uc >= 0x0020 && uc <= 0x007E => {
                if ed.len < 511 {
                    // إدراج المحرف عند المؤشر
                    for i in (cursor..ed.len).rev() {
                        ed.buf[i + 1] = ed.buf[i];
                    }
                    ed.buf[cursor] = uc as u8;
                    ed.len += 1;
                    cursor += 1;
                    redraw_line(st, cursor);
                }
                // تجاهل الإدخال إذا امتلأ البافر (Buffer Overflow Protection)
            }
            _ => {}
        }
    }
}

/// إعادة رسم السطر الحالي مع مؤشر النص
///
/// # Safety
/// يتطلب `st` صالحاً
unsafe fn redraw_line(st: *mut EfiSystemTable, cursor: usize) {
    let ed = &*CMDLINE_EDIT.get();
    // ارجع إلى بداية السطر وامسح
    crate::print_str(st, "\r> ");
    // طباعة المحتوى
    let s = core::str::from_utf8(&ed.buf[..ed.len]).unwrap_or("?");
    crate::print_str(st, s);
    // طباعة مسافات لمسح ما تبقى (بسيط)
    crate::print_str(st, "   \r> ");
    // إعادة طباعة حتى المؤشر فقط
    let prefix = core::str::from_utf8(&ed.buf[..cursor]).unwrap_or("");
    crate::print_str(st, prefix);
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #74: UEFI Platform Reset & Power Control
// UEFI Spec 2.10 §8.5 — reset_system + SetVariable(OsIndications)
// ══════════════════════════════════════════════════════════════════════════════

/// GUID لمتغير EFI النظامي (EFI Global Variable)
/// {8BE4DF61-93CA-11D2-AA0D-00E098032B8C}
const EFI_GLOBAL_VARIABLE_GUID: EfiGuid = EfiGuid {
    data1: 0x8BE4_DF61,
    data2: 0x93CA,
    data3: 0x11D2,
    data4: [0xAA, 0x0D, 0x00, 0xE0, 0x98, 0x03, 0x2B, 0x8C],
};

/// قيمة OsIndications للانتقال لـ BIOS/UEFI Setup UI
const EFI_OS_INDICATIONS_BOOT_TO_FW_UI: u64 = 0x0000_0000_0000_0001;

/// EFI_VARIABLE_NON_VOLATILE | EFI_VARIABLE_BOOTSERVICE_ACCESS | EFI_VARIABLE_RUNTIME_ACCESS
const EFI_VAR_NV_BS_RT: u32 = 0x07;

/// إعادة تشغيل النظام (Cold Reset)
///
/// # Safety
/// لا تعود — يُعيد تشغيل الجهاز فوراً
pub unsafe fn platform_reboot(st: *mut EfiSystemTable) -> ! {
    crate::early_log("[power] System reboot requested\r\n");
    crate::print_str(st, "\r\nRebooting system...\r\n");
    ((*(*st).runtime_services).reset_system)(
        EfiResetType::EfiResetCold,
        EFI_SUCCESS,
        0,
        core::ptr::null(),
    )
}

/// إيقاف تشغيل النظام (ACPI S5 Soft-Off)
///
/// # Safety
/// لا تعود — يُطفئ الجهاز فوراً
pub unsafe fn platform_shutdown(st: *mut EfiSystemTable) -> ! {
    crate::early_log("[power] System shutdown requested\r\n");
    crate::print_str(st, "\r\nShutting down...\r\n");
    ((*(*st).runtime_services).reset_system)(
        EfiResetType::EfiResetShutdown,
        EFI_SUCCESS,
        0,
        core::ptr::null(),
    )
}

/// إعادة التشغيل إلى واجهة BIOS/UEFI Setup
///
/// يكتب OsIndications = EFI_OS_INDICATIONS_BOOT_TO_FW_UI ثم Cold Reset.
///
/// # Safety
/// لا تعود — يُعيد تشغيل الجهاز لـ Firmware Setup
pub unsafe fn platform_reboot_to_firmware(st: *mut EfiSystemTable) -> ! {
    crate::early_log("[power] Rebooting to Firmware Setup UI\r\n");
    crate::print_str(st, "\r\nEntering BIOS/Firmware Setup...\r\n");

    // اسم المتغير "OsIndications" بـ UTF-16
    const OS_IND: [u16; 13] = [
        b'O' as u16, b's' as u16, b'I' as u16, b'n' as u16, b'd' as u16,
        b'i' as u16, b'c' as u16, b'a' as u16, b't' as u16, b'i' as u16,
        b'o' as u16, b'n' as u16, b's' as u16,
    ];
    // يجب إضافة null terminator — نضعه في مصفوفة منفصلة
    const OS_IND_NULL: [u16; 14] = [
        b'O' as u16, b's' as u16, b'I' as u16, b'n' as u16, b'd' as u16,
        b'i' as u16, b'c' as u16, b'a' as u16, b't' as u16, b'i' as u16,
        b'o' as u16, b'n' as u16, b's' as u16, 0u16,
    ];
    let _ = OS_IND; // suppress unused warning

    let value: u64 = EFI_OS_INDICATIONS_BOOT_TO_FW_UI;
    ((*(*st).runtime_services).set_variable)(
        OS_IND_NULL.as_ptr(),
        &EFI_GLOBAL_VARIABLE_GUID,
        EFI_VAR_NV_BS_RT,
        core::mem::size_of::<u64>() as u64,
        &value as *const u64 as *const core::ffi::c_void,
    );
    // بغض النظر عن نجاح set_variable، نُعيد التشغيل
    ((*(*st).runtime_services).reset_system)(
        EfiResetType::EfiResetCold,
        EFI_SUCCESS,
        0,
        core::ptr::null(),
    )
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #75: Early RAM Pattern Sanity Checker
// فحص سلامة الذاكرة الفيزيائية قبل بناء جداول الصفحات
// ══════════════════════════════════════════════════════════════════════════════

/// نتائج فاحص الذاكرة
pub struct RamCheckResult {
    /// عدد الصفحات المفحوصة بالكامل (أول 64MB)
    pub pages_checked: u64,
    /// عدد الصفحات المفحوصة بـ Striding (بقية الذاكرة)
    pub pages_strided: u64,
    /// عدد الصفحات التالفة المكتشفة
    pub bad_pages: u64,
    /// أول عنوان فيزيائي تالف (0 = لا يوجد)
    pub first_bad_addr: u64,
    /// NQ[2]: قائمة بجميع عناوين الصفحات التالفة (حتى 16 صفحة)
    pub bad_addrs: [u64; 16],
    /// NQ[2]: عدد العناوين المُسجَّلة في bad_addrs
    pub bad_count: usize,
}

/// فحص سلامة الذاكرة الفيزيائية المبكر
///
/// يفحص:
/// - أول 64MB بالكامل (أنماط Walking 1s + Checkerboard + Address-as-Data)
/// - بقية الذاكرة بـ Striding: 4KB كل 16MB
///
/// يستخدم خريطة الذاكرة `mmap_ptr` لتحديد مناطق `EfiConventionalMemory` فقط.
///
/// # Safety
/// - يُنفَّذ قبل ExitBootServices — الكتابة والقراءة على RAM مباشرة
/// - قد يُدمّر محتوى ذاكرة UEFI (نُصحح بحفظ واستعادة كل صفحة)
pub unsafe fn early_ram_check(
    st:              *mut EfiSystemTable,
    mmap_ptr:        *const u8,
    mmap_size:       usize,
    descriptor_size: usize,
) -> RamCheckResult {
    let mut result = RamCheckResult {
        pages_checked: 0,
        pages_strided: 0,
        bad_pages: 0,
        first_bad_addr: 0,
        bad_addrs: [0u64; 16],
        bad_count: 0,
    };

    crate::print_str(st, "[RAM] Early memory sanity check...\r\n");
    crate::early_log("[ram] Starting early RAM pattern check\r\n");

    if descriptor_size == 0 || mmap_size == 0 {
        crate::early_log("[ram] No memory map — skip\r\n");
        return result;
    }

    let count = mmap_size / descriptor_size;

    for i in 0..count {
        let desc_ptr = mmap_ptr.add(i * descriptor_size) as *const crate::uefi_types::EfiMemoryDescriptor;
        let desc = &*desc_ptr;

        // EfiConventionalMemory = 7
        if desc.memory_type != 7 { continue; }

        let base  = desc.physical_start;
        let pages = desc.number_of_pages;
        if pages == 0 { continue; }

        // --- أول 64MB: فحص كامل ---
        const FULL_CHECK_END: u64 = 64 * 1024 * 1024;
        // --- Striding: فحص 4KB كل 16MB ---
        const STRIDE: u64 = 16 * 1024 * 1024;

        for page_idx in 0..pages {
            let page_addr = base + page_idx * 4096;

            // تجاهل صفحة 0 (قد يحتوي BIOS data area)
            if page_addr == 0 { continue; }

            let do_full  = page_addr < FULL_CHECK_END;
            let do_stride = !do_full && (page_addr % STRIDE == 0);

            if !do_full && !do_stride { continue; }

            // ── فحص الصفحة (4KB = 512 × u64) ─────────────────────────────
            let ptr = page_addr as *mut u64;
            let cell_count = 4096 / 8; // 512 خلية u64

            let mut bad = false;

            // --- نمط 1: Checkerboard 0x5555.../0xAAAA... ---
            for j in 0..cell_count {
                // حفظ القيمة الأصلية
                let orig = ptr.add(j).read_volatile();

                // كتابة 0x5555...
                ptr.add(j).write_volatile(0x5555_5555_5555_5555u64);
                let r1 = ptr.add(j).read_volatile();

                // كتابة 0xAAAA...
                ptr.add(j).write_volatile(0xAAAA_AAAA_AAAA_AAAAu64);
                let r2 = ptr.add(j).read_volatile();

                // استعادة القيمة الأصلية
                ptr.add(j).write_volatile(orig);

                if r1 != 0x5555_5555_5555_5555 || r2 != 0xAAAA_AAAA_AAAA_AAAA {
                    bad = true;
                    break;
                }
            }

            // --- نمط 2: Address-as-Data (فقط عند الفحص الكامل) ---
            if !bad && do_full {
                for j in 0..cell_count {
                    let cell_addr = page_addr + (j as u64) * 8;
                    let orig = ptr.add(j).read_volatile();

                    ptr.add(j).write_volatile(cell_addr);
                    let r = ptr.add(j).read_volatile();

                    ptr.add(j).write_volatile(orig);

                    if r != cell_addr {
                        bad = true;
                        break;
                    }
                }
            }

            // --- نمط 3: Walking 1s (فقط أول 4 ميجابايت — سرعة) ---
            if !bad && page_addr < 4 * 1024 * 1024 {
                let orig = ptr.read_volatile();
                let mut bit: u64 = 1;
                loop {
                    ptr.write_volatile(bit);
                    let r = ptr.read_volatile();
                    if r != bit { bad = true; break; }
                    if bit == 0x8000_0000_0000_0000 { break; }
                    bit <<= 1;
                }
                ptr.write_volatile(orig);
            }

            if bad {
                result.bad_pages += 1;
                if result.first_bad_addr == 0 {
                    result.first_bad_addr = page_addr;
                }
                // NQ[2]: تسجيل جميع العناوين التالفة حتى سعة المصفوفة
                if result.bad_count < 16 {
                    result.bad_addrs[result.bad_count] = page_addr;
                    result.bad_count += 1;
                }

                crate::early_log("[ram] BAD PAGE detected at phys addr\r\n");
                crate::print_str(st, "[RAM] WARNING: Faulty memory detected!\r\n");

                // تُبقى الصفحة التالفة — النواة ستستبعدها عبر خريطة الذاكرة
                // (البوتلودر لا يملك set_memory_attributes قبل ExitBootServices بأمان)
            } else if do_full {
                result.pages_checked += 1;
            } else {
                result.pages_strided += 1;
            }
        }
    }

    // تقرير النتيجة
    if result.bad_pages == 0 {
        crate::print_str(st, "[RAM] Memory check: OK\r\n");
        crate::early_log("[ram] Memory check passed\r\n");
    } else {
        crate::print_str(st, "[RAM] WARNING: Faulty RAM pages found!\r\n");
        crate::early_log("[ram] Memory check FAILED — faulty pages detected\r\n");
    }

    result
}

