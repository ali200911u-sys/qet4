// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// bootloader/src/main.rs
//
// UEFI Bootloader للـ Qet4 Microkernel
// نقطة الدخول: efi_main (يُستدعى من UEFI Firmware)
//
// تسلسل العمل:
// [1] جلب Framebuffer عبر GOP           (قبل ExitBootServices)
// [2] قراءة ACPI RSDP من Config Table   (قبل ExitBootServices)
// [3] فتح ESP وتحميل qet4.elf           (قبل ExitBootServices)
// [4] جلب Memory Map                    (قبل ExitBootServices)
// [5] ExitBootServices ← نقطة اللاعودة
// [6] تحويل Memory Map → BootInfo       (بعد ExitBootServices)
// [7] القفز إلى kernel_main_uefi        (بعد ExitBootServices)

#![no_std]
#![no_main]
// naked_functions مستقرة منذ 1.88.0 — لا نحتاج feature flag

mod arch;
mod boot_info;
mod elf;
mod gop;
mod mmap;
mod req66_70;
mod req71_75;
mod req76_80;
mod req81_85;
mod uefi_types;

use boot_info::{BootInfo, BootloaderKind};
use req66_70::{
    display_interactive_boot_menu,
    measure_kernel_with_digest,
    query_mp_services,
    verify_kernel_digests,
};
use req71_75::{
    early_ram_check,
    probe_all_drives,
};
use req76_80::{
    apply_kaslr_slide,
    draw_bootsplash,
    fill_boot_info_smbios,
    generate_kaslr_slides,
    probe_bgrt,
    read_smbios_info,
    serial_init_com2,
    update_progress_bar,
};
use req81_85::{
    arabic_boot_menu,
    check_secure_boot_with_digest,
    embedded_approved_kernel_hash,
    fill_boot_info_ramdisk,
    halt_security_violation,
    load_ramdisk,
    nvram_register_qos_boot_entry,
    watchdog_arm,
    watchdog_disarm,
    SecureBootResult,
};
use uefi_types::*;

use core::cell::UnsafeCell;

pub(crate) struct StaticCell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for StaticCell<T> {}
impl<T> StaticCell<T> {
    pub(crate) const fn new(val: T) -> Self { Self(UnsafeCell::new(val)) }
    #[inline(always)]
    pub(crate) fn get(&self) -> *mut T { self.0.get() }
}

static BOOT_INFO: StaticCell<BootInfo> = StaticCell::new(BootInfo::empty());

/// مكدس ابتدائي للنواة — 64KB مُحاذى لـ 16 bytes
#[repr(C, align(16))]
struct AlignedStack([u8; 64 * 1024]);
static KERNEL_STACK: StaticCell<AlignedStack> = StaticCell::new(AlignedStack([0u8; 64 * 1024]));

// ── Buffer لخريطة الذاكرة ────────────────────────────────────────────────
// نحجز 64KB لخريطة الذاكرة — كافٍ لـ ~500 entry
// static لنضمن بقاءه بعد ExitBootServices
const MMAP_BUFFER_SIZE: usize = 64 * 1024;
static MMAP_BUFFER: StaticCell<[u8; MMAP_BUFFER_SIZE]> = StaticCell::new([0u8; MMAP_BUFFER_SIZE]);

// ── Req #55: Persistent Boot Diagnostic Log ──────────────────────────────────
struct BootLogState {
    buffer: [u8; 8192],
    len: usize,
}
static BOOT_LOG: StaticCell<BootLogState> = StaticCell::new(BootLogState {
    buffer: [0u8; 8192],
    len: 0,
});

/// كتابة رسالة في سجل الإقلاع المبكر (يراكم الرسائل حتى يمتلئ البافر)
pub(crate) fn early_log(msg: &str) {
    unsafe {
        // SAFETY: BOOT_LOG يُعدَّل حصراً من early_log فقط.
        // البوتلودر single-threaded (UEFI pre-ExitBootServices) — لا data race ممكنة.
        let log = &mut *BOOT_LOG.get();
        let avail = log.buffer.len().saturating_sub(log.len);
        let bytes = msg.as_bytes();
        let to_copy = bytes.len().min(avail);
        if to_copy > 0 {
            log.buffer[log.len..log.len + to_copy]
                .copy_from_slice(&bytes[..to_copy]);
            log.len += to_copy;
        }
    }
}

/// كتابة سجل الإقلاع + رسالة الخطأ الفادح إلى ملف `\EFI\qet4\boot.log` على ESP
///
/// # Safety
/// يتطلب UEFI Boot Services نشطة + root صالح
unsafe fn flush_panic_log_to_esp(root: *mut EfiFileProtocol, fatal_err: &str) {
    // بناء اسم الملف `EFI\qet4\boot.log` كـ UTF-16
    let log_path = "EFI\\qet4\\boot.log";
    let mut path16 = [0u16; 64];
    for (i, ch) in log_path.chars().enumerate() {
        if i >= 63 { break; }
        path16[i] = ch as u16;
    }

    // EFI_FILE_MODE_READ | EFI_FILE_MODE_WRITE | EFI_FILE_MODE_CREATE = 0x8000000000000003
    let mode_rwc: u64 = 0x8000_0000_0000_0003;
    let mut fh: *mut EfiFileProtocol = core::ptr::null_mut();
    let s = ((*root).open)(root, &mut fh, path16.as_ptr(), mode_rwc, 0);
    if s != EFI_SUCCESS || fh.is_null() {
        return; // لا يمكن الكتابة — نستمر في halt
    }

    // كتابة السجل المتراكم
    let log = &mut *BOOT_LOG.get();
    if log.len > 0 {
        let mut sz = log.len as u64;
        ((*fh).write)(fh, &mut sz, log.buffer.as_mut_ptr() as *mut core::ffi::c_void);
    }
    // كتابة رسالة الخطأ الفادح
    let ferr = fatal_err.as_bytes();
    let mut fsz = ferr.len() as u64;
    if fsz > 0 {
        ((*fh).write)(fh, &mut fsz, ferr.as_ptr() as *mut core::ffi::c_void);
    }
    ((*fh).flush)(fh);
    ((*fh).close)(fh);
}

// ── نقطة الدخول UEFI ─────────────────────────────────────────────────────

/// نقطة الدخول من UEFI Firmware
///
/// UEFI يستدعيها بـ:
///   image_handle : handle للـ EFI image الحالي (البوتلودر نفسه)
///   system_table : مؤشر لـ EFI System Table
///
/// يجب أن تُسجَّل باسم `efi_main` وبـ calling convention `efiapi`
#[no_mangle]
pub unsafe extern "efiapi" fn efi_main(
    image_handle: EfiHandle,
    system_table: *mut EfiSystemTable,
) -> EfiStatus {
    // SAFETY: system_table وimage_handle يُمرَّران من firmware UEFI وفق مواصفة UEFI §4.1.
    boot_main(image_handle, system_table)
}

