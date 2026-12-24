// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// abi/src/boot.rs
//
// عقد الإقلاع الموحد — ABI بين البوتلودر والنواة
// ================================================
// ⚠️ repr(C) إلزامي على كل تركيب — النواة تقرأها بـ raw pointer
// ⚠️ لا تُعدّل ترتيب الحقول بدون رفع ABI_VERSION

use crate::layout::MAX_MEMORY_REGIONS;

// ── صمام الأمان ──────────────────────────────────────────────────────────────

/// القيمة السحرية: "qet4boot" بترميز ASCII → little-endian u64
/// q=0x71 e=0x65 t=0x74 4=0x34 b=0x62 o=0x6F o=0x6F t=0x74
pub const BOOT_MAGIC: u64 = 0x746F_6F62_3474_6571;

/// رقم إصدار الـ ABI — يُرفع عند أي تغيير غير متوافق
pub const ABI_VERSION: u32 = 10; // [Multi-Arch]: dtb_phys (Flattened Device Tree / FDT physical address)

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

// ── خريطة قطاعات الكرنل لـ W^X ───────────────────────────────────────────────

/// أعلام صلاحيات قطاع ELF (من p_flags)
pub mod seg_flags {
    /// قابل للقراءة
    pub const READ:  u8 = 0x01;
    /// قابل للكتابة (لا يجوز الجمع مع EXEC في Ring 0 بعد تفعيل CR0.WP)
    pub const WRITE: u8 = 0x02;
    /// قابل للتنفيذ (لا يجوز الجمع مع WRITE — W^X)
    pub const EXEC:  u8 = 0x04;
}

/// قطاع ELF واحد مُحمَّل في الذاكرة
///
/// يُملأ من البوتلودر من `p_paddr`, `p_memsz`, `p_flags` لكل `PT_LOAD`.
/// تستخدمه النواة لبناء جداول صفحات بصلاحيات صحيحة (W^X) لكل قطاع.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct KernelSegment {
    /// العنوان الفيزيائي الفعلي للقطاع في RAM (بعد KASLR إن فُعّل)
    pub phys_base: u64,
    /// حجم القطاع في الذاكرة (p_memsz — يشمل BSS)
    pub mem_size:  u64,
    /// أعلام الصلاحيات من p_flags (READ | WRITE | EXEC)
    /// ⚠️ W^X: لا يُسمح بـ (WRITE | EXEC) معاً — البوتلودر يتحقق
    pub flags:     u8,
    pub _pad:      [u8; 7],
}

impl KernelSegment {
    pub const fn empty() -> Self {
        KernelSegment { phys_base: 0, mem_size: 0, flags: 0, _pad: [0u8; 7] }
    }
    pub fn is_valid(&self) -> bool { self.phys_base != 0 && self.mem_size != 0 }
    pub fn is_exec(&self)  -> bool { self.flags & seg_flags::EXEC  != 0 }
    pub fn is_write(&self) -> bool { self.flags & seg_flags::WRITE != 0 }
}

