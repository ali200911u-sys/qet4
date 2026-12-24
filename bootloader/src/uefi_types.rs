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

// DeviceTree Blob (DTB / FDT) Configuration Table GUID (UEFI Spec 2.10)
pub const EFI_DTB_TABLE_GUID: EfiGuid = EfiGuid {
    data1: 0xB1B6_21D5,
    data2: 0xF19C,
    data3: 0x41A5,
    data4: [0x83, 0x0B, 0xD9, 0x15, 0x2C, 0x69, 0xAA, 0xE0],
};

// ── EFI_DEVICE_PATH_PROTOCOL ─────────────────────────────────────────────────
// UEFI Spec 2.10 §10.2 — Device Path Protocol
// [Issue-3 Fix]: تعريف كامل لـ DevicePath لدعم chainload_efi_target الصحيح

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
    /// HandleProtocol — Req #47: نستخدمها للحصول على EFI_LOADED_IMAGE_PROTOCOL
    pub handle_protocol: unsafe extern "efiapi" fn(
        handle:   EfiHandle,
        protocol: *const EfiGuid,
        interface: *mut *mut core::ffi::c_void,
    ) -> EfiStatus,
    pub _reserved:                     *const core::ffi::c_void,
    pub _register_protocol_notify:     *const core::ffi::c_void,
    pub _locate_handle:                *const core::ffi::c_void,
    pub _locate_device_path:           *const core::ffi::c_void,
    pub _install_configuration_table:  *const core::ffi::c_void,

    // Image Services — Req #71: LoadImage/StartImage/UnloadImage
    pub load_image: unsafe extern "efiapi" fn(
        boot_policy:        EfiBoolean,
        parent_image:       EfiHandle,
        device_path:        *mut core::ffi::c_void, // EFI_DEVICE_PATH_PROTOCOL*
        source_buffer:      *mut core::ffi::c_void,
        source_size:        u64,
        image_handle:       *mut EfiHandle,
    ) -> EfiStatus,

    pub start_image: unsafe extern "efiapi" fn(
        image_handle:    EfiHandle,
        exit_data_size:  *mut u64,
        exit_data:       *mut *mut u16,
    ) -> EfiStatus,

    pub _exit: *const core::ffi::c_void,

    pub unload_image: unsafe extern "efiapi" fn(
        image_handle: EfiHandle,
    ) -> EfiStatus,

    pub exit_boot_services: unsafe extern "efiapi" fn(
        image_handle: EfiHandle,
        map_key:      u64,
    ) -> EfiStatus,

    // Miscellaneous Services
    pub _get_next_monotonic_count: *const core::ffi::c_void,

    /// Req #75: stall — تأخير بالميكروثانية (لاختبار الذاكرة)
    pub stall: unsafe extern "efiapi" fn(
        microseconds: u64,
    ) -> EfiStatus,

    /// Req #81: set_watchdog_timer — تسليح/إلغاء تسليح حارس الجمود العتادي
    pub set_watchdog_timer: unsafe extern "efiapi" fn(
        timeout:       u64,          // 0 = تعطيل، N = مهلة بالثواني
        watchdog_code: u64,          // رمز الخطأ المُرسَل عند انتهاء المهلة
        data_size:     u64,          // 0 = لا بيانات إضافية
        watchdog_data: *const u16,   // NULL = لا بيانات
    ) -> EfiStatus,

    // Driver Support Services — نتجاهلها (2 دوال)
    pub _connect_controller:    *const core::ffi::c_void,
    pub _disconnect_controller: *const core::ffi::c_void,

    // Open/Close Protocol
    pub _open_protocol:                    *const core::ffi::c_void,
    pub _close_protocol:                   *const core::ffi::c_void,
    pub _open_protocol_information:        *const core::ffi::c_void,

    // Library Services
    pub _protocols_per_handle:             *const core::ffi::c_void,

    /// Req #72: locate_handle_buffer — اكتشاف كل وحدات التخزين المتصلة
    pub locate_handle_buffer: unsafe extern "efiapi" fn(
        search_type: u32,          // ByProtocol = 2
        protocol:    *const EfiGuid,
        search_key:  *mut core::ffi::c_void,
        no_handles:  *mut u64,
        buffer:      *mut *mut EfiHandle,
    ) -> EfiStatus,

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
// Req #74: reset_system + set_variable للتحكم بطاقة المنصة

/// نوع إعادة الضبط — UEFI Spec 2.10 §8.5.1
#[repr(u32)]
#[derive(Clone, Copy, Debug)]
pub enum EfiResetType {
    EfiResetCold     = 0, // إعادة تشغيل باردة (تصفير كهربائي كامل)
    EfiResetWarm     = 1, // إعادة تشغيل دافئة (بدون قطع تغذية الذاكرة)
    EfiResetShutdown = 2, // إيقاف كامل (ACPI S5)
    EfiResetPlatformSpecific = 3, // خاص بالمنصة
}