// [Issue-5 Note]: boot_main لا تزال unsafe fn لأن:
// 1. كل body يتعامل مع raw UEFI pointers تُمرَّر من firmware.
// 2. الحل المثالي (تقسيمها لدوال safe + unsafe blocks صغيرة) يستلزم refactor كبير للتوقيعات.
// 3. كل استدعاء unsafe حرج موثَّق بـ // SAFETY: أدناه.
unsafe fn boot_main(
    image_handle: EfiHandle,
    st:           *mut EfiSystemTable,
) -> EfiStatus {
    // SAFETY: st مؤشر صالح من firmware — تحقق UEFI §7.2 يضمن boot_services != NULL.
    let boot_sv = (*st).boot_services;

    // ── [0] تهيئة Serial للتشخيص في QEMU ────────────────────────────────
    arch::serial_init();
    // ── Req #78: COM2 Fallback Serial Mirror ────────────────────────────
    serial_init_com2();
    early_log("Qet4 UEFI Bootloader v0.1\r\n");
    serial_print("Qet4 UEFI Bootloader v0.1\r\n");

    // ── Req #81: تسليح حارس الجمود العتادي (5 دقائق) ────────────────────
    watchdog_arm(boot_sv);

    // ── Req #54: CPU Pre-Flight Verification عبر arch contract ────────────
    let max_phy_addr = match arch::verify_cpu_preflight() {
        Ok(pa) => {
            early_log("[boot] CPU pre-flight: OK\r\n");
            serial_print("[boot] CPU pre-flight: OK\r\n");
            pa
        }
        Err(msg) => {
            serial_print("FATAL: CPU not supported: ");
            serial_print(msg);
            serial_print("\r\n");
            early_log("FATAL: CPU not supported: ");
            early_log(msg);
            early_log("\r\n");
            halt();
        }
    };

    // ── [1] طباعة مبكرة ─────────────────────────────────────────────────
    print_str(st, "Qet4 UEFI Bootloader v0.1\r\n");
    print_str(st, "Loading kernel...\r\n");
    early_log("Loading kernel...\r\n");

    let boot_info = BOOT_INFO.get();

    // تخزين max_phy_addr في BootInfo (Req #54)
    (*boot_info).max_phy_addr = max_phy_addr;

    // ── [2] جلب Framebuffer (GOP) ────────────────────────────────────────
    early_log("[1/5] Initializing GOP framebuffer...\r\n");
    print_str(st, "[1/5] Initializing GOP framebuffer...\r\n");
    if let Some(fb) = gop::locate_framebuffer(boot_sv) {
        (*boot_info).set_framebuffer(fb);
        early_log("      GOP: OK\r\n");
        print_str(st, "      GOP: OK\r\n");
    } else {
        early_log("      GOP: not found (headless mode)\r\n");
        print_str(st, "      GOP: not found (headless mode)\r\n");
    }

    // ── Req #76: Bootsplash (رسم فور اكتشاف الشاشة) ─────────────────────
    if (*boot_info).fb_present != 0 {
        let fb = &(*boot_info).fb;
        draw_bootsplash(fb.phys_base, fb.pitch, fb.width, fb.height);
        update_progress_bar(fb.phys_base, fb.pitch, fb.width, fb.height, 10);
    }

    // ── Req #69 + Req #85: قائمة الإقلاع [Issue-4 Fix] ───────────────────
    // [Issue-4]: دمج القائمتين — قائمة واحدة فقط، والاختيار مربوط فعلياً.
    // إذا توفّر GOP Framebuffer → القائمة العربية (RTL) مع stall
    // وإلا → القائمة النصية مع stall
    // probe_all_drives فقط في وضع Diagnostics (خيار 2)
    let boot_choice_idx: usize = if (*boot_info).fb_present != 0 {
        let fb = &(*boot_info).fb;
        arabic_boot_menu(
            st,
            boot_sv,
            fb.phys_base, fb.pitch, fb.width, fb.height,
        )
    } else {
        // القائمة النصية — BootChoice → index (Normal=0, SafeMode=1, VerboseDebug=2)
        let bc = display_interactive_boot_menu(st, boot_sv);
        match bc {
            req66_70::BootChoice::Normal       => 0,
            req66_70::BootChoice::SafeMode     => 1,
            req66_70::BootChoice::VerboseDebug => 2,
        }
    };
    // 0=إقلاع عادي, 1=أمان, 2=تشخيص, 3=محرر, 4=إعادة, 5=إيقاف, 6=BIOS
    early_log("[menu] boot_choice_idx selected\r\n");

    // ── [Issue-4 Fix]: معالجة خيارات القائمة قبل الإقلاع ─────────────────
    // 0=إقلاع عادي (يمر مباشرة), 1=أمان (cmdline مُقيَّد), 2=تشخيص,
    // 3=محرر cmdline, 4=إعادة تشغيل, 5=إيقاف, 6=تسجيل BIOS+إعادة
    match boot_choice_idx {
        1 => {
            // Safe Mode: تُضبط راية آمنة في BootInfo لتُقيِّد تحميل الوحدات
            early_log("[menu] Safe Mode selected — restricting boot\r\n");
            (*boot_info).cmdline_addr = 0; // تجاهل أي cmdline مخصص
        }
        3 => {
            // محرر Cmdline التفاعلي
            early_log("[menu] Cmdline editor selected\r\n");
            // SAFETY: st وboot_sv صالحان وBoot Services نشطة
            if matches!(req71_75::run_cmdline_editor(st, ""), req71_75::EditorResult::Committed) {
                let edited = req71_75::get_edited_cmdline();
                apply_custom_cmdline(edited, &mut *boot_info);
            }
        }
        4 => {
            // إعادة التشغيل
            early_log("[menu] Reboot selected\r\n");
            // SAFETY: st صالح وBoot Services نشطة
            req71_75::platform_reboot(st);
            // platform_reboot → ! لا عودة
        }
        5 => {
            // إيقاف التشغيل
            early_log("[menu] Shutdown selected\r\n");
            // SAFETY: st صالح وBoot Services نشطة
            req71_75::platform_shutdown(st);
            // platform_shutdown → ! لا عودة
        }
        6 => {
            // تسجيل QOS في NVRAM ثم إعادة التشغيل لإعدادات UEFI
            early_log("[menu] Register in BIOS selected\r\n");
            // NVRAM: سيُعالَج لاحقاً عند boot_choice_idx == 6 أدناه
        }
        _ => {} // 0 = Normal Boot, 2 = Diagnostics (يُعالَج أدناه)
    }

    // ── Req #72: استكشاف وحدات التخزين — فقط في وضع Diagnostics ─────────
    if boot_choice_idx == 2 {
        early_log("[72] Diagnostics mode: probing all drives...\r\n");
        print_str(st, "[72] Scanning drives...\r\n");
        probe_all_drives(boot_sv, st);
    }

    // ── [3] قراءة ACPI RSDP + DeviceTree (FDT/DTB) ───────────────────────
    early_log("[2/5] Finding ACPI RSDP / DTB...\r\n");
    print_str(st, "[2/5] Finding ACPI RSDP / DTB...\r\n");
    (*boot_info).acpi_rsdp = find_acpi_rsdp_hardened(st);
    (*boot_info).dtb_phys  = find_dtb_table(st);
    (*boot_info).set_bootloader_kind(BootloaderKind::Uefi);
    if (*boot_info).acpi_rsdp != 0 {
        early_log("      RSDP: found\r\n");
        print_str(st, "      RSDP: found\r\n");
    } else if (*boot_info).dtb_phys != 0 {
        early_log("      DTB/FDT: found\r\n");
        print_str(st, "      DTB/FDT: found\r\n");
    } else {
        early_log("      RSDP/DTB: not found\r\n");
        print_str(st, "      RSDP/DTB: not found\r\n");
    }

    // ── Req #77: BGRT probe (بعد RSDP) ───────────────────────────────────
    let _bgrt = probe_bgrt((*boot_info).acpi_rsdp);

    // ── Req #79: SMBIOS بعد ACPI ──────────────────────────────────────────
    early_log("[3] Reading SMBIOS hardware identity...\r\n");
    let smbios_info = read_smbios_info(st);
    fill_boot_info_smbios(&mut *boot_info, &smbios_info);
    if (*boot_info).fb_present != 0 {
        let fb = &(*boot_info).fb;
        update_progress_bar(fb.phys_base, fb.pitch, fb.width, fb.height, 30);
    }

    // ── Req #80: KASLR — توليد إزاحتي الفيزيائي والافتراضي قبل تحميل الكرنل ──
    early_log("[kaslr] Generating KASLR slides (phys + virt)...\r\n");
    let kaslr_slides = generate_kaslr_slides(boot_sv);
    apply_kaslr_slide(&mut *boot_info, kaslr_slides.phys_slide);

    // ── [4] تحميل kernel ELF من ESP ──────────────────────────────────────
    print_str(st, "[3/5] Loading qet4.elf...\r\n");

    // فتح Simple File System Protocol
    let mut fs_ptr: *mut EfiSimpleFileSystemProtocol = core::ptr::null_mut();
    let fs_status = ((*boot_sv).locate_protocol)(
        &EFI_SIMPLE_FILE_SYSTEM_PROTOCOL_GUID,
        core::ptr::null_mut(),
        &mut fs_ptr as *mut _ as *mut *mut core::ffi::c_void,
    );
    if fs_status != EFI_SUCCESS || fs_ptr.is_null() {
        print_str(st, "FATAL: SimpleFileSystem not found!\r\n");
        halt();
    }

    // فتح مجلد الجذر في ESP
    let mut root: *mut EfiFileProtocol = core::ptr::null_mut();
    let root_status = ((*fs_ptr).open_volume)(fs_ptr, &mut root);
    if root_status != EFI_SUCCESS || root.is_null() {
        print_str(st, "FATAL: Cannot open ESP root!\r\n");
        halt();
    }

    // قراءة إعدادات التحقق والمسار من qet4.cfg (قبل تحميل الكرنل)
    let boot_cfg = match parse_boot_config(root) {
        Ok(cfg) => cfg,
        Err(msg) => {
            early_log("FATAL: Invalid qet4.cfg security configuration\r\n");
            flush_panic_log_to_esp(root, msg);
            print_str(st, "FATAL: qet4.cfg error: ");
            print_str_ascii(st, msg);
            print_str(st, "\r\n");
            halt_security_violation(st);
        }
    };

    // التحقق من توقيع Ed25519 لملف الإعدادات qet4.cfg إذا وُجد وكان المفتاح مدمجاً
    if let (Some(cfg_path), Some(pubkey)) = (boot_cfg.cfg_path, embedded_ed25519_pubkey()) {
        if let Err(msg) = elf::verify_file_ed25519(
            root,
            cfg_path,
            &["qet4.cfg.sig", "EFI\\qet4\\qet4.cfg.sig"],
            &pubkey,
            None,
        ) {
            flush_panic_log_to_esp(root, msg);
            serial_print("FATAL CONFIG SIGNATURE ERROR: ");
            serial_print(msg);
            serial_print("\r\n");
            halt_security_violation(st);
        }
        serial_print("[integrity] qet4.cfg Ed25519 signature verified OK\r\n");
    }

    // ── Req #46: تحميل الكرنل بمسارات بحث متعددة ────────────────────────
    early_log("[3/5] Loading qet4.elf...\r\n");
    print_str(st, "[3/5] Loading qet4.elf...\r\n");
    let (entry_point, loaded_kernel_path) = match locate_and_load_kernel(
        st, root, boot_sv, &boot_cfg, kaslr_slides.phys_slide, kaslr_slides.virt_slide,
    ) {
        Ok((addr, path)) => {
            let kstate = &*elf::LOADED_KERNEL.get();
            (*boot_info).kernel_phys_base = kstate.phys_base;
            (*boot_info).kernel_virt_base = kstate.virt_base_stored;
            (*boot_info).kernel_phys_span = kstate.phys_span;
            (*boot_info).kernel_file_size = kstate.file_size;
            {
                use boot_info::KernelSegment;
                let count = (kstate.seg_count as usize).min(8);
                (*boot_info).kernel_seg_count = count as u32;
                for i in 0..count {
                    (*boot_info).kernel_segments[i] = KernelSegment {
                        phys_base: kstate.segs_phys[i],
                        mem_size:  kstate.segs_size[i],
                        flags:     kstate.segs_flags[i],
                        _pad:      [0u8; 7],
                    };
                }
            }
            early_log("      ELF: loaded OK\r\n");
            print_str(st, "      ELF: loaded OK\r\n");
            serial_print("ELF: loaded OK\r\n");
            (addr, path)
        }
        Err(msg) => {
            early_log("FATAL: ELF load failed\r\n");
            flush_panic_log_to_esp(root, msg);
            print_str(st, "FATAL: ELF load failed: ");
            print_str_ascii(st, msg);
            print_str(st, "\r\n");
            serial_print("FATAL: ELF load failed: ");
            serial_print(msg);
            serial_print("\r\n");
            halt();
        }
    };

    // تحديث شريط التقدم بعد تحميل ELF (60%)
    if (*boot_info).fb_present != 0 {
        let fb = &(*boot_info).fb;
        update_progress_bar(fb.phys_base, fb.pitch, fb.width, fb.height, 60);
    }

    // ── Req #68 + Integrity + Ed25519: التحقق الكامل من الهاش والتوقيع الرقمي ──
    {
        let kstate = &*elf::LOADED_KERNEL.get();
        let file_sha: [u8; 32] = kstate.file_sha256;
        let file_crc: u32      = kstate.file_crc32;
        let embedded_sha       = embedded_approved_kernel_hash();
        match verify_kernel_digests(
            &file_sha,
            file_crc,
            embedded_sha.as_ref(),
            boot_cfg.expected_sha256.as_ref(),
            boot_cfg.expected_crc32,
            boot_cfg.strict_verify,
        ) {
            Ok(true) => {
                print_str(st, "      Integrity: verified OK\r\n");
                serial_print("[integrity] Kernel SHA-256/CRC32 verified OK\r\n");
            }
            Ok(false) => {
                serial_print("[integrity] No pinned hash configured (dev mode)\r\n");
            }
            Err(msg) => {
                flush_panic_log_to_esp(root, msg);
                serial_print("FATAL INTEGRITY ERROR: ");
                serial_print(msg);
                serial_print("\r\n");
                halt_security_violation(st);
            }
        }

        if let Some(pubkey) = embedded_ed25519_pubkey() {
            if let Err(msg) = elf::verify_file_ed25519(
                root,
                loaded_kernel_path,
                &["qet4.sig", "qet4.elf.sig", "EFI\\qet4\\qet4.sig"],
                &pubkey,
                boot_cfg.expected_ed25519_sig.as_ref(),
            ) {
                flush_panic_log_to_esp(root, msg);
                serial_print("FATAL ED25519 SIGNATURE ERROR: ");
                serial_print(msg);
                serial_print("\r\n");
                halt_security_violation(st);
            }
            print_str(st, "      Ed25519 Sig: verified OK\r\n");
            serial_print("[integrity] Kernel Ed25519 signature verified OK\r\n");
        } else if boot_cfg.strict_verify {
            flush_panic_log_to_esp(root, "STRICT_VERIFY without Ed25519 pubkey");
            halt_security_violation(st);
        }
    }

    // ── Req #84: Secure Boot — فحص حالة الأمان وهاش ملف النواة ──────────
    {
        let rt = (*st).runtime_services;
        // نستخدم file_sha256 المطابق لـ QET4_KERNEL_SHA256 المحسوب وقت البناء
        let sb_digest: [u8; 32] = (*elf::LOADED_KERNEL.get()).file_sha256;
        let sb_result = check_secure_boot_with_digest(rt, &sb_digest);
        if sb_result == SecureBootResult::Violation {
            halt_security_violation(st);
        }
    }

    // ── Req #47: استخراج وسائط الإقلاع من UEFI LoadOptions ──────────────
    extract_boot_cmdline(image_handle, boot_sv, &mut *boot_info);


    // ── [4b] تحميل initramfs من ESP (Req #31) ────────────────────────────
    print_str(st, "[3b] Loading initramfs.img...\r\n");
    // محاولة تحميل initramfs.img — اختياري، لا يوقف الإقلاع عند غيابه
    load_initramfs(st, root, boot_sv, &mut *boot_info);

    // تحديث شريط التقدم بعد initramfs (80%)
    if (*boot_info).fb_present != 0 {
        let fb = &(*boot_info).fb;
        update_progress_bar(fb.phys_base, fb.pitch, fb.width, fb.height, 80);
    }

    // ── Req #83: تحميل القرص الافتراضي (RAMDisk / Live ISO) ──────────────
    if let Some(rd) = load_ramdisk(root, boot_sv) {
        fill_boot_info_ramdisk(&mut *boot_info, &rd);
    }

    // ── Req #82: تسجيل QOS في BootOrder ─────────────────────────────────
    if boot_choice_idx == 6 {
        let rt = (*st).runtime_services;
        nvram_register_qos_boot_entry(rt);
        req71_75::platform_reboot_to_firmware(st);
    }

    // ── Req #66: اكتشاف عدد الأنوية عبر EFI_MP_SERVICES_PROTOCOL ──────────
    query_mp_services(boot_sv, &mut *boot_info);

    // ── Req #70: TPM 2.0 Measured Boot ──────────────────────────────────────
    if (*boot_info).kernel_phys_base != 0 {
        let kstate = &*elf::LOADED_KERNEL.get();
        let kspan  = kstate.phys_span;
        let ksize  = kstate.size;
        let measure_size = if kspan > 0 { kspan } else { ksize };
        (*boot_info).kernel_size = ksize;
        let tpm_digest: [u8; 32] = kstate.pre_rela_sha256;
        measure_kernel_with_digest(
            boot_sv,
            (*boot_info).kernel_phys_base,
            measure_size,
            &tpm_digest,
            &mut *boot_info,
        );
    }

    // ── NQ[2]: بناء جداول الصفحات الكانونية + HHDM الكامل (>4GB) عبر arch contract ──
    early_log("[pml4] Building canonical boot page tables (dynamic HHDM)...\r\n");
    let max_phys_gb = probe_max_phys_gb(boot_sv);
    let mut seg_maps = [arch::KernelSegMap { phys: 0, size: 0, flags: 0 }; 8];
    let kstate = &*elf::LOADED_KERNEL.get();
    let seg_count = (kstate.seg_count as usize).min(8);
    for i in 0..seg_count {
        seg_maps[i] = arch::KernelSegMap {
            phys:  kstate.segs_phys[i],
            size:  kstate.segs_size[i],
            flags: kstate.segs_flags[i] as u64,
        };
    }
    let virt_base = if kstate.virt_base_stored != 0 {
        kstate.virt_base_stored
    } else {
        qet4_abi::layout::KERNEL_VIRT_BASE
    };
    let boot_pml4 = arch::build_canonical_boot_tables(
        boot_sv,
        &seg_maps[..seg_count],
        virt_base,
        kstate.phys_base,
        max_phys_gb,
    );
    if boot_pml4 != 0 {
        (*boot_info).kernel_pml4 = boot_pml4;
        early_log("[pml4] Canonical page tables built OK\r\n");
    } else {
        early_log("[pml4] FATAL: page table alloc failed — cannot boot\r\n");
        halt();
    }

    // ── [5] جلب Memory Map وتحضير ExitBootServices ───────────────────────
    print_str(st, "[4/5] Getting memory map...\r\n");

    // شريط التقدم 90% — قبل GetMemoryMap/ExitBootServices
    if (*boot_info).fb_present != 0 {
        let fb = &(*boot_info).fb;
        update_progress_bar(fb.phys_base, fb.pitch, fb.width, fb.height, 90);
    }

    // ── Req #81: إلغاء تسليح حارس الجمود قبل ExitBootServices ───────────
    watchdog_disarm(boot_sv);

    let mmap_ptr = MMAP_BUFFER.get() as *mut u8;
    let mut mmap_size:       u64 = MMAP_BUFFER_SIZE as u64;
    let mut map_key:         u64 = 0;
    let mut descriptor_size: u64 = 0;
    let mut descriptor_ver:  u32 = 0;

    // الاستدعاء الأول: إذا فشل بـ BUFFER_TOO_SMALL نعرف الحجم الحقيقي
    let mmap_status = ((*boot_sv).get_memory_map)(
        &mut mmap_size,
        mmap_ptr as *mut EfiMemoryDescriptor,
        &mut map_key,
        &mut descriptor_size,
        &mut descriptor_ver,
    );

    // 0x8000_0000_0000_0005 = EFI_BUFFER_TOO_SMALL
    if mmap_status != EFI_SUCCESS && mmap_status != 0x8000_0000_0000_0005 {
        print_str(st, "FATAL: GetMemoryMap failed!\r\n");
        halt();
    }

    // إعادة المحاولة بعد إضافة buffer (ExitBootServices قد يُضيف entries)
    mmap_size = (mmap_size + descriptor_size * 8).min(MMAP_BUFFER_SIZE as u64);

    let mmap_status2 = ((*boot_sv).get_memory_map)(
        &mut mmap_size,
        mmap_ptr as *mut EfiMemoryDescriptor,
        &mut map_key,
        &mut descriptor_size,
        &mut descriptor_ver,
    );
    if mmap_status2 != EFI_SUCCESS {
        print_str(st, "FATAL: GetMemoryMap retry failed!\r\n");
        halt();
    }

    // ── Req #75: فحص سلامة الذاكرة الفيزيائية المبكر ────────────────────────
    // [Issue-4 Fix]: early_ram_check فقط في وضع Diagnostics — لا يُنفَّذ في كل إقلاع.
    // [Issue-2 Fix قائم]: يُنفَّذ قبل print_str وقبل ExitBootServices لحماية map_key.
    if boot_choice_idx == 2 {
    let ram_check_result = early_ram_check(
        st,
        mmap_ptr as *const u8,
        mmap_size as usize,
        descriptor_size as usize,
    );
    // NQ[4]: وسم الصفحات التالفة كـ Reserved في خريطة الذاكرة (الـ EFI memory map)
    if ram_check_result.bad_count > 0 {
        early_log("[ram] Marking all bad pages as EfiUnusableMemory\r\n");
        let count = mmap_size as usize / descriptor_size as usize;
        for bad_idx in 0..ram_check_result.bad_count {
            let bad_addr = ram_check_result.bad_addrs[bad_idx];
            for i in 0..count {
                let desc_ptr = (mmap_ptr as *mut u8)
                    .add(i * descriptor_size as usize)
                    as *mut crate::uefi_types::EfiMemoryDescriptor;
                let desc = &mut *desc_ptr;
                // EfiConventionalMemory = 7 فقط
                if desc.memory_type != 7 { continue; }
                let base = desc.physical_start;
                let end  = base.saturating_add(desc.number_of_pages * 4096);
                if bad_addr >= base && bad_addr < end {
                    // EfiUnusableMemory = 8
                    desc.memory_type = 8;
                    early_log("[ram] Bad descriptor marked as EfiUnusableMemory\r\n");
                }
            }
        }

        // [Issue-2 Fix]: بعد تعديل MMAP_BUFFER، يجب إعادة get_memory_map للحصول
        // على map_key جديد — لأن أي تعديل على الذاكرة قد يُبطل الـ key القديم.
        // ملاحظة: هذه الاستدعاء الوحيد المسموح به بعد الوسم وقبل ExitBootServices.
        // لا print_str هنا — print_str يُبطل map_key!
        let mut fresh_size = MMAP_BUFFER_SIZE as u64;
        let mut fresh_key: u64 = 0;
        let mut fresh_desc_size = descriptor_size;
        let mut fresh_desc_ver: u32 = descriptor_ver;
        let refresh_status = ((*boot_sv).get_memory_map)(
            &mut fresh_size,
            mmap_ptr as *mut EfiMemoryDescriptor,
            &mut fresh_key,
            &mut fresh_desc_size,
            &mut fresh_desc_ver,
        );
        if refresh_status == EFI_SUCCESS {
            // تحديث map_key و mmap_size بالقيم الجديدة
            map_key         = fresh_key;
            mmap_size       = fresh_size;
            descriptor_size = fresh_desc_size;
        }
        // إذا فشل refresh: نكمل بـ map_key القديم — ExitBootServices سيفشل
        // وسيُعيد get_memory_map في كتلة الاسترداد أدناه.
    }
    } // end: if boot_choice_idx == 2 (Diagnostics)

    // ── [6] ExitBootServices ← نقطة اللاعودة من UEFI ─────────────────────
    // بعد هذا: لا println، لا allocator، لا UEFI services
    // [Issue-2 Fix]: لا print_str هنا — يُبطل map_key!
    // early_log فقط (يكتب في buffer ثابت بلا Boot Services)
    early_log("[boot] Exiting boot services...\r\n");

    // SAFETY: map_key يُطابق خريطة الذاكرة الحالية — حصلنا عليه من get_memory_map أعلاه.
    // image_handle صالح من firmware. بعد النجاح: Boot Services معطَّلة نهائياً.
    // لا print_str/allocator بعد هذه النقطة (يُبطلان map_key).
    let exit_status = ((*boot_sv).exit_boot_services)(image_handle, map_key);
    if exit_status != EFI_SUCCESS {
        // ExitBootServices فشل — خريطة الذاكرة تغيّرت، نُعيد GetMemoryMap
        let mut mmap_size2:  u64 = MMAP_BUFFER_SIZE as u64;
        let mut map_key2:    u64 = 0;
        let mut desc_size2:  u64 = descriptor_size;
        let mut desc_ver2:   u32 = descriptor_ver;

        ((*boot_sv).get_memory_map)(
            &mut mmap_size2,
            mmap_ptr as *mut EfiMemoryDescriptor,
            &mut map_key2,
            &mut desc_size2,
            &mut desc_ver2,
        );
        mmap_size       = mmap_size2;
        descriptor_size = desc_size2;

        let exit_status2 = ((*boot_sv).exit_boot_services)(image_handle, map_key2);
        if exit_status2 != EFI_SUCCESS {
            arch::halt_forever();
        }
    }

    // ══════════════════════════════════════════════════════════════════════
    // ما بعد ExitBootServices — لا UEFI services، لا interrupts، لا output
    // ══════════════════════════════════════════════════════════════════════
    arch::disable_interrupts();
    arch::setup_clean_boot_state();

    // ── [7] تحويل Memory Map → BootInfo ──────────────────────────────────
    let (fb_base, fb_size) = if (*boot_info).fb_present != 0 {
        let fb = &(*boot_info).fb;
        let sz = (fb.pitch as u64) * (fb.height as u64);
        (fb.phys_base, sz)
    } else {
        (0u64, 0u64)
    };
    let boot_info_phys  = BOOT_INFO.get() as u64;
    let boot_info_sz    = core::mem::size_of::<BootInfo>() as u64;
    let stack_phys      = KERNEL_STACK.get() as u64;
    let stack_sz        = 64 * 1024u64;
    let mmap_buf_phys   = MMAP_BUFFER.get() as u64;
    let mmap_buf_sz     = MMAP_BUFFER_SIZE as u64;
    let kern_phys       = (*boot_info).kernel_phys_base;
    let kern_sz         = if (*boot_info).kernel_phys_span > 0 {
        (*boot_info).kernel_phys_span
    } else {
        (*boot_info).kernel_size
    };
    let pml4_phys       = (*boot_info).kernel_pml4;

    mmap::fill_boot_info(
        mmap_ptr,
        mmap_size as usize,
        descriptor_size as usize,
        &mut *boot_info,
        fb_base,
        fb_size,
        (*boot_info).initrd_start,
        (*boot_info).initrd_size,
        (*boot_info).ramdisk_addr,
        (*boot_info).ramdisk_size,
        boot_info_phys, boot_info_sz,
        stack_phys,     stack_sz,
        mmap_buf_phys,  mmap_buf_sz,
        kern_phys,      kern_sz,
        pml4_phys,
    );

    // ── Req #55 + Higher-Half Safe Pointers: تمرير early_log و cmdline عبر DPM ──
    {
        use qet4_abi::layout::KERNEL_DPM_BASE;
        if (*boot_info).cmdline_addr != 0 && (*boot_info).cmdline_addr < KERNEL_DPM_BASE {
            (*boot_info).cmdline_addr = KERNEL_DPM_BASE.wrapping_add((*boot_info).cmdline_addr);
        }
        let log = &*BOOT_LOG.get();
        let log_phys = log.buffer.as_ptr() as u64;
        (*boot_info).early_log_addr = KERNEL_DPM_BASE.wrapping_add(log_phys);
        (*boot_info).early_log_len  = log.len as u32;
    }

    // ── [8] القفز إلى النواة عبر arch contract ─────────────────────────────
    let stack_top = (KERNEL_STACK.get() as *mut u8).add(64 * 1024) as u64;
    let boot_ptr = {
        use qet4_abi::layout::KERNEL_DPM_BASE;
        KERNEL_DPM_BASE.wrapping_add(boot_info_phys)
    };
    let pml4_addr = (*boot_info).kernel_pml4;

    arch::jump_to_kernel(entry_point, stack_top, boot_ptr, pml4_addr);
}

