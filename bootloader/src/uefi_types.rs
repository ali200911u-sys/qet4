// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// bootloader/src/uefi_types.rs
//
// تعريفات UEFI FFI الخام — بدون أي crate خارجي
// مستخرجة من UEFI Specification 2.10
// جميع الدوال تستخدم "efiapi" calling convention (= MS x64 على x86_64)

// ── أنواع UEFI الأساسية ───────────────────────────────────────────────────

pub type EfiStatus  = u64;
pub type EfiHandle  = *mut core::ffi::c_void;
pub type EfiBoolean = u8;

pub const EFI_SUCCESS: EfiStatus = 0;

/// نوع تخصيص الذاكرة — UEFI Spec 2.10 EFI_ALLOCATE_TYPE
/// استخدام enum بدلاً من الأرقام الخام لمنع تكرار خطأ 1 vs 2
#[repr(u32)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AllocateType {
    AllocateAnyPages   = 0, // احجز أي صفحات متاحة
    AllocateMaxAddress = 1, // احجز في أي مكان ≤ memory
    AllocateAddress    = 2, // احجز تحديداً عند العنوان المحدد
}

/// GUID — معرّف فريد لكل بروتوكول
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct EfiGuid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

// ── EFI_TABLE_HEADER ─────────────────────────────────────────────────────

#[repr(C)]
pub struct EfiTableHeader {
    pub signature:   u64,
    pub revision:    u32,
    pub header_size: u32,
    pub crc32:       u32,
    pub reserved:    u32,
}

// ── EFI_SIMPLE_TEXT_OUTPUT_PROTOCOL ──────────────────────────────────────

#[repr(C)]
pub struct EfiSimpleTextOutputProtocol {
    pub reset:             *const core::ffi::c_void,
    pub output_string: unsafe extern "efiapi" fn(
        this:   *mut EfiSimpleTextOutputProtocol,
        string: *const u16,
    ) -> EfiStatus,
    // بقية الدوال — نتجاهلها
    pub _rest: [*const core::ffi::c_void; 7],
}

// ── EFI_MEMORY_DESCRIPTOR ─────────────────────────────────────────────────
// من UEFI Spec — حجمه قد يكون أكبر من sizeof (firmware-specific attributes)

#[repr(C)]
pub struct EfiMemoryDescriptor {
    pub memory_type:       u32,
    pub _pad:              u32,
    pub physical_start:    u64,
    pub virtual_start:     u64,
    pub number_of_pages:   u64,
    pub attribute:         u64,
}

// ── EFI_CONFIGURATION_TABLE ───────────────────────────────────────────────

#[repr(C)]
pub struct EfiConfigurationTable {
    pub vendor_guid:  EfiGuid,
    pub vendor_table: *mut core::ffi::c_void,
}

// ACPI GUIDs
pub const EFI_ACPI_20_TABLE_GUID: EfiGuid = EfiGuid {
    data1: 0x8868_E871,
    data2: 0xE4F1,
    data3: 0x11D3,
    data4: [0xBC, 0x22, 0x00, 0x80, 0xC7, 0x3C, 0x88, 0x81],
};

pub const ACPI_TABLE_GUID: EfiGuid = EfiGuid {
    data1: 0xEB9D_2D30,
    data2: 0x2D88,
    data3: 0x11D3,
    data4: [0x9A, 0x16, 0x00, 0x90, 0x27, 0x3F, 0xC1, 0x4D],
};

// ── EFI_BOOT_SERVICES ────────────────────────────────────────────────────
// نُعرّف فقط الدوال التي نستخدمها

#[repr(C)]
pub struct EfiBootServices {
    pub hdr: EfiTableHeader,

    // Task Priority Services — نتجاهلها
    pub _raise_tpl:   *const core::ffi::c_void,
    pub _restore_tpl: *const core::ffi::c_void,

    // Memory Services
    pub allocate_pages: unsafe extern "efiapi" fn(
        allocate_type: AllocateType, // UEFI Spec 2.10 EFI_ALLOCATE_TYPE
        memory_type:   u32,          // EFI_MEMORY_TYPE
        pages:         u64,
        memory:        *mut u64,
    ) -> EfiStatus,

    pub free_pages: unsafe extern "efiapi" fn(
        memory: u64,
        pages:  u64,
    ) -> EfiStatus,

    pub get_memory_map: unsafe extern "efiapi" fn(
        memory_map_size:  *mut u64,
        memory_map:       *mut EfiMemoryDescriptor,
        map_key:          *mut u64,
        descriptor_size:  *mut u64,
        descriptor_ver:   *mut u32,
    ) -> EfiStatus,

    pub allocate_pool: unsafe extern "efiapi" fn(
        pool_type: u32,
        size:      u64,
        buffer:    *mut *mut core::ffi::c_void,
    ) -> EfiStatus,

    pub free_pool: unsafe extern "efiapi" fn(
        buffer: *mut core::ffi::c_void,
    ) -> EfiStatus,

    // Event Services — نتجاهلها (5 دوال)
    pub _create_event:   *const core::ffi::c_void,
    pub _set_timer:      *const core::ffi::c_void,
    pub _wait_for_event: *const core::ffi::c_void,
    pub _signal_event:   *const core::ffi::c_void,
    pub _close_event:    *const core::ffi::c_void,
    pub _check_event:    *const core::ffi::c_void,