#[repr(C)]
pub struct EfiRuntimeServices {
    pub hdr: EfiTableHeader,

    // Variable Services — Req #74: SetVariable + Req #82: GetVariable + SetVariable NVRAM
    pub get_variable: unsafe extern "efiapi" fn(
        variable_name: *const u16,
        vendor_guid:   *const EfiGuid,
        attributes:    *mut u32,
        data_size:     *mut u64,
        data:          *mut core::ffi::c_void,
    ) -> EfiStatus,
    pub _get_next_variable_name:    *const core::ffi::c_void,
    pub set_variable: unsafe extern "efiapi" fn(
        variable_name: *const u16,
        vendor_guid:   *const EfiGuid,
        attributes:    u32,
        data_size:     u64,
        data:          *const core::ffi::c_void,
    ) -> EfiStatus,

    // Time Services — نتجاهلها (4 دوال)
    pub _get_time:              *const core::ffi::c_void,
    pub _set_time:              *const core::ffi::c_void,
    pub _get_wakeup_time:       *const core::ffi::c_void,
    pub _set_wakeup_time:       *const core::ffi::c_void,

    // Virtual Memory Services — نتجاهلها (2 دوال)
    pub _set_virtual_address_map: *const core::ffi::c_void,
    pub _convert_pointer:          *const core::ffi::c_void,

    // Misc Services
    pub _get_next_high_mono_count: *const core::ffi::c_void,

    /// Req #74: reset_system — إعادة تشغيل / إيقاف / BIOS Setup
    pub reset_system: unsafe extern "efiapi" fn(
        reset_type:   EfiResetType,
        reset_status: EfiStatus,
        data_size:    u64,
        reset_data:   *const core::ffi::c_void,
    ) -> !,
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

    /// Req #55: write — لكتابة سجل الإقلاع في boot.log
    pub write: unsafe extern "efiapi" fn(
        this:        *mut EfiFileProtocol,
        buffer_size: *mut u64,
        buffer:      *mut core::ffi::c_void,
    ) -> EfiStatus,

    pub get_position: unsafe extern "efiapi" fn(
        this:     *mut EfiFileProtocol,
        position: *mut u64,
    ) -> EfiStatus,

    pub set_position: unsafe extern "efiapi" fn(
        this:     *mut EfiFileProtocol,
        position: u64,
    ) -> EfiStatus,

    pub get_info: unsafe extern "efiapi" fn(
        this:        *mut EfiFileProtocol,
        information_type: *const EfiGuid,
        buffer_size: *mut u64,
        buffer:      *mut core::ffi::c_void,
    ) -> EfiStatus,
    pub _set_info: *const core::ffi::c_void,
    /// Req #55: flush — يضمن كتابة البيانات على القرص
    pub flush: unsafe extern "efiapi" fn(
        this: *mut EfiFileProtocol,
    ) -> EfiStatus,
}

// ── Req #47: EFI_LOADED_IMAGE_PROTOCOL ───────────────────────────────────────
// UEFI Spec 2.10 Section 9.1 — يتيح قراءة وسائط سطر أوامر الإقلاع

/// GUID لبروتوكول EFI_LOADED_IMAGE_PROTOCOL
/// من UEFI Spec: {5B1B31A1-9B62-11D2-3F11-00A0C969723B}
pub const EFI_LOADED_IMAGE_PROTOCOL_GUID: EfiGuid = EfiGuid {
    data1: 0x5B1B_31A1,
    data2: 0x9B62,
    data3: 0x11D2,
    data4: [0x8F, 0x11, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B],
};

/// GUID لـ EFI_FILE_INFO: {09576E92-6D3F-11D2-8E39-00A0C969723B}
pub const EFI_FILE_INFO_GUID: EfiGuid = EfiGuid {
    data1: 0x0957_6E92,
    data2: 0x6D3F,
    data3: 0x11D2,
    data4: [0x8E, 0x39, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B],
};

/// هيكل EFI_LOADED_IMAGE_PROTOCOL — نُعرّف فقط الحقول التي نقرأها
#[repr(C)]
pub struct EfiLoadedImageProtocol {
    pub revision:           u32,
    pub parent_handle:      EfiHandle,
    pub system_table:       *mut core::ffi::c_void,
    pub device_handle:      EfiHandle,
    pub file_path:          *mut core::ffi::c_void,
    pub reserved:           *mut core::ffi::c_void,
    pub load_options_size:  u32,       // حجم LoadOptions بالبايت (UTF-16)
    pub load_options:       *const u16, // مؤشر لنص الوسائط بـ UTF-16
}