/// أقصى عدد من قطاعات PT_LOAD المتوقعة في الكرنل (8 كافٍ لأي kernel ELF طبيعي)
pub const MAX_KERNEL_SEGMENTS: usize = 8;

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
/// ```text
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
/// [0x1840] bootloader_kind_raw : u32  (قيمة BootloaderKind خام — آمنة من UB)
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
    /// نوع البوتلودر — مخزون كـ u32 خام لتفادي UB عند قيم firmware مجهولة.
    /// استخدم bootloader_kind() / set_bootloader_kind() للوصول الآمن.
    pub bootloader_kind_raw: u32,
    pub _pad3:          u32,
    // ── Req #31: Initramfs & Cmdline Support ──────────────────────────
    /// العنوان الفيزيائي لـ initramfs (0 = غير موجود)
    pub initrd_start:   u64,
    /// حجم initramfs بالبايت (0 = غير موجود)
    pub initrd_size:    u64,
    /// مؤشر سلسلة أوامر الإقلاع (cmdline)
    pub cmdline_addr:   u64,
    /// طول سلسلة أوامر الإقلاع بالبايت
    pub cmdline_len:    u32,
    pub _pad4:          u32,
    // ── Req #51: Relocatable Kernel Physical Base ───────────────────────────
    /// العنوان الفيزيائي الفعلي لأول segment من الكرنل
    /// (يختلف عن عنوان ELF عند استخدام AllocateAnyPages fallback)
    pub kernel_phys_base: u64,
    // ── Req #54: CPUID Pre-Flight ───────────────────────────────────────────
    /// أقصى عنوان فيزيائي مدعوم (من CPUID.80000008H:EAX[7:0])
    pub max_phy_addr:   u8,
    pub _pad5:          [u8; 7],
    // ── Req #55: Persistent Boot Diagnostic Log ─────────────────────────────
    /// العنوان الفيزيائي لبافر سجل الإقلاع المبكر (Early Boot Log)
    pub early_log_addr: u64,
    /// طول السجل بالبايت
    pub early_log_len:  u32,
    pub _pad6:          u32,
    // ── Req #66: MP Services CPU Count ──────────────────────────────────────
    /// عدد الأنوية المُكتشَف عبر EFI_MP_SERVICES_PROTOCOL (0 = غير محدد)
    pub uefi_cpu_count: u32,
    pub _pad7:          u32,
    // ── Req #70: TPM Measured Boot ──────────────────────────────────────────
    /// علم وجود TPM 2.0 (1 = موجود ومفعّل، قاس النواة في PCR[4])
    pub tpm_present:    u8,
    pub _pad8:          [u8; 7],
    // ── Req #79: SMBIOS Hardware Identity ──────────────────────────────────
    /// معرّف النظام الفريد (UUID 128-bit من SMBIOS Type 1) — صفر يعني غير محدد
    pub smbios_uuid:    [u8; 16],
    /// اسم الشركة المصنعة (SMBIOS Type 1 Manufacturer) — ASCII نهايته '\0'
    pub smbios_vendor:  [u8; 48],
    /// اسم المنتج / طراز الجهاز (SMBIOS Type 1 Product Name) — ASCII نهايته '\0'
    pub smbios_product: [u8; 48],
    // ── Req #80: KASLR Slide ────────────────────────────────────────────────
    /// إزاحة KASLR بالبايت (محاذاة 2MB) — صفر = لا KASLR (تعطّل أو غير مدعوم)
    pub kaslr_slide:    u64,
    // ── Req #83: RAMDisk / Virtual ISO ──────────────────────────────────────
    /// العنوان الفيزيائي لبداية صورة القرص الافتراضي في الذاكرة (0 = غير موجود)
    pub ramdisk_addr:   u64,
    /// حجم صورة القرص الافتراضي بالبايت (0 = غير موجود)
    pub ramdisk_size:   u64,
    /// نوع صورة القرص: 0=None, 1=Raw FAT, 2=ISO9660, 3=CPIO Initramfs
    pub ramdisk_type:   u32,
    pub _pad9:          u32,
    // ── NQ[2]: Canonical Boot PML4 ──────────────────────────────────────────
    /// العنوان الفيزيائي لجدول PML4 الكانوني الذي بناه البوتلودر (0 = لم يُبنَ)
    /// تستخدمه النواة كـ bootstrap page table أو تتجاهله وتبني جداولها الخاصة
    pub kernel_pml4:    u64,
    // ── NQ[5]: Kernel Image Size ─────────────────────────────────────────────
    /// الحجم الكلي لصورة الكرنل بالبايت (يُستخدم لـ TPM measurement و SHA-256)
    pub kernel_size:    u64,
    // ── NQ[6]: Kernel Segment Map (W^X) ─────────────────────────────────────
    /// عدد قطاعات PT_LOAD الفعلية في kernel_segments (0 = لم تُملأ)
    pub kernel_seg_count: u32,
    pub _pad10:           u32,
    /// خريطة قطاعات الكرنل — تُملأ من البوتلودر من p_paddr + p_memsz + p_flags
    /// تستخدمها النواة في setup_page_tables لبناء جداول W^X صحيحة
    pub kernel_segments:  [KernelSegment; MAX_KERNEL_SEGMENTS],
    // ── [Issue-1]: Higher-Half Kernel Virtual Layout ─────────────────────────
    /// عنوان الربط الافتراضي للنواة في النصف العلوي الكانوني
    /// = KERNEL_VIRT_BASE + kaslr_virtual_slide (للبوتلودر: KERNEL_VIRT_BASE ثابت)
    /// تستخدمه النواة لحساب الإزاحة بين الفيزيائي والافتراضي
    pub kernel_virt_base:  u64,
    /// نطاق الكرنل في الذاكرة الفيزيائية = vaddr_max - vaddr_min (p_memsz مجموع)
    /// (يختلف عن kernel_size الذي يخزن حجم ملف ELF الخام)
    pub kernel_phys_span:  u64,
    /// حجم ملف ELF الخام بالبايت — لقياس هاش قبل تعديله بـ apply_rela_relocations
    pub kernel_file_size:  u64,
    // ── [Multi-Arch]: Flattened Device Tree (FDT / DTB) ─────────────────────
    /// العنوان الفيزيائي لجدول DeviceTree (FDT) لمنصات ARM64/RISC-V/Embedded (0 = غير موجود)
    pub dtb_phys:          u64,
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
            bootloader_kind_raw: BootloaderKind::Uefi as u32,
            _pad3:          0,
            initrd_start:   0,
            initrd_size:    0,
            cmdline_addr:   0,
            cmdline_len:    0,
            _pad4:          0,
            kernel_phys_base: 0,
            max_phy_addr:   0,
            _pad5:          [0u8; 7],
            early_log_addr: 0,
            early_log_len:  0,
            _pad6:          0,
            uefi_cpu_count: 0,
            _pad7:          0,
            tpm_present:    0,
            _pad8:          [0u8; 7],
            smbios_uuid:    [0u8; 16],
            smbios_vendor:  [0u8; 48],
            smbios_product: [0u8; 48],
            kaslr_slide:    0,
            ramdisk_addr:   0,
            ramdisk_size:   0,
            ramdisk_type:   0,
            _pad9:          0,
            kernel_pml4:    0,
            kernel_size:    0,
            kernel_seg_count: 0,
            _pad10:           0,
            kernel_segments:  [KernelSegment::empty(); MAX_KERNEL_SEGMENTS],
            kernel_virt_base:  0,
            kernel_phys_span:  0,
            kernel_file_size:  0,
            dtb_phys:          0,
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

    // ── Bootloader Kind accessor (safe raw field) ────────────────────────────

    /// الوصول الآمن لنوع البوتلودر — None إذا كانت القيمة firmware مجهولة
    pub fn bootloader_kind(&self) -> Option<BootloaderKind> {
        match self.bootloader_kind_raw {
            0 => Some(BootloaderKind::Unknown),
            1 => Some(BootloaderKind::Multiboot2),
            2 => Some(BootloaderKind::Uefi),
            _ => None,
        }
    }

    /// تعيين نوع البوتلودر
    pub fn set_bootloader_kind(&mut self, k: BootloaderKind) {
        self.bootloader_kind_raw = k as u32;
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
        // [Issue-2 Fix]: — bootloader_kind_raw > 2 يعني UB محتمل عند القراءة
        if self.bootloader_kind_raw > 2 {
            return Err(BootValidateError::BadMagic);
        }
        // [Issue-2 Fix]: تناسق initrd — عنوان بلا حجم = تالف
        if self.initrd_start != 0 && self.initrd_size == 0 {
            return Err(BootValidateError::RegionAddressOverflow);
        }
        // [Issue-2 Fix]: تناسق cmdline — مؤشر بلا طول = تالف
        if self.cmdline_addr != 0 && self.cmdline_len == 0 {
            return Err(BootValidateError::RegionAddressOverflow);
        }
        // [Issue-1 Fix]: kernel_virt_base يجب أن يكون في النصف العلوي الكانوني
        // إذا ضُبِط (غير صفر) يجب أن يبدأ من FFFF_8000_0000_0000 على الأقل
        if self.kernel_virt_base != 0 && self.kernel_virt_base < 0xFFFF_8000_0000_0000 {
            return Err(BootValidateError::RegionAddressOverflow);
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
    assert!(core::mem::size_of::<BootInfo>() <= 8192,
        "BootInfo must stay within MAX_BOOT_INFO (8192 bytes)");
};
