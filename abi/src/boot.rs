// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports)]
// abi/src/boot.rs
//
// عقد الإقلاع الموحد — ABI بين البوتلودر والنواة
// ================================================
// ⚠️ repr(C) إلزامي على كل تركيب — النواة تقرأها بـ raw pointer
// ⚠️ لا تُعدّل ترتيب الحقول بدون رفع ABI_VERSION

use crate::layout::{MAX_MEMORY_REGIONS, PAGE_SIZE};

// ── صمام الأمان ──────────────────────────────────────────────────────────────

/// القيمة السحرية: "qet4boot" بترميز ASCII → little-endian u64
/// q=0x71 e=0x65 t=0x74 4=0x34 b=0x62 o=0x6F o=0x6F t=0x74
pub const BOOT_MAGIC: u64 = 0x746F_6F62_3474_6571;

/// رقم إصدار الـ ABI — يُرفع عند أي تغيير غير متوافق
pub const ABI_VERSION: u32 = 1;

/// أخطاء التحقق من صحة BootInfo
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootValidateError {
    /// القيمة السحرية تالفة — الهيكل لم يُملأ من البوتلودر
    BadMagic,
    /// إصدار ABI غير متوافق
    VersionMismatch,
    /// حجم الهيكل المُسجَّل لا يطابق sizeof(BootInfo)
    SizeMismatch,
    /// عدد المناطق يتجاوز MAX_MEMORY_REGIONS
    RegionCountOverflow,
    /// منطقة ذاكرة: base + length تجاوز u64::MAX
    RegionAddressOverflow,
}

// ── أنواع الذاكرة ─────────────────────────────────────────────────────────────

/// نوع منطقة الذاكرة — متوافق مع لغة السي، حجم 32 بت صريح
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryKind {
    Free            = 0,
    Reserved        = 1,
    AcpiReclaimable = 2,
    Unknown         = 3,
}

/// منطقة ذاكرة فيزيائية واحدة
///
/// # تضمينات ABI
/// - `repr(C)` ← ترتيب حقول C إلزامي
/// - الحجم = 24 بايت بالضبط (u64 + u64 + u32 + u32_pad)
/// - `kind_raw` بدلاً من `MemoryKind` مباشرةً لحماية رست من UB
///   عند وصول قيمة firmware غير معروفة
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct MemoryRegion {
    pub base:     u64,  // العنوان الفيزيائي للبداية
    pub length:   u64,  // الطول بالبايت
    pub kind_raw: u32,  // MemoryKind كرقم خام (يُحوَّل بأمان عبر kind())
    pub _pad:     u32,  // حشو المحاذاة — دائماً 0
}

impl MemoryRegion {
    pub const fn empty() -> Self {
        MemoryRegion { base: 0, length: 0, kind_raw: MemoryKind::Unknown as u32, _pad: 0 }
    }

    /// تحويل آمن: يفحص kind_raw ويرجع None لأي قيمة firmware غير معروفة
    pub fn kind(&self) -> Option<MemoryKind> {
        match self.kind_raw {
            0 => Some(MemoryKind::Free),
            1 => Some(MemoryKind::Reserved),
            2 => Some(MemoryKind::AcpiReclaimable),
            3 => Some(MemoryKind::Unknown),
            _ => None, // قيمة firmware مجهولة — تُعامل كـ Reserved في المستدعي
        }
    }
}

// ── معلومات الـ Framebuffer ───────────────────────────────────────────────────

/// بيانات شاشة UEFI GOP
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct FramebufferInfo {
    pub phys_base: u64,  // العنوان الفيزيائي لبداية الـ framebuffer
    pub pitch:     u32,  // bytes per row
    pub width:     u32,  // عرض الشاشة بالبكسل
    pub height:    u32,  // ارتفاع الشاشة بالبكسل
    pub bpp:       u8,   // bits per pixel (32 مع UEFI GOP)
    pub r_pos:     u8,   // موضع قناة Red بالبتات
    pub g_pos:     u8,   // موضع قناة Green بالبتات
    pub b_pos:     u8,   // موضع قناة Blue بالبتات
}

// ── نوع البوتلودر ─────────────────────────────────────────────────────────────

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootloaderKind {
    Unknown    = 0,
    Multiboot2 = 1,
    Uefi       = 2,
}

// ── هيكل الإقلاع الموحد ──────────────────────────────────────────────────────

/// بنية الإقلاع الموحدة — تُمرر من البوتلودر لـ kernel_main
///
/// # ترتيب الحقول (ABI ثابت)
/// ```
/// [0x00] magic          : u64
/// [0x08] abi_version    : u32
/// [0x0C] struct_size    : u32
/// [0x10] region_count   : u32
/// [0x14] _pad1          : u32
/// [0x18] regions        : [MemoryRegion; 256]  (256 × 24 = 6144 bytes)
/// [0x18 + 6144 = 0x1818] fb_present  : u32
/// [0x181C] _pad2        : u32
/// [0x1820] fb           : FramebufferInfo
/// [0x1838] acpi_rsdp    : u64
/// [0x1840] bootloader_kind : u32
/// [0x1844] _pad3        : u32
/// ```
#[repr(C)]
pub struct BootInfo {
    pub magic:          u64,
    pub abi_version:    u32,
    pub struct_size:    u32,  // sizeof(BootInfo) — للتحقق من مطابقة الإصدار
    pub region_count:   u32,
    pub _pad1:          u32,
    pub regions:        [MemoryRegion; MAX_MEMORY_REGIONS],
    /// علم وجود الشاشة (1 = موجودة، 0 = غير موجودة)
    /// نستبدل Option<FramebufferInfo> لضمان تخطيط C ثابت
    pub fb_present:     u32,
    pub _pad2:          u32,
    pub fb:             FramebufferInfo,
    pub acpi_rsdp:      u64,
    pub bootloader_kind: BootloaderKind,
    pub _pad3:          u32,
}