/// قراءة المفتاح العام Ed25519 المدمج وقت البناء (`QET4_ED25519_PUBKEY`)
fn embedded_ed25519_pubkey() -> Option<[u8; 32]> {
    match option_env!("QET4_ED25519_PUBKEY") {
        Some(hex) => bootloader_core::parse_sha256_hex(hex.trim()).ok(),
        None      => None,
    }
}

/// قياس أعلى عنوان فيزيائي في خريطة UEFI لربط كامل RAM ضمن HHDM (>4GB)
unsafe fn probe_max_phys_gb(boot_sv: *mut EfiBootServices) -> u64 {
    let mmap_ptr = MMAP_BUFFER.get() as *mut u8;
    let mut mmap_size = MMAP_BUFFER_SIZE as u64;
    let mut map_key = 0u64;
    let mut desc_sz = 0u64;
    let mut desc_ver = 0u32;
    let st = ((*boot_sv).get_memory_map)(
        &mut mmap_size,
        mmap_ptr as *mut EfiMemoryDescriptor,
        &mut map_key,
        &mut desc_sz,
        &mut desc_ver,
    );
    if st != EFI_SUCCESS || desc_sz == 0 {
        return 4;
    }
    let count = mmap_size as usize / desc_sz as usize;
    let mut max_end: u64 = 4 * 1024 * 1024 * 1024u64;
    for i in 0..count {
        let d = &*(mmap_ptr.add(i * desc_sz as usize) as *const EfiMemoryDescriptor);
        let end = d.physical_start.saturating_add(d.number_of_pages.saturating_mul(4096));
        if end > max_end {
            max_end = end;
        }
    }
    max_end.saturating_add(0x3FFF_FFFF) / 0x4000_0000
}

