// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// bootloader/src/mmap.rs
//
// تحويل EFI Memory Map → BootInfo.memory_regions
// يُستدعى بعد ExitBootServices — لا boot services متاحة هنا
//
// التحقق الدفاعي: يستخدم bootloader_core للتحقق من كل descriptor قبل قراءته

use crate::uefi_types::EfiMemoryDescriptor;
use crate::boot_info::{BootInfo, MemoryKind};
use bootloader_core::{validate_mmap_descriptor, calc_region_bytes};

// ── أنواع ذاكرة EFI ──────────────────────────────────────────────────────
// من UEFI Spec Table 7-2: Memory Type Definitions

const EFI_RESERVED_MEMORY_TYPE:    u32 = 0;
const EFI_LOADER_CODE:             u32 = 1;
const EFI_LOADER_DATA:             u32 = 2;
const EFI_BOOT_SERVICES_CODE:      u32 = 3;
const EFI_BOOT_SERVICES_DATA:      u32 = 4;
const EFI_RUNTIME_SERVICES_CODE:   u32 = 5;
const EFI_RUNTIME_SERVICES_DATA:   u32 = 6;
const EFI_CONVENTIONAL_MEMORY:     u32 = 7;   // ← ذاكرة حرة قابلة للاستخدام
const EFI_ACPI_RECLAIM_MEMORY:     u32 = 9;   // ← ACPI reclaimable
const EFI_ACPI_MEMORY_NVS:         u32 = 10;
const EFI_MEMORY_MAPPED_IO:        u32 = 11;
const EFI_MEMORY_MAPPED_IO_PORT:   u32 = 12;
const EFI_PAL_CODE:                u32 = 13;