// ── Req #52: EFI_EDID_ACTIVE_PROTOCOL ────────────────────────────────────────
// UEFI Spec 2.10 — EDID (Extended Display Identification Data) للدقة الأصلية للشاشة
// GUID: {BD8C1056-9F36-44EC-92A8-A6337F817986}

pub const EFI_EDID_ACTIVE_PROTOCOL_GUID: EfiGuid = EfiGuid {
    data1: 0xBD8C_1056,
    data2: 0x9F36,
    data3: 0x44EC,
    data4: [0x92, 0xA8, 0xA6, 0x33, 0x7F, 0x81, 0x79, 0x86],
};

/// بيانات EDID من الشاشة المتصلة
#[repr(C)]
pub struct EfiEdidProtocol {
    /// حجم بيانات EDID بالبايت (عادةً 128 أو 256)
    pub size_of_edid: u32,
    /// مؤشر لبيانات EDID الخام (NULL إذا لم تكن متوفرة)
    pub edid: *const u8,
}

// ── Req #66: EFI_MP_SERVICES_PROTOCOL — اكتشاف عدد الأنوية ──────────────────
// UEFI Spec 2.10 §14.4 — Multi-Processor Services Protocol
// GUID: {3FDDA605-A76E-4F46-AD29-12F4531B3D08}

pub const EFI_MP_SERVICES_PROTOCOL_GUID: EfiGuid = EfiGuid {
    data1: 0x3FDD_A605,
    data2: 0xA76E,
    data3: 0x4F46,
    data4: [0xAD, 0x29, 0x12, 0xF4, 0x53, 0x1B, 0x3D, 0x08],
};

/// EFI_MP_SERVICES_PROTOCOL — نُعرّف فقط الدوال التي نستخدمها
#[repr(C)]
pub struct EfiMpServicesProtocol {
    pub get_number_of_processors: unsafe extern "efiapi" fn(
        this:               *mut EfiMpServicesProtocol,
        number_of_cpus:     *mut usize,
        number_of_enabled:  *mut usize,
    ) -> EfiStatus,
    pub _get_processor_info: *const core::ffi::c_void,
    pub _startup_all_aps:    *const core::ffi::c_void,
    pub _startup_this_ap:    *const core::ffi::c_void,
    pub _switch_bsp:         *const core::ffi::c_void,
    pub _enable_disable_ap:  *const core::ffi::c_void,
    pub _who_am_i:           *const core::ffi::c_void,
}

// ── Req #69: EFI_SIMPLE_TEXT_INPUT — قراءة مدخلات المستخدم ──────────────────
// UEFI Spec 2.10 §12.3

/// مفتاح لوحة مفاتيح من UEFI
#[repr(C)]
pub struct EfiInputKey {
    pub scan_code:    u16,  // 0x17 = ESC
    pub unicode_char: u16,  // 0x0020 = Space
}

/// EFI_SIMPLE_TEXT_INPUT_PROTOCOL — واجهة قراءة لوحة المفاتيح
#[repr(C)]
pub struct EfiSimpleTextInputProtocol {
    pub reset: *const core::ffi::c_void,
    pub read_key_stroke: unsafe extern "efiapi" fn(
        this: *mut EfiSimpleTextInputProtocol,
        key:  *mut EfiInputKey,
    ) -> EfiStatus,
    pub wait_for_key: *mut core::ffi::c_void,
}

// ── Req #70: EFI_TCG2_PROTOCOL — TPM 2.0 Measured Boot ──────────────────────
// TCG EFI Protocol Specification — GUID: {607F766C-7455-42BE-930B-03A16832FA60}

pub const EFI_TCG2_PROTOCOL_GUID: EfiGuid = EfiGuid {
    data1: 0x607F_766C,
    data2: 0x7455,
    data3: 0x42BE,
    data4: [0x93, 0x0B, 0x03, 0xA1, 0x68, 0x32, 0xFA, 0x60],
};

/// EFI_TCG2_PROTOCOL — نُعرّف فقط hash_log_extend_event
#[repr(C)]
pub struct EfiTcg2Protocol {
    pub get_capability:        *const core::ffi::c_void,
    pub get_event_log:         *const core::ffi::c_void,
    pub hash_log_extend_event: unsafe extern "efiapi" fn(
        this:         *mut EfiTcg2Protocol,
        flags:        u64,
        data_to_hash: u64,
        data_len:     u64,
        event:        *const core::ffi::c_void,
    ) -> EfiStatus,
    pub _submit_command: *const core::ffi::c_void,
}

// ── Req #79: SMBIOS Table GUIDs ──────────────────────────────────────────────
// SMBIOS 3.0+ (64-bit): {F2FD1544-9794-4A2C-992E-E5BBCF20E394}
// SMBIOS 2.x (32-bit): {EB9D2D31-2D88-11D3-9A16-0090273FC14D}