// ── دوال مساعدة ──────────────────────────────────────────────────────────

// ══════════════════════════════════════════════════════════════════════════════
// Req #53: ACPI 2.0+ XSDT Prioritization — Hardened RSDP Discovery
// ══════════════════════════════════════════════════════════════════════════════

/// التحقق من صحة بنية RSDP قبل استخدامها
///
/// - يفحص التوقيع "RSD PTR " (8 bytes)
/// - يفحص checksum ACPI v1 (أول 20 bytes)
/// - إذا `is_v2`: يفحص أن revision ≥ 2 + checksum موسَّع (36 bytes)
unsafe fn validate_rsdp_structure(ptr: *const u8, is_v2: bool) -> bool {
    if ptr.is_null() { return false; }
    // [1] فحص التوقيع
    let sig = core::slice::from_raw_parts(ptr, 8);
    if sig != b"RSD PTR " { return false; }
    // [2] checksum ACPI v1 (أول 20 bytes)
    let v1_bytes = core::slice::from_raw_parts(ptr, 20);
    let v1_sum: u8 = v1_bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
    if v1_sum != 0 { return false; }
    // [3] فحص ACPI v2+
    if is_v2 {
        // revision field هو byte 15 (offset 15)
        let revision = *ptr.add(15);
        if revision < 2 { return false; }
        // checksum موسَّع: 36 bytes
        let v2_bytes = core::slice::from_raw_parts(ptr, 36);
        let v2_sum: u8 = v2_bytes.iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
        if v2_sum != 0 { return false; }
    }
    true
}

