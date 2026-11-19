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
const EFI_UNUSABLE_MEMORY:         u32 = 8;
const EFI_ACPI_RECLAIM_MEMORY:     u32 = 9;   // ← ACPI reclaimable
const EFI_ACPI_MEMORY_NVS:         u32 = 10;
const EFI_MEMORY_MAPPED_IO:        u32 = 11;
const EFI_MEMORY_MAPPED_IO_PORT:   u32 = 12;
const EFI_PAL_CODE:                u32 = 13;
const EFI_PERSISTENT_MEMORY:       u32 = 14;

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
pub fn fill_boot_info(
    memory_map_ptr:  *const u8,
    memory_map_size: usize,
    descriptor_size: usize,
    boot_info:       &mut BootInfo,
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

        // add_region يرجع Err عند امتلاء المصفوفة — لا إسقاط صامت
        if let Err(_e) = boot_info.add_region(base, length, kind) {
            // المصفوفة امتلأت (256 منطقة) — رسالة تشخيصية وإيقاف آمن
            unsafe {
                crate::serial_print("[mmap] FATAL: memory map overflow (>256 regions), halting\r\n");
                loop { core::arch::asm!("hlt"); }
            }
        }
    }
}

/// تحويل EFI memory type → MemoryKind للنواة
fn efi_type_to_memory_kind(efi_type: u32) -> MemoryKind {
    match efi_type {
        // ذاكرة حرة — يستخدمها PMM مباشرةً
        EFI_CONVENTIONAL_MEMORY => MemoryKind::Free,

        // ACPI reclaimable — يمكن تحريرها بعد ACPI init
        EFI_ACPI_RECLAIM_MEMORY => MemoryKind::AcpiReclaimable,

        // Boot Services code/data — تُحرَّر بعد ExitBootServices نظرياً
        // لكننا نحجزها كـ Reserved لأن:
        // - BOOT_INFO static تسكن فيها
        // - KERNEL_STACK static تسكن فيها
        // - النواة ستحررها يدوياً بعد تهيئتها
        EFI_BOOT_SERVICES_CODE |
        EFI_BOOT_SERVICES_DATA |
        EFI_LOADER_CODE        |
        EFI_LOADER_DATA        => MemoryKind::Reserved,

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