    // Protocol Handler Services — نتجاهل معظمها (9 دوال)
    pub _install_protocol_interface:   *const core::ffi::c_void,
    pub _reinstall_protocol_interface: *const core::ffi::c_void,
    pub _uninstall_protocol_interface: *const core::ffi::c_void,
    pub _handle_protocol:              *const core::ffi::c_void,
    pub _reserved:                     *const core::ffi::c_void,
    pub _register_protocol_notify:     *const core::ffi::c_void,
    pub _locate_handle:                *const core::ffi::c_void,
    pub _locate_device_path:           *const core::ffi::c_void,
    pub _install_configuration_table:  *const core::ffi::c_void,

    // Image Services
    pub _load_image:    *const core::ffi::c_void,
    pub _start_image:   *const core::ffi::c_void,
    pub _exit:          *const core::ffi::c_void,
    pub _unload_image:  *const core::ffi::c_void,

    pub exit_boot_services: unsafe extern "efiapi" fn(
        image_handle: EfiHandle,
        map_key:      u64,
    ) -> EfiStatus,

    // Miscellaneous Services — نتجاهل بعضها
    pub _get_next_monotonic_count: *const core::ffi::c_void,
    pub _stall:                    *const core::ffi::c_void,
    pub _set_watchdog_timer:       *const core::ffi::c_void,

    // Driver Support Services — نتجاهلها (3 دوال)
    pub _connect_controller:    *const core::ffi::c_void,
    pub _disconnect_controller: *const core::ffi::c_void,

    // Open/Close Protocol
    pub _open_protocol:                    *const core::ffi::c_void,
    pub _close_protocol:                   *const core::ffi::c_void,
    pub _open_protocol_information:        *const core::ffi::c_void,

    // Library Services
    pub _protocols_per_handle:             *const core::ffi::c_void,
    pub _locate_handle_buffer:             *const core::ffi::c_void,

    pub locate_protocol: unsafe extern "efiapi" fn(
        protocol:     *const EfiGuid,
        registration: *mut core::ffi::c_void,
        interface:    *mut *mut core::ffi::c_void,
    ) -> EfiStatus,

    pub _install_multiple_protocol_interfaces:   *const core::ffi::c_void,
    pub _uninstall_multiple_protocol_interfaces: *const core::ffi::c_void,

    // CRC32
    pub _calculate_crc32: *const core::ffi::c_void,

    // Memory Utility
    pub _copy_mem:  *const core::ffi::c_void,
    pub _set_mem:   *const core::ffi::c_void,
    pub _create_event_ex: *const core::ffi::c_void,
}

// ── EFI_RUNTIME_SERVICES ─────────────────────────────────────────────────
// نُعرّف الـ header فقط — لا نستخدم RT services

#[repr(C)]
pub struct EfiRuntimeServices {
    pub hdr: EfiTableHeader,
    // نتجاهل بقية الدوال
}

// ── EFI_SYSTEM_TABLE ─────────────────────────────────────────────────────

#[repr(C)]
pub struct EfiSystemTable {
    pub hdr:                  EfiTableHeader,
    pub firmware_vendor:      *const u16,
    pub firmware_revision:    u32,
    pub _pad:                 u32,
    pub console_in_handle:    EfiHandle,
    pub con_in:               *mut core::ffi::c_void,
    pub console_out_handle:   EfiHandle,
    pub con_out:              *mut EfiSimpleTextOutputProtocol,
    pub standard_error_handle: EfiHandle,
    pub std_err:              *mut EfiSimpleTextOutputProtocol,
    pub runtime_services:     *mut EfiRuntimeServices,
    pub boot_services:        *mut EfiBootServices,
    pub number_of_table_entries: u64,
    pub configuration_table:  *const EfiConfigurationTable,
}

// ── EFI_SIMPLE_FILE_SYSTEM_PROTOCOL ──────────────────────────────────────

// GUID: {964E5B22-6459-11D2-8E39-00A0C969723B}
pub const EFI_SIMPLE_FILE_SYSTEM_PROTOCOL_GUID: EfiGuid = EfiGuid {
    data1: 0x964E_5B22,
    data2: 0x6459,
    data3: 0x11D2,
    data4: [0x8E, 0x39, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B],
};

#[repr(C)]
pub struct EfiSimpleFileSystemProtocol {
    pub revision:    u64,
    pub open_volume: unsafe extern "efiapi" fn(
        this: *mut EfiSimpleFileSystemProtocol,
        root: *mut *mut EfiFileProtocol,
    ) -> EfiStatus,
}

// ── EFI_FILE_PROTOCOL ────────────────────────────────────────────────────

pub const EFI_FILE_MODE_READ: u64 = 0x0000_0000_0000_0001;

#[repr(C)]
pub struct EfiFileProtocol {
    pub revision: u64,

    pub open: unsafe extern "efiapi" fn(
        this:       *mut EfiFileProtocol,
        new_handle: *mut *mut EfiFileProtocol,
        file_name:  *const u16,
        open_mode:  u64,
        attributes: u64,
    ) -> EfiStatus,

    pub close: unsafe extern "efiapi" fn(
        this: *mut EfiFileProtocol,
    ) -> EfiStatus,

    pub _delete: *const core::ffi::c_void,

    pub read: unsafe extern "efiapi" fn(
        this:        *mut EfiFileProtocol,
        buffer_size: *mut u64,
        buffer:      *mut core::ffi::c_void,
    ) -> EfiStatus,

    pub _write: *const core::ffi::c_void,

    pub get_position: unsafe extern "efiapi" fn(
        this:     *mut EfiFileProtocol,
        position: *mut u64,
    ) -> EfiStatus,

    pub set_position: unsafe extern "efiapi" fn(
        this:     *mut EfiFileProtocol,
        position: u64,
    ) -> EfiStatus,

    pub _get_info: *const core::ffi::c_void,
    pub _set_info: *const core::ffi::c_void,
    pub _flush:    *const core::ffi::c_void,
}