/// البحث عن ACPI RSDP في EFI Configuration Table بشكل محكم
///
/// Pass 1: يبحث حصرياً عن ACPI 2.0+ (XSDT - 64-bit)  
/// Pass 2: Fallback لـ ACPI 1.0 (RSDT - 32-bit)  
/// كلا المسارين يتحققان من صحة RSDP قبل الإرجاع
unsafe fn find_acpi_rsdp_hardened(st: *mut EfiSystemTable) -> u64 {
    let table_count = (*st).number_of_table_entries as usize;
    let tables      = (*st).configuration_table;

    // [Pass 1] ACPI 2.0+ XSDT — الأفضلية المطلقة
    for i in 0..table_count {
        let entry = &*tables.add(i);
        if entry.vendor_guid == EFI_ACPI_20_TABLE_GUID {
            let ptr = entry.vendor_table as *const u8;
            if validate_rsdp_structure(ptr, true) {
                early_log("      RSDP: ACPI 2.0+ XSDT found\r\n");
                return entry.vendor_table as u64;
            }
        }
    }

    // [Pass 2] ACPI 1.0 RSDT — Fallback
    for i in 0..table_count {
        let entry = &*tables.add(i);
        if entry.vendor_guid == ACPI_TABLE_GUID {
            let ptr = entry.vendor_table as *const u8;
            if validate_rsdp_structure(ptr, false) {
                early_log("      RSDP: ACPI 1.0 RSDT (fallback)\r\n");
                return entry.vendor_table as u64;
            }
        }
    }
    0
}