pub const SMBIOS3_TABLE_GUID: EfiGuid = EfiGuid {
    data1: 0xF2FD_1544,
    data2: 0x9794,
    data3: 0x4A2C,
    data4: [0x99, 0x2E, 0xE5, 0xBB, 0xCF, 0x20, 0xE3, 0x94],
};

pub const SMBIOS_TABLE_GUID: EfiGuid = EfiGuid {
    data1: 0xEB9D_2D31,
    data2: 0x2D88,
    data3: 0x11D3,
    data4: [0x9A, 0x16, 0x00, 0x90, 0x27, 0x3F, 0xC1, 0x4D],
};

/// ترويسة SMBIOS 3.0 (64-bit) — _SM3_
#[repr(C, packed)]
pub struct Smbios3EntryPoint {
    pub anchor:          [u8; 5],
    pub checksum:        u8,
    pub length:          u8,
    pub major:           u8,
    pub minor:           u8,
    pub docrev:          u8,
    pub entry_point_rev: u8,
    pub _reserved:       u8,
    pub max_struct_size: u32,
    pub table_addr:      u64, // العنوان الفيزيائي 64-bit
    pub table_length:    u32,
}

/// ترويسة SMBIOS 2.x (32-bit) — _SM_
#[repr(C, packed)]
pub struct Smbios2EntryPoint {
    pub anchor:          [u8; 4],
    pub checksum:        u8,
    pub length:          u8,
    pub major:           u8,
    pub minor:           u8,
    pub max_struct_size: u16,
    pub entry_point_rev: u8,
    pub _formatted:      [u8; 5],
    pub dmi_anchor:      [u8; 5],
    pub dmi_checksum:    u8,
    pub table_length:    u16,
    pub table_addr:      u32, // العنوان الفيزيائي 32-bit
    pub num_structs:     u16,
    pub bcd_revision:    u8,
}

/// ترويسة هيكل SMBIOS العام
#[repr(C, packed)]
pub struct SmbiosHeader {
    pub struct_type: u8,
    pub length:      u8,
    pub handle:      u16,
}

// ── Req #80: EFI_RNG_PROTOCOL ────────────────────────────────────────────────
// UEFI Spec 2.10 §37.5
// GUID: {3152BCA5-EADE-433D-862E-C01CDC291F44}

pub const EFI_RNG_PROTOCOL_GUID: EfiGuid = EfiGuid {
    data1: 0x3152_BCA5,
    data2: 0xEADE,
    data3: 0x433D,
    data4: [0x86, 0x2E, 0xC0, 0x1C, 0xDC, 0x29, 0x1F, 0x44],
};

/// EFI_RNG_PROTOCOL — توليد أرقام عشوائية تشفيرية
#[repr(C)]
pub struct EfiRngProtocol {
    pub get_info: *const core::ffi::c_void,
    pub get_rng: unsafe extern "efiapi" fn(
        this:        *mut EfiRngProtocol,
        rng_algo:    *const core::ffi::c_void,
        rng_val_len: u64,
        rng_val:     *mut u8,
    ) -> EfiStatus,
}

// ── Req #82: EFI Global Variable GUID ───────────────────────────────────────
// GUID: {8BE4DF61-93CA-11D2-AA0D-00E098032B8C}
// يُستخدم للوصول لمتغيرات NVRAM العالمية: BootOrder، BootNext، SecureBoot …

pub const EFI_GLOBAL_VARIABLE_GUID: EfiGuid = EfiGuid {
    data1: 0x8BE4_DF61,
    data2: 0x93CA,
    data3: 0x11D2,
    data4: [0xAA, 0x0D, 0x00, 0xE0, 0x98, 0x03, 0x2B, 0x8C],
};

/// أعلام متغيرات NVRAM (EFI_VARIABLE_*)
pub const EFI_VARIABLE_NON_VOLATILE:       u32 = 0x0000_0001;
pub const EFI_VARIABLE_BOOTSERVICE_ACCESS: u32 = 0x0000_0002;
pub const EFI_VARIABLE_RUNTIME_ACCESS:     u32 = 0x0000_0004;
/// أعلام مُدمجة للمتغيرات الدائمة (NV+BS+RT)
pub const EFI_VARIABLE_ATTRS_STD: u32 =
    EFI_VARIABLE_NON_VOLATILE | EFI_VARIABLE_BOOTSERVICE_ACCESS | EFI_VARIABLE_RUNTIME_ACCESS;

/// [Issue-3 Fix]: EFI_BUFFER_TOO_SMALL — الـ buffer أصغر من اللازم
/// يُرجعه get_variable عندما يكون data_size أصغر من الحجم الفعلي
pub const EFI_BUFFER_TOO_SMALL: EfiStatus = 0x8000_0000_0000_0005;
