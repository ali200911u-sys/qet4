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
#![allow(dead_code)]
// naked_functions مستقرة منذ 1.88.0 — لا نحتاج feature flag

mod boot_info;
mod elf;
mod gop;
mod mmap;
mod uefi_types;

use boot_info::{BootInfo, BootloaderKind};
use uefi_types::*;

use core::cell::UnsafeCell;

struct StaticCell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for StaticCell<T> {}
impl<T> StaticCell<T> {
    const fn new(val: T) -> Self { Self(UnsafeCell::new(val)) }
    #[inline(always)]
    fn get(&self) -> *mut T { self.0.get() }
}

// ── BootInfo و KernelStack ثابتان في الذاكرة ─────────────────────────────
// ⚠️ يجب أن تبقيا صالحتين بعد ExitBootServices
// لذا نُعرّفهما كـ static — ستسكنان في segment مُحجوز كـ LOADER_DATA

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

// ── نقطة الدخول UEFI ─────────────────────────────────────────────────────

/// نقطة الدخول من UEFI Firmware
///
/// UEFI يستدعيها بـ:
///   image_handle : handle للـ EFI image الحالي (البوتلودر نفسه)
///   system_table : مؤشر لـ EFI System Table
///
/// يجب أن تُسجَّل باسم `efi_main` وبـ calling convention `efiapi`
#[no_mangle]
pub extern "efiapi" fn efi_main(
    image_handle: EfiHandle,
    system_table: *mut EfiSystemTable,
) -> EfiStatus {
    // ⚠️ كل العمل unsafe لأننا نتعامل مع raw UEFI pointers
    unsafe { boot_main(image_handle, system_table) }
}

unsafe fn boot_main(
    image_handle: EfiHandle,
    st:           *mut EfiSystemTable,
) -> EfiStatus {
    let boot_sv = (*st).boot_services;

    // ── [0] تهيئة Serial COM1 للتشخيص في QEMU ───────────────────────────
    serial_init();
    serial_print("Qet4 UEFI Bootloader v0.1\r\n");

    // ── [1] طباعة مبكرة ─────────────────────────────────────────────────
    print_str(st, "Qet4 UEFI Bootloader v0.1\r\n");
    print_str(st, "Loading kernel...\r\n");
    serial_print("Loading kernel...\r\n");

    let boot_info = BOOT_INFO.get();

    // ── [2] جلب Framebuffer (GOP) ────────────────────────────────────────
    print_str(st, "[1/5] Initializing GOP framebuffer...\r\n");
    if let Some(fb) = gop::locate_framebuffer(boot_sv) {
        (*boot_info).set_framebuffer(fb);
        print_str(st, "      GOP: OK\r\n");
    } else {
        print_str(st, "      GOP: not found (headless mode)\r\n");
    }

    // ── [3] قراءة ACPI RSDP ──────────────────────────────────────────────
    print_str(st, "[2/5] Finding ACPI RSDP...\r\n");
    (*boot_info).acpi_rsdp = find_rsdp(st);
    (*boot_info).bootloader_kind = BootloaderKind::Uefi;
    if (*boot_info).acpi_rsdp != 0 {
        print_str(st, "      RSDP: found\r\n");
    } else {
        print_str(st, "      RSDP: not found (SMP disabled)\r\n");
    }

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

    // تحميل الكرنل
    let entry_point = match elf::load_kernel(st, root, boot_sv) {
        Ok(addr) => {
            print_str(st, "      ELF: loaded OK\r\n");
            serial_print("ELF: loaded OK\r\n");
            addr
        }
        Err(msg) => {
            print_str(st, "FATAL: ELF load failed: ");
            print_str_ascii(st, msg);
            print_str(st, "\r\n");
            serial_print("FATAL: ELF load failed: ");
            serial_print(msg);
            serial_print("\r\n");
            halt();
        }
    };

    // ── [5] جلب Memory Map وتحضير ExitBootServices ───────────────────────
    print_str(st, "[4/5] Getting memory map...\r\n");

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

    // ── [6] ExitBootServices ← نقطة اللاعودة من UEFI ─────────────────────
    // بعد هذا: لا println، لا allocator، لا UEFI services
    print_str(st, "[5/5] Exiting boot services...\r\n");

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
            // لا يمكن الاسترداد — الجهاز معطوب
            loop { core::arch::asm!("hlt"); }
        }
    }

    // ══════════════════════════════════════════════════════════════════════
    // ما بعد ExitBootServices — لا UEFI services، لا interrupts، لا output
    // ⚠️ timer interrupt لا يزال يعمل من PIC — يجب CLI فوراً!
    // ══════════════════════════════════════════════════════════════════════
    core::arch::asm!("cli", options(nostack, preserves_flags));

    // ── [7] تحويل Memory Map → BootInfo ──────────────────────────────────
    mmap::fill_boot_info(
        mmap_ptr,
        mmap_size as usize,
        descriptor_size as usize,
        &mut *boot_info,
    );

    // ── [8] القفز إلى النواة ─────────────────────────────────────────────
    let stack_top = (KERNEL_STACK.get() as *mut u8).add(64 * 1024) as u64;
    let boot_ptr  = boot_info as u64;

    // نستخدم inline asm مباشرةً بدلاً من naked function
    // لتجنب مشكلة ترتيب registers التي يُحددها Rust بشكل غير محدد
    core::arch::asm!(
        "cli",
        "mov rsp, {stk}",   // مكدس النواة
        "and rsp, -16",     // محاذاة 16-byte
        "mov rdi, {boot}",  // أول argument = boot_ptr
        "xor rbp, rbp",     // frame pointer = 0
        "jmp {entry}",      // قفز لـ kernel_main_uefi
        entry = in(reg) entry_point,
        stk   = in(reg) stack_top,
        boot  = in(reg) boot_ptr,
        options(noreturn)
    );
}