/// البحث عن Flattened Device Tree (FDT / DTB) في EFI Configuration Table
unsafe fn find_dtb_table(st: *mut EfiSystemTable) -> u64 {
    let table_count = (*st).number_of_table_entries as usize;
    let tables      = (*st).configuration_table;
    if tables.is_null() { return 0; }
    for i in 0..table_count {
        let entry = &*tables.add(i);
        if entry.vendor_guid == EFI_DTB_TABLE_GUID && !entry.vendor_table.is_null() {
            let ptr = entry.vendor_table as *const u8;
            let magic = u32::from_be_bytes([*ptr, *ptr.add(1), *ptr.add(2), *ptr.add(3)]);
            if magic == 0xD00D_FEED {
                return entry.vendor_table as u64;
            }
        }
    }
    0
}

/// كتابة بايت واحد عبر المنفذ التسلسلي للمعمارية الحالية
#[inline(always)]
pub(crate) unsafe fn serial_write_byte(b: u8) {
    arch::serial_write_byte(b);
}

/// طباعة ASCII string على المنفذ التسلسلي
pub(crate) unsafe fn serial_print(s: &str) {
    for b in s.bytes() {
        serial_write_byte(b);
    }
}

/// طباعة u64 كـ hex على المنفذ التسلسلي (للتشخيص في elf.rs)
pub(crate) unsafe fn serial_print_hex(val: u64) {
    let hex = b"0123456789ABCDEF";
    serial_write_byte(b'0');
    serial_write_byte(b'x');
    let mut started = false;
    for i in (0..16usize).rev() {
        let nibble = ((val >> (i * 4)) & 0xF) as usize;
        if nibble != 0 || started || i == 0 {
            serial_write_byte(hex[nibble]);
            started = true;
        }
    }
}

/// طباعة UTF-16 string عبر ConOut
pub(crate) unsafe fn print_str(st: *mut EfiSystemTable, s: &str) {
    if (*st).con_out.is_null() { return; }
    let con_out = (*st).con_out;

    let mut buf = [0u16; 256];
    let mut i = 0;
    for ch in s.chars() {
        if i >= buf.len() - 1 { break; }
        if ch as u32 <= 0xFFFF {
            buf[i] = ch as u16;
            i += 1;
        }
    }
    buf[i] = 0;

    ((*con_out).output_string)(con_out, buf.as_ptr());
}