/// تحويل EFI Memory Map إلى BootInfo.memory_regions
///
/// يُستدعى بعد ExitBootServices — الـ memory_map_ptr هو buffer حجزناه
/// قبل ExitBootServices، ومحتواه صالح حتى نقفز للنواة.
///
/// # Arguments
/// - `memory_map_ptr`  : مؤشر لبيانات خريطة الذاكرة (raw bytes من UEFI)
/// - `memory_map_size` : حجم الخريطة بالبايت
/// - `descriptor_size` : حجم كل EFI_MEMORY_DESCRIPTOR (قد يختلف عبر firmware)
/// - `boot_info`       : الهيكل الذي نملأه
/// - `fb_base`         : العنوان الفيزيائي لبافر الشاشة GOP (Req #48)
/// - `fb_size`         : حجم بافر الشاشة بالبايت (Req #48)
/// - `initrd_start`    : العنوان الفيزيائي لبداية initramfs (0 = غير موجود)
/// - `initrd_size`     : حجم initramfs بالبايت
/// - `ramdisk_addr`    : العنوان الفيزيائي لبداية RAMDisk (0 = غير موجود)
/// - `ramdisk_size`    : حجم RAMDisk بالبايت
/// - `boot_info_phys`  : العنوان الفيزيائي لـ BOOT_INFO static (يُحمى من Free)
/// - `boot_info_size`  : حجم BOOT_INFO بالبايت
/// - `stack_phys`      : العنوان الفيزيائي لقاعدة KERNEL_STACK (يُحمى من Free)
/// - `stack_size`      : حجم KERNEL_STACK بالبايت
/// - `mmap_buf_phys`   : العنوان الفيزيائي لـ MMAP_BUFFER (يُحمى من Free)
/// - `mmap_buf_size`   : حجم MMAP_BUFFER بالبايت
/// - `kernel_phys`     : العنوان الفيزيائي لبداية الكرنل المُحمَّل
/// - `kernel_size`     : الحجم الكلي للكرنل في الذاكرة (sum of p_memsz)
/// - `kernel_pml4_phys`: العنوان الفيزيائي لجدول PML4 الذي بناه البوتلودر
pub fn fill_boot_info(
    memory_map_ptr:  *const u8,
    memory_map_size: usize,
    descriptor_size: usize,
    boot_info:       &mut BootInfo,
    fb_base:         u64,
    fb_size:         u64,
    initrd_start:    u64,
    initrd_size:     u64,
    ramdisk_addr:    u64,
    ramdisk_size:    u64,
    boot_info_phys:  u64,
    boot_info_size:  u64,
    stack_phys:      u64,
    stack_size:      u64,
    mmap_buf_phys:   u64,
    mmap_buf_size:   u64,
    kernel_phys:     u64,
    kernel_size:     u64,
    kernel_pml4_phys: u64,
) {
    // [جديد] التحقق من المدخلات الأساسية
    if memory_map_ptr.is_null() { return; }

    // [جديد] descriptor_size يجب ≥ 48 (EFI spec)
    let descriptor_size_u64 = descriptor_size as u64;
    if validate_mmap_descriptor(descriptor_size_u64, 0, memory_map_size as u64).is_err() {
        return; // حجم descriptor غير صالح
    }

    let entry_count = memory_map_size / descriptor_size;

    for i in 0..entry_count {
        let offset = i * descriptor_size;

        // [جديد] التحقق من حدود كل descriptor قبل القراءة
        if validate_mmap_descriptor(
            descriptor_size_u64,
            offset as u64,
            memory_map_size as u64,
        ).is_err() {
            break; // وصلنا لحدة الـ buffer — نتوقف بأمان
        }

        let desc_ptr = unsafe {
            (memory_map_ptr.add(offset)) as *const EfiMemoryDescriptor
        };
        let desc = unsafe { &*desc_ptr };

        let kind = efi_type_to_memory_kind(desc.memory_type);

        let base = desc.physical_start;

        // [جديد] حساب آمن عبر bootloader_core (checked_mul)
        let length = match calc_region_bytes(desc.number_of_pages) {
            Ok(l) => l,
            Err(_) => continue, // overflow — تجاهل هذا الواصف
        };

        if length == 0 { continue; }

        // Req #48: حماية VRAM — منع PMM من سرقة ذاكرة الشاشة GOP
        let kind = sanitize_region_against_framebuffer(base, length, kind, fb_base, fb_size);

        // NQ[1]: حماية initramfs — منع PMM من الكتابة فوق الـ initrd
        let kind = sanitize_region_against_initrd(
            base, length, kind,
            initrd_start, initrd_size,
            ramdisk_addr, ramdisk_size,
        );

        let live_ranges = LiveBootRanges {
            boot_info_phys,
            boot_info_size,
            stack_phys,
            stack_size,
            mmap_buf_phys,
            mmap_buf_size,
            kernel_phys,
            kernel_size,
            kernel_pml4_phys,
        };
        let kind = sanitize_region_against_live_boot_data(base, length, kind, &live_ranges);

        // add_region يرجع Err عند امتلاء المصفوفة — لا إسقاط صامت
        if let Err(_e) = boot_info.add_region(base, length, kind) {
            // المصفوفة امتلأت — نُتابع التكرار (ندمج المتجاورة) بدل halt
            // فقط إذا لم تنجح إضافة ولا دمج → نتوقف
            // ملاحظة: add_region يدمج تلقائياً المناطق المتجاورة المتشابهة
            // لذا RegionCountOverflow حقيقي فعلاً → نطبع ونوقف
            unsafe {
                crate::serial_print("[mmap] FATAL: memory map overflow (>256 regions), halting\r\n");
                crate::arch::halt_forever();
            }
        }
    }
}