// ── القفز للنواة ──────────────────────────────────────────────────────────

/// القفز المباشر إلى النواة مع تحميل مكدس نظيف
///
/// يستخدم naked function لأننا نتحكم بالـ stack يدوياً
/// rdi = entry_point, rsi = stack_top, rdx = boot_info_ptr
#[unsafe(naked)]
unsafe extern "C" fn jump_to_kernel(
    entry_point: u64,   // rdi
    stack_top:   u64,   // rsi
    boot_info:   u64,   // rdx
) -> ! {
    core::arch::naked_asm!(
        // rdi = entry_point, rsi = stack_top, rdx = boot_info
        // [1] تعطيل المقاطعات — PIT لا يزال يعمل من UEFI
        "cli",
        // [2] حفظ entry_point في r10
        "mov r10, rdi",
        // [3] تحميل مكدس النواة
        "mov rsp, rsi",
        // [4] محاذاة 16-byte
        "and rsp, -16",
        // [5] تمرير BootInfo pointer كـ أول argument (rdi)
        "mov rdi, rdx",
        // [6] تصفير frame pointer
        "xor rbp, rbp",
        // [7] القفز لـ kernel_main_uefi
        "jmp r10",
    );
}

// ── دوال مساعدة ──────────────────────────────────────────────────────────

/// البحث عن ACPI RSDP في EFI Configuration Table
unsafe fn find_rsdp(st: *mut EfiSystemTable) -> u64 {
    let table_count = (*st).number_of_table_entries as usize;
    let tables      = (*st).configuration_table;

    for i in 0..table_count {
        let entry = &*tables.add(i);
        if entry.vendor_guid == EFI_ACPI_20_TABLE_GUID
            || entry.vendor_guid == ACPI_TABLE_GUID
        {
            // التحقق من signature "RSD PTR " (8 bytes أول RSDP)
            let ptr = entry.vendor_table as *const u8;
            if !ptr.is_null() {
                let sig = core::slice::from_raw_parts(ptr, 8);
                if sig == b"RSD PTR " {
                    return entry.vendor_table as u64;
                }
            }
        }
    }
    0
}

// ── Serial Output (COM1 = 0x3F8) — للتشخيص في QEMU ──────────────────────────

/// تهيئة COM1 (115200 baud، 8N1) — يجب الاستدعاء مرة واحدة عند البداية
pub(crate) unsafe fn serial_init() {
    // تعطيل المقاطعات، تعيين divisor لـ 115200 baud
    core::arch::asm!(
        "mov dx, 0x3F9; mov al, 0x00; out dx, al",  // disable interrupts
        "mov dx, 0x3FB; mov al, 0x80; out dx, al",  // DLAB=1
        "mov dx, 0x3F8; mov al, 0x01; out dx, al",  // divisor low (115200)
        "mov dx, 0x3F9; mov al, 0x00; out dx, al",  // divisor high
        "mov dx, 0x3FB; mov al, 0x03; out dx, al",  // 8 bits, no parity, 1 stop
        "mov dx, 0x3FC; mov al, 0x03; out dx, al",  // RTS+DTR
        out("dx") _,
        out("al") _,
    );
}

/// كتابة بايت واحد على COM1
#[inline(always)]
pub(crate) unsafe fn serial_write_byte(b: u8) {
    // انتظر حتى يكون الـ transmitter جاهزاً
    loop {
        let ready: u8;
        core::arch::asm!(
            "mov dx, 0x3FD; in al, dx",
            out("al") ready, out("dx") _,
        );
        if ready & 0x20 != 0 { break; }
    }
    core::arch::asm!(
        "mov dx, 0x3F8; out dx, al",
        in("al") b, out("dx") _,
    );
}

/// طباعة ASCII string على COM1
pub(crate) unsafe fn serial_print(s: &str) {
    for b in s.bytes() {
        serial_write_byte(b);
    }
}

/// طباعة UTF-16 string عبر ConOut
pub(crate) unsafe fn print_str(st: *mut EfiSystemTable, s: &str) {
    if (*st).con_out.is_null() { return; }
    let con_out = (*st).con_out;

    // تحويل UTF-8 → UTF-16 على المكدس (بدون alloc)
    let mut buf = [0u16; 256];
    let mut i = 0;
    for ch in s.chars() {
        if i >= buf.len() - 1 { break; }
        if ch as u32 <= 0xFFFF {
            buf[i] = ch as u16;
            i += 1;
        }
    }
    buf[i] = 0; // null terminator

    ((*con_out).output_string)(con_out, buf.as_ptr());
}

/// طباعة ASCII string (للأخطاء)
unsafe fn print_str_ascii(st: *mut EfiSystemTable, s: &str) {
    print_str(st, s);
}

/// توقف كامل — للأخطاء الفادحة
unsafe fn halt() -> ! {
    loop {
        core::arch::asm!("cli; hlt");
    }
}

/// طباعة قيمة u64 كـ hex عبر ConOut (للتشخيص)
pub(crate) unsafe fn print_hex(st: *mut EfiSystemTable, val: u64) {
    if (*st).con_out.is_null() { return; }
    let hex = b"0123456789ABCDEF";
    let mut buf = [0u16; 17];
    for i in 0..16 {
        buf[15 - i] = hex[((val >> (i * 4)) & 0xF) as usize] as u16;
    }
    buf[16] = 0;
    let con_out = (*st).con_out;
    ((*con_out).output_string)(con_out, buf.as_ptr());
}

// ── Panic Handler ─────────────────────────────────────────────────────────

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    // بعد ExitBootServices لا يمكن الطباعة — نتوقف فقط
    loop {
        unsafe { core::arch::asm!("cli; hlt"); }
    }
}