/// طباعة ASCII string (للأخطاء)
unsafe fn print_str_ascii(st: *mut EfiSystemTable, s: &str) {
    print_str(st, s);
}

/// توقف كامل — للأخطاء الفادحة
unsafe fn halt() -> ! {
    arch::halt_forever();
}

// ── Req #31: تحميل initramfs من ESP ──────────────────────────────────────────

/// أسماء ملفات initramfs المحتملة (بالترتيب)
const INITRAMFS_NAMES: &[&str] = &["initramfs.img", "initramfs.cpio", "root_task.elf"];

/// تحميل حزمة المستخدم الأولية من ESP إلى الذاكرة
///
/// يبحث عن الملف بالأسماء المحتملة، ويحجز صفحات حرة (AllocateAnyPages)،
/// ثم يسجل الموقع والحجم في BootInfo.
unsafe fn load_initramfs(
    st:        *mut EfiSystemTable,
    root:      *mut EfiFileProtocol,
    boot_sv:   *mut EfiBootServices,
    boot_info: &mut boot_info::BootInfo,
) {
    // محاولة كل اسم بالترتيب
    for &name in INITRAMFS_NAMES {
        if let Some((paddr, size)) = try_load_file(root, boot_sv, name) {
            boot_info.initrd_start = paddr;
            boot_info.initrd_size  = size;
            serial_print("Initramfs loaded: ");
            serial_print(name);
            serial_print("\r\n");
            print_str(st, "      initramfs: loaded OK\r\n");
            return;
        }
    }
    // لم يُعثر على initramfs — ليس خطأً فادحاً
    serial_print("initramfs: not found (kernel-only mode)\r\n");
    print_str(st, "      initramfs: not found (OK)\r\n");
}

/// محاولة تحميل ملف من ESP — يُعيد (paddr, size) أو None
unsafe fn try_load_file(
    root:    *mut EfiFileProtocol,
    boot_sv: *mut EfiBootServices,
    name:    &str,
) -> Option<(u64, u64)> {
    // بناء اسم الملف كـ UTF-16 (UEFI يستخدم UCS-2)
    let mut name_buf = [0u16; 64];
    let mut idx = 0usize;
    for c in name.chars() {
        if idx >= 63 { break; }
        name_buf[idx] = c as u16;
        idx += 1;
    }
    name_buf[idx] = 0; // null terminator

    // فتح الملف
    let mut file_handle: *mut EfiFileProtocol = core::ptr::null_mut();
    let open_status = ((*root).open)(
        root,
        &mut file_handle,
        name_buf.as_ptr(),
        1, // EFI_FILE_MODE_READ
        0, // attributes
    );
    if open_status != EFI_SUCCESS || file_handle.is_null() {
        return None;
    }

    // جلب حجم الملف عبر GetInfo
    let file_size = get_file_size(file_handle)?;
    if file_size == 0 {
        ((*file_handle).close)(file_handle);
        return None;
    }

    // حساب عدد الصفحات
    let pages = (file_size + 4095) / 4096;

    // حجز صفحات حرة (AllocateAnyPages — لا قيد على العنوان)
    let mut paddr: u64 = 0;
    let alloc_status = ((*boot_sv).allocate_pages)(
        crate::uefi_types::AllocateType::AllocateAnyPages, // Req#46: أي صفحات متاحة
        2, // EfiLoaderData
        pages,
        &mut paddr,
    );
    if alloc_status != EFI_SUCCESS || paddr == 0 {
        ((*file_handle).close)(file_handle);
        return None;
    }

    // NQ[3]: Chunked I/O لدعم initramfs أكبر من 4MB
    let read_result = crate::req66_70::read_file_chunked(
        file_handle,
        file_size,
        paddr as *mut u8,
    );
    ((*file_handle).close)(file_handle);

    if read_result.is_err() {
        crate::early_log("[initrd] Chunked read failed\r\n");
        return None;
    }
    crate::early_log("[initrd] Chunked read OK\r\n");

    Some((paddr, file_size))
}

/// جلب حجم ملف مفتوح عبر EFI_FILE_INFO
unsafe fn get_file_size(file: *mut EfiFileProtocol) -> Option<u64> {
    let mut buf = [0u64; 16]; // 8-byte aligned (128 bytes)
    let mut buf_size = 128u64;
    let status = ((*file).get_info)(
        file,
        &crate::uefi_types::EFI_FILE_INFO_GUID,
        &mut buf_size,
        buf.as_mut_ptr() as *mut core::ffi::c_void,
    );
    if status != EFI_SUCCESS {
        return None;
    }
    // EFI_FILE_INFO: Size(u64) @0, FileSize(u64) @8 (buf[1])
    Some(buf[1])
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #46: Multi-Path Kernel Discovery + Config File
// ══════════════════════════════════════════════════════════════════════════════

/// مسارات البحث الاحتياطية للكرنل بالترتيب
const KERNEL_SEARCH_PATHS: &[&str] = &[
    "qet4.elf",
    "EFI\\qet4\\qet4.elf",
    "boot\\qet4.elf",
];

///// Buffer لقراءة ملف الإعدادات qet4.cfg (1KB كافٍ)
static CFG_BUFFER: StaticCell<[u8; 1024]> = StaticCell::new([0u8; 1024]);

/// Buffer لمسار الكرنل المقروء من ملف التكوين
static CUSTOM_KERNEL_PATH: StaticCell<[u8; 128]> = StaticCell::new([0u8; 128]);

/// إعدادات الإقلاع والأمان المقروءة من qet4.cfg
struct BootConfig {
    cfg_path:             Option<&'static str>,
    kernel_path:          Option<&'static str>,
    expected_sha256:      Option<[u8; 32]>,
    expected_crc32:       Option<u32>,
    expected_ed25519_sig: Option<[u8; 64]>,
    strict_verify:        bool,
}

/// قراءة qet4.cfg إن وُجد: `KERNEL=`, `KERNEL_SHA256=`, `KERNEL_CRC32=`, `KERNEL_ED25519_SIG=`, `STRICT_VERIFY=`
unsafe fn parse_boot_config(root: *mut EfiFileProtocol) -> Result<BootConfig, &'static str> {
    let mut cfg = BootConfig {
        cfg_path:             None,
        kernel_path:          None,
        expected_sha256:      None,
        expected_crc32:       None,
        expected_ed25519_sig: None,
        strict_verify:        false,
    };
    let cfg_names: &[&str] = &["qet4.cfg", "EFI\\qet4\\qet4.cfg"];
    for &cfg_name in cfg_names {
        let mut name16 = [0u16; 64];
        for (i, ch) in cfg_name.chars().enumerate() {
            if i >= 63 { break; }
            name16[i] = ch as u16;
        }
        let mut fh: *mut EfiFileProtocol = core::ptr::null_mut();
        let s = ((*root).open)(root, &mut fh, name16.as_ptr(), 1, 0);
        if s != EFI_SUCCESS || fh.is_null() { continue; }
        cfg.cfg_path = Some(cfg_name);

        let mut sz = 1023u64;
        let rs = ((*fh).read)(
            fh,
            &mut sz,
            CFG_BUFFER.get() as *mut core::ffi::c_void,
        );
        ((*fh).close)(fh);
        if rs != EFI_SUCCESS {
            return Err("Failed reading qet4.cfg");
        }

        let buf_len = (sz as usize).min(1023);
        let buf_slice = &(&*CFG_BUFFER.get())[..buf_len];
        let content = core::str::from_utf8(buf_slice)
            .map_err(|_| "qet4.cfg contains invalid UTF-8")?;

        for raw_line in content.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') { continue; }

            if let Some(val) = line.strip_prefix("KERNEL=") {
                let val = val.trim();
                if !val.is_empty() {
                    let len = val.len().min(127);
                    let path_buf = &mut *CUSTOM_KERNEL_PATH.get();
                    path_buf[..len].copy_from_slice(&val.as_bytes()[..len]);
                    path_buf[len] = 0;
                    let s = core::str::from_utf8(&path_buf[..len])
                        .map_err(|_| "Invalid KERNEL path in qet4.cfg")?;
                    cfg.kernel_path = Some(s);
                }
            } else if let Some(val) = line.strip_prefix("KERNEL_SHA256=") {
                let digest = bootloader_core::parse_sha256_hex(val.trim())
                    .map_err(|_| "Malformed KERNEL_SHA256 in qet4.cfg")?;
                cfg.expected_sha256 = Some(digest);
            } else if let Some(val) = line.strip_prefix("KERNEL_CRC32=") {
                let crc = bootloader_core::parse_crc32_hex(val.trim())
                    .map_err(|_| "Malformed KERNEL_CRC32 in qet4.cfg")?;
                cfg.expected_crc32 = Some(crc);
            } else if let Some(val) = line.strip_prefix("KERNEL_ED25519_SIG=") {
                let sig = bootloader_core::parse_ed25519_sig_hex(val.trim())
                    .map_err(|_| "Malformed KERNEL_ED25519_SIG in qet4.cfg")?;
                cfg.expected_ed25519_sig = Some(sig);
            } else if let Some(val) = line.strip_prefix("STRICT_VERIFY=") {
                let v = val.trim();
                cfg.strict_verify = v == "1" || v == "true" || v == "TRUE";
            }
        }
        return Ok(cfg);
    }

    Ok(cfg)
}