/// تحويل EFI memory type → MemoryKind للنواة
///
/// [Issue-2 Fix]: EFI_LOADER_CODE/DATA لا تُصنَّف كـ Free هنا —
/// فيها BOOT_INFO وKERNEL_STACK والـ cmdline والـ log buffers وkernel_pml4.
/// تُصنَّف كـ BootloaderReclaimable (= Reserved مؤقتاً) وتُحوَّل لـ Free
/// فقط بعد أن تنسخ النواة ما تحتاجه من BootInfo وتبني جداولها الخاصة.
/// EFI_BOOT_SERVICES_CODE/DATA يظلان Free لأن Boot Services انتهت وذاكرتها
/// لا تحتوي أي بيانات حيّة يحتاجها البوتلودر بعد ExitBootServices.
fn efi_type_to_memory_kind(efi_type: u32) -> MemoryKind {
    match efi_type {
        // ذاكرة حرة — يستخدمها PMM مباشرةً
        EFI_CONVENTIONAL_MEMORY => MemoryKind::Free,

        // ACPI reclaimable — يمكن تحريرها بعد ACPI init
        EFI_ACPI_RECLAIM_MEMORY => MemoryKind::AcpiReclaimable,

        // Req #41: ذاكرة Boot Services يمكن استردادها بعد ExitBootServices.
        // EFI_BOOT_SERVICES_CODE/DATA → حرة (انتهت Boot Services وذاكرتها فارغة)
        EFI_BOOT_SERVICES_CODE |
        EFI_BOOT_SERVICES_DATA => MemoryKind::Free,

        // [Issue-2 Fix]: EFI_LOADER_CODE/DATA → Reserved مؤقتاً!
        // هذه المناطق تحتوي بيانات الإقلاع الحيّة:
        //   • BOOT_INFO static (يُمرَّر مرجعه للنواة)
        //   • KERNEL_STACK (المكدس النشط لحظة القفز)
        //   • CMDLINE_BUFFER و BOOT_LOG_BUFFER
        //   • kernel_pml4 (جداول الصفحات المحمَّل عليها CR3)
        //   • MMAP_BUFFER نفسه
        // النواة تنسخ ما تحتاجه من BootInfo ثم تُعلَّم هذه المناطق كـ Free
        // في init_pmm عبر mark_loader_data_free() بعد تهيئة جداول صفحاتها.
        EFI_LOADER_CODE |
        EFI_LOADER_DATA => MemoryKind::Reserved, // ← Bootloader-Reclaimable

        // Runtime Services — محجوزة للـ firmware حتى بعد ExitBootServices
        EFI_RUNTIME_SERVICES_CODE |
        EFI_RUNTIME_SERVICES_DATA |
        EFI_ACPI_MEMORY_NVS       |
        EFI_MEMORY_MAPPED_IO      |
        EFI_MEMORY_MAPPED_IO_PORT |
        EFI_PAL_CODE              |
        EFI_RESERVED_MEMORY_TYPE  => MemoryKind::Reserved,

        // كل شيء آخر غير معروف
        _ => MemoryKind::Reserved,
    }
}

// ══════════════════════════════════════════════════════════════════════════════
// NQ[1]: Initramfs & RAMDisk Memory Range Sanitization
// حماية نطاقات initramfs والـ RAMDisk من التخصيص الخاطئ كذاكرة حرة
// ══════════════════════════════════════════════════════════════════════════════

/// التحقق التقاطعي بين منطقة الذاكرة ونطاقات initramfs وRAMDisk
///
/// إذا كانت المنطقة ستُصنَّف كـ `Free` وتتقاطع مع initramfs أو RAMDisk،
/// يُجبر نوعها على `Reserved` لمنع PMM من تخصيصها والكتابة فوق بياناتها.
///
/// # الحجج
/// - `base`/`length`       : نطاق المنطقة الفيزيائية
/// - `kind`                : النوع الحالي (من efi_type_to_memory_kind أو framebuffer sanitizer)
/// - `initrd_start`/`initrd_size`   : نطاق initramfs (0 = غير موجود)
/// - `ramdisk_addr`/`ramdisk_size`  : نطاق RAMDisk (0 = غير موجود)
///
/// # يُرجع
/// النوع المُصحَّح — `Reserved` إذا كان هناك تقاطع، وإلا `kind` بلا تغيير
fn sanitize_region_against_initrd(
    base:         u64,
    length:       u64,
    kind:         MemoryKind,
    initrd_start: u64,
    initrd_size:  u64,
    ramdisk_addr: u64,
    ramdisk_size: u64,
) -> MemoryKind {
    // لا تأثير إذا لم تكن المنطقة حرة
    if kind != MemoryKind::Free {
        return kind;
    }

    let region_end = base.saturating_add(length);

    // فحص التقاطع مع initramfs
    if initrd_start != 0 && initrd_size != 0 {
        let initrd_end = initrd_start.saturating_add(initrd_size);
        if base < initrd_end && region_end > initrd_start {
            return MemoryKind::Reserved;
        }
    }

    // فحص التقاطع مع RAMDisk
    if ramdisk_addr != 0 && ramdisk_size != 0 {
        let ramdisk_end = ramdisk_addr.saturating_add(ramdisk_size);
        if base < ramdisk_end && region_end > ramdisk_addr {
            return MemoryKind::Reserved;
        }
    }

    kind
}

// ══════════════════════════════════════════════════════════════════════════════
// Req #48: GOP Framebuffer Memory Range Sanitization
// ══════════════════════════════════════════════════════════════════════════════