impl BootInfo {
    /// إنشاء BootInfo فارغة صالحة للبوتلودر
    pub const fn empty() -> Self {
        BootInfo {
            magic:          BOOT_MAGIC,
            abi_version:    ABI_VERSION,
            struct_size:    core::mem::size_of::<BootInfo>() as u32,
            region_count:   0,
            _pad1:          0,
            regions:        [MemoryRegion::empty(); MAX_MEMORY_REGIONS],
            fb_present:     0,
            _pad2:          0,
            fb:             FramebufferInfo {
                phys_base: 0, pitch: 0, width: 0, height: 0,
                bpp: 0, r_pos: 0, g_pos: 0, b_pos: 0,
            },
            acpi_rsdp:      0,
            bootloader_kind: BootloaderKind::Uefi,
            _pad3:          0,
        }
    }

    // ── إضافة منطقة ─────────────────────────────────────────────────────────

    /// إضافة منطقة ذاكرة مع دمج تلقائي للمناطق المتجاورة المتشابهة
    ///
    /// # الأخطاء
    /// - `RegionCountOverflow` إذا امتلأت المصفوفة (256 منطقة)
    /// - `RegionAddressOverflow` إذا تجاوز base + length حدود u64
    pub fn add_region(
        &mut self,
        base:   u64,
        length: u64,
        kind:   MemoryKind,
    ) -> Result<(), BootValidateError> {
        // checked_add: رفض المناطق التي تتجاوز u64::MAX
        let _end = base.checked_add(length)
            .ok_or(BootValidateError::RegionAddressOverflow)?;

        let n = self.region_count as usize;

        // دمج مع المنطقة السابقة إن كانت ملاصقة ومن نفس النوع
        if n > 0 {
            let prev = &mut self.regions[n - 1];
            let prev_kind = prev.kind_raw;
            let prev_end  = prev.base.checked_add(prev.length)
                .ok_or(BootValidateError::RegionAddressOverflow)?;

            if prev_kind == kind as u32 && prev_end == base {
                prev.length = prev.length.checked_add(length)
                    .ok_or(BootValidateError::RegionAddressOverflow)?;
                return Ok(());
            }
        }

        // منطقة جديدة
        if n >= MAX_MEMORY_REGIONS {
            return Err(BootValidateError::RegionCountOverflow);
        }

        self.regions[n] = MemoryRegion { base, length, kind_raw: kind as u32, _pad: 0 };
        self.region_count += 1;
        Ok(())
    }

    /// تعيين بيانات الـ Framebuffer
    pub fn set_framebuffer(&mut self, fb: FramebufferInfo) {
        self.fb         = fb;
        self.fb_present = 1;
    }

    /// الحصول على مرجع الـ Framebuffer (None إذا لم تكن شاشة)
    pub fn framebuffer(&self) -> Option<&FramebufferInfo> {
        if self.fb_present != 0 { Some(&self.fb) } else { None }
    }

    /// شريحة المناطق الصالحة
    pub fn regions(&self) -> &[MemoryRegion] {
        &self.regions[..self.region_count as usize]
    }

    // ── التحقق ──────────────────────────────────────────────────────────────

    /// التحقق من صحة BootInfo — يُستدعى فور وصول النواة
    pub fn validate(&self) -> Result<(), BootValidateError> {
        if self.magic != BOOT_MAGIC {
            return Err(BootValidateError::BadMagic);
        }
        if self.abi_version != ABI_VERSION {
            return Err(BootValidateError::VersionMismatch);
        }
        if self.struct_size as usize != core::mem::size_of::<BootInfo>() {
            return Err(BootValidateError::SizeMismatch);
        }
        if self.region_count as usize > MAX_MEMORY_REGIONS {
            return Err(BootValidateError::RegionCountOverflow);
        }
        // فحص كل منطقة: base + length لا يتجاوز u64::MAX
        for i in 0..self.region_count as usize {
            let r = &self.regions[i];
            r.base.checked_add(r.length)
                .ok_or(BootValidateError::RegionAddressOverflow)?;
        }
        Ok(())
    }
}

// ── ضمانات وقت الترجمة ───────────────────────────────────────────────────────

const _: () = {
    assert!(core::mem::size_of::<MemoryRegion>() == 24,
        "MemoryRegion must be exactly 24 bytes");
    // إزاحة regions داخل BootInfo:
    // magic(8) + abi_version(4) + struct_size(4) + region_count(4) + _pad1(4) = 24
    assert!(core::mem::offset_of!(BootInfo, regions) == 24,
        "regions field must start at offset 24 in BootInfo");
};