/// البحث عن الكرنل وتحميله مع إرجاع المسار الفعلي المحمَّل للتحقق من توقيعه
unsafe fn locate_and_load_kernel(
    st:               *mut EfiSystemTable,
    root:             *mut EfiFileProtocol,
    boot_sv:          *mut EfiBootServices,
    cfg:              &BootConfig,
    kaslr_phys_slide: u64,
    kaslr_virt_slide: u64,
) -> Result<(u64, &'static str), &'static str> {
    if let Some(custom) = cfg.kernel_path {
        let entry = elf::load_kernel_from_path(
            st, root, boot_sv, custom, kaslr_phys_slide, kaslr_virt_slide,
        )?;
        serial_print("[boot] Kernel loaded from config: ");
        serial_print(custom);
        serial_print("\r\n");
        return Ok((entry, custom));
    }

    for &path in KERNEL_SEARCH_PATHS {
        match elf::load_kernel_from_path(
            st, root, boot_sv, path, kaslr_phys_slide, kaslr_virt_slide,
        ) {
            Ok(entry) => {
                serial_print("[boot] Kernel loaded from: ");
                serial_print(path);
                serial_print("\r\n");
                return Ok((entry, path));
            }
            Err("Cannot open qet4.elf from ESP") => continue,
            Err(e) => return Err(e),
        }
    }

    Err("FATAL: qet4.elf not found in any ESP location")
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #47: UEFI LoadOptions Command-Line Extraction
// ══════════════════════════════════════════════════════════════════════════════

/// Buffer ثابت لنص وسائط الإقلاع (512 بايت ASCII)
static CMDLINE_CELL: StaticCell<[u8; 512]> = StaticCell::new([0u8; 512]);

/// نسخ سطر أوامر مُحرَّر إلى CMDLINE_CELL وتعيين BootInfo.cmdline_addr
unsafe fn apply_custom_cmdline(text: &str, boot_info: &mut boot_info::BootInfo) {
    let buf = &mut *CMDLINE_CELL.get();
    let len = text.len().min(511);
    buf[..len].copy_from_slice(&text.as_bytes()[..len]);
    buf[len] = 0;
    boot_info.cmdline_addr = buf.as_ptr() as u64;
    boot_info.cmdline_len  = len as u32;
}

/// استخراج وسائط سطر أوامر الإقلاع من EFI_LOADED_IMAGE_PROTOCOL
///
/// يقرأ `LoadOptions` (UTF-16) ويحوّله لـ ASCII ويضعه في `BootInfo.cmdline_addr`.
///
/// # Safety
/// يتطلب UEFI Boot Services نشطة + image_handle صالح
unsafe fn extract_boot_cmdline(
    image_handle: EfiHandle,
    boot_sv:      *mut EfiBootServices,
    boot_info:    &mut boot_info::BootInfo,
) {
    if boot_info.cmdline_len != 0 {
        return;
    }

    use crate::uefi_types::{EFI_LOADED_IMAGE_PROTOCOL_GUID, EfiLoadedImageProtocol};

    // فتح بروتوكول الصورة المحملة عبر handle_protocol
    let mut loaded_image: *mut EfiLoadedImageProtocol = core::ptr::null_mut();
    let status = ((*boot_sv).handle_protocol)(
        image_handle,
        &EFI_LOADED_IMAGE_PROTOCOL_GUID,
        &mut loaded_image as *mut _ as *mut *mut core::ffi::c_void,
    );

    if status != EFI_SUCCESS || loaded_image.is_null() {
        serial_print("[boot] LoadedImageProtocol: not available\r\n");
        return;
    }

    let opts       = (*loaded_image).load_options;
    let size_bytes = (*loaded_image).load_options_size as usize;
    // UTF-16: كل محرف = 2 بايت
    let char_count = (size_bytes / 2).min(511);

    if opts.is_null() || char_count == 0 {
        return;
    }

    let buf = &mut *CMDLINE_CELL.get();
    // تحويل UTF-16 → ASCII (المحارف > 127 تُستبدل بـ '?')
    for i in 0..char_count {
        let u16c = *opts.add(i);
        // SAFETY: i < char_count ≤ 511 → buf[i] ضمن حدود [u8;512]
        buf[i] = if u16c < 128 && u16c != 0 { u16c as u8 } else { b'?' };
    }
    // SAFETY: char_count ≤ 511 → index صالح لإضافة null terminator
    buf[char_count] = 0; // null terminator

    boot_info.cmdline_addr = buf.as_ptr() as u64;
    boot_info.cmdline_len  = char_count as u32;

    serial_print("[boot] cmdline extracted: ");
    let print_len = char_count.min(64);
    for &b in &buf[..print_len] {
        serial_write_byte(b);
    }
    serial_print("\r\n");
}

// ── Panic Handler ─────────────────────────────────────────────────────────

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    unsafe { arch::halt_forever(); }
}