/// التحقق التقاطعي بين منطقة الذاكرة وبافر الشاشة GOP
///
/// إذا كانت المنطقة حرة وتتقاطع مع VRAM، يُجبر نوعها على `Reserved`
/// لمنع PMM من تخصيص صفحات الشاشة كذاكرة عادية.
///
/// # الحجج
/// - `base`/`length` : نطاق المنطقة الفيزيائية
/// - `kind`          : النوع الحالي (من efi_type_to_memory_kind)
/// - `fb_base`       : بداية بافر الشاشة الفيزيائي (0 = لا شاشة)
/// - `fb_size`       : حجم بافر الشاشة بالبايت (0 = لا شاشة)
///
/// # يُرجع
/// النوع المُصحَّح — `Reserved` إذا كان هناك تقاطع، وإلا `kind` بلا تغيير
pub fn sanitize_region_against_framebuffer(
    base:    u64,
    length:  u64,
    kind:    MemoryKind,
    fb_base: u64,
    fb_size: u64,
) -> MemoryKind {
    // لا تأثير إذا لم تكن المنطقة حرة أو لا توجد شاشة
    if kind != MemoryKind::Free || fb_base == 0 || fb_size == 0 {
        return kind;
    }

    let region_end = base.saturating_add(length);
    let fb_end     = fb_base.saturating_add(fb_size);

    // فحص التداخل الفيزيائي: [base, region_end) ∩ [fb_base, fb_end) ≠ ∅
    let overlaps = base < fb_end && region_end > fb_base;

    if overlaps {
        // حماية عتادية صريحة: VRAM ليست رام عادية!
        MemoryKind::Reserved
    } else {
        kind
    }
}

// ══════════════════════════════════════════════════════════════════════════════
// [Issue-2 Fix]: Live Boot Data Sanitization
// حماية بيانات الإقلاع الحيّة التي تسكن في EFI_LOADER_DATA/CODE
// ══════════════════════════════════════════════════════════════════════════════

/// التحقق التقاطعي بين منطقة الذاكرة وبيانات الإقلاع الحيّة
///
/// حتى لو صنّفنا EFI_LOADER_DATA كـ Reserved، قد توجد مناطق EFI_CONVENTIONAL
/// تتداخل مع هذه البيانات (نادر لكن ممكن على بعض firmware). هذه الدالة
/// تضمن أن أياً من المناطق الحيّة لا يُعطى للـ PMM.
///
/// المناطق المحمية:
/// - `boot_info_phys`   : BOOT_INFO static (مرجعه يُمرَّر للنواة)
/// - `stack_phys`       : KERNEL_STACK (المكدس النشط لحظة القفز)
/// - `mmap_buf_phys`    : MMAP_BUFFER (الخريطة التي نملأها الآن)
/// - `kernel_phys`      : صورة الكرنل في الذاكرة
/// - `kernel_pml4_phys` : جدول PML4 الذي سيُحمَّل CR3 عليه
struct LiveBootRanges {
    boot_info_phys:   u64,
    boot_info_size:   u64,
    stack_phys:       u64,
    stack_size:       u64,
    mmap_buf_phys:    u64,
    mmap_buf_size:    u64,
    kernel_phys:      u64,
    kernel_size:      u64,
    kernel_pml4_phys: u64,
}

fn sanitize_region_against_live_boot_data(
    base:   u64,
    length: u64,
    kind:   MemoryKind,
    live:   &LiveBootRanges,
) -> MemoryKind {
    // لا تأثير إذا لم تكن المنطقة حرة
    if kind != MemoryKind::Free {
        return kind;
    }

    let region_end = base.saturating_add(length);

    // دالة مساعدة: هل [base, region_end) يتقاطع مع [protected, protected+size)?
    let overlaps = |protected: u64, size: u64| -> bool {
        if protected == 0 || size == 0 { return false; }
        let prot_end = protected.saturating_add(size);
        base < prot_end && region_end > protected
    };

    // BOOT_INFO
    if overlaps(live.boot_info_phys, live.boot_info_size) { return MemoryKind::Reserved; }

    // KERNEL_STACK
    if overlaps(live.stack_phys, live.stack_size) { return MemoryKind::Reserved; }

    // MMAP_BUFFER
    if overlaps(live.mmap_buf_phys, live.mmap_buf_size) { return MemoryKind::Reserved; }

    // kernel image (ELF segments)
    if overlaps(live.kernel_phys, live.kernel_size) { return MemoryKind::Reserved; }

    // kernel_pml4 (صفحة واحدة 4KB)
    if live.kernel_pml4_phys != 0 && overlaps(live.kernel_pml4_phys, 4096) {
        return MemoryKind::Reserved;
    }

    kind
}
