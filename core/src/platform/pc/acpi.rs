// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! ACPI MADT Parser — اكتشاف الأنوية (⑯ SMP) + I/O APIC (Phase 35-B)
//! Phase 37-B: Interrupt Source Overrides + FADT (Reboot/Poweroff)
//!
//! يقرأ RSDP → RSDT/XSDT → MADT ويستخرج:
//! - قائمة APIC IDs للـ APs
//! - عنوان I/O APIC الفيزيائي
//! - تحويلات المقاطعات (Type 2: Interrupt Source Override)
//! لا heap — مصفوفات ثابتة.

/// الحد الأقصى للأنوية المدعومة
pub const MAX_CPUS: usize = 8;

/// الحد الأقصى لتحويلات المقاطعات
pub const MAX_OVERRIDES: usize = 16;

/// معرّف نواة واحدة
#[derive(Clone, Copy, Debug)]
pub struct ApicEntry {
    pub apic_id: u8,
}

/// Phase 37-B: تحويل مقاطعة (MADT Type 2)
/// يمكن أن تُعيد رقم IRQ على لوحة الأم إلى GSI مختلف مع إعدادات قطبية/trigger
#[derive(Clone, Copy, Debug)]
pub struct IrqOverride {
    pub source:    u8,  // رقم IRQ الأصلي (ISA)
    pub gsi:       u32, // Global System Interrupt المُعيَّن عليه
    pub flags:     u16, // bits[1:0]=polarity, bits[3:2]=trigger mode
}

/// نتيجة قراءة MADT
pub struct MadtInfo {
    pub entries:        [ApicEntry; MAX_CPUS],
    pub count:          usize,
    pub lapic_base:     u64,
    pub ioapic_base:    u64,
    // Phase 37-B: تحويلات المقاطعات
    pub overrides:      [IrqOverride; MAX_OVERRIDES],
    pub override_count: usize,
}

impl MadtInfo {
    const fn empty() -> Self {
        MadtInfo {
            entries:        [ApicEntry { apic_id: 0 }; MAX_CPUS],
            count:          0,
            lapic_base:     0xFEE0_0000,
            ioapic_base:    0xFEC0_0000,
            overrides:      [IrqOverride { source: 0, gsi: 0, flags: 0 }; MAX_OVERRIDES],
            override_count: 0,
        }
    }

    /// البحث عن GSI لـ IRQ مُعطى (يُعيد source نفسه إذا لم يُوجد تحويل)
    pub fn resolve_irq(&self, irq: u8) -> (u32, u16) {
        for i in 0..self.override_count {
            if self.overrides[i].source == irq {
                return (self.overrides[i].gsi, self.overrides[i].flags);
            }
        }
        (irq as u32, 0) // لا تحويل — GSI = IRQ
    }
}

// ── هياكل ACPI داخلية ────────────────────────────────────────────────

#[repr(C, packed)]
struct RsdpV1 {
    signature: [u8; 8],
    checksum:  u8,
    oem_id:    [u8; 6],
    revision:  u8,
    rsdt_addr: u32,
}

#[repr(C, packed)]
struct XsdpV2 {
    _rsdp:       RsdpV1,
    _len:        u32,
    xsdt_addr:   u64,
    _ext_check:  u8,
    _reserved:   [u8; 3],
}

#[repr(C, packed)]
struct SdtHeader {
    signature:        [u8; 4],
    length:           u32,
    revision:         u8,
    checksum:         u8,
    oem_id:           [u8; 6],
    oem_table_id:     [u8; 8],
    oem_revision:     u32,
    creator_id:       u32,
    creator_revision: u32,
}

#[repr(C, packed)]
struct MadtHeader {
    sdt:            SdtHeader,
    lapic_address:  u32,
    flags:          u32,
}

#[repr(C, packed)]
struct MadtEntryHeader {
    entry_type: u8,
    length:     u8,
}

#[repr(C, packed)]
struct MadtLapicEntry {
    _header:       MadtEntryHeader,
    _processor_id: u8,
    apic_id:       u8,
    flags:         u32,
}

/// Type 1: I/O APIC entry
#[repr(C, packed)]
struct MadtIoapicEntry {
    _header:       MadtEntryHeader,
    _ioapic_id:    u8,
    _reserved:     u8,
    ioapic_addr:   u32,
    _gsi_base:     u32,
}

/// Phase 37-B: Type 2 — Interrupt Source Override
#[repr(C, packed)]
struct MadtOverrideEntry {
    _header: MadtEntryHeader,
    _bus:    u8,
    source:  u8,
    gsi:     u32,
    flags:   u16,
}

// ── FADT ─────────────────────────────────────────────────────────────

/// Phase 37-D: ACPI Generic Address Structure
#[repr(C, packed)]
struct AcpiGas {
    address_space: u8,
    bit_width:     u8,
    bit_offset:    u8,
    access_size:   u8,
    address:       u64,
}

/// Phase 37-D: FADT (Fixed ACPI Description Table) — الحقول المهمة فقط
/// الـ FADT بالغ الطول (276+ بايت في ACPI 2+)؛ نقرأ حقولاً محددة بالإزاحة.
#[repr(C, packed)]
struct FadtPartial {
    sdt:            SdtHeader, // 36 bytes
    firmware_ctrl:  u32,       // +36
    dsdt:           u32,       // +40
    _reserved1:     u8,        // +44
    preferred_pm:   u8,        // +45
    sci_int:        u16,       // +46
    smi_cmd:        u32,       // +48
    acpi_enable:    u8,        // +52
    acpi_disable:   u8,        // +53
    _pad1:          [u8; 10],  // +54..+63
    pm1a_evt_blk:   u32,       // +64
    pm1b_evt_blk:   u32,       // +68
    pm1a_cnt_blk:   u32,       // +72  ← مسجّل التحكم في وضع النوم
    pm1b_cnt_blk:   u32,       // +76
    _pad2:          [u8; 20],  // +80..+99
    pm1_cnt_len:    u8,        // +100
    _pad3:          [u8; 29],  // +101..+129
    century:        u8,        // +130 (unused)
    _pad4:          [u8; 9],   // +131..+139
    // Reset register @ offset 116 (ACPI 2+): نقرأه بـ read_unaligned
}

// ═══════════════════════════════════════════════════════════════
//  Phase 37-D: ACPI Power Management — Reboot & Poweroff
// ═══════════════════════════════════════════════════════════════

/// معلومات الطاقة المستخلصة من FADT
#[derive(Clone, Copy)]
pub struct AcpiPowerInfo {
    /// عنوان I/O لـ PM1a_CNT (للإطفاء)
    pub pm1a_cnt: u32,
    /// عنوان I/O لـ PM1b_CNT (احتياطي)
    pub pm1b_cnt: u32,
    /// قيمة SLP_TYPa لحالة S5 (shutdown)
    pub slp_typa: u16,
    /// عنوان I/O لـ RESET_REG (لإعادة التشغيل)
    pub reset_reg_addr: u32,
    /// القيمة المطلوبة كتابتها في RESET_REG
    pub reset_value: u8,
    /// نوع الوصول: 0=Memory, 1=I/O, 2=PCI
    pub reset_space: u8,
}

impl AcpiPowerInfo {
    const fn empty() -> Self {
        AcpiPowerInfo {
            pm1a_cnt: 0, pm1b_cnt: 0, slp_typa: 0,
            reset_reg_addr: 0, reset_value: 0, reset_space: 0,
        }
    }
}

/// معلومات الطاقة (تُملأ عند قراءة FADT)
static POWER_INFO: crate::sync::SpinlockIrq<AcpiPowerInfo> =
    crate::sync::SpinlockIrq::new(AcpiPowerInfo::empty());

pub const MAX_MCFG_ENTRIES: usize = 8;
pub const MAX_DMAR_DRHDS:   usize = 4;

#[derive(Clone, Copy, Debug)]
pub struct McfgEntry {
    pub base_addr: u64,
    pub segment:   u16,
    pub start_bus: u8,
    pub end_bus:   u8,
}

impl McfgEntry {
    pub const fn empty() -> Self {
        Self { base_addr: 0, segment: 0, start_bus: 0, end_bus: 0 }
    }
}

#[derive(Clone, Copy)]
pub struct McfgInfo {
    pub entries: [McfgEntry; MAX_MCFG_ENTRIES],
    pub count:   usize,
}

impl McfgInfo {
    pub const fn empty() -> Self {
        Self { entries: [McfgEntry::empty(); MAX_MCFG_ENTRIES], count: 0 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DmarDrhd {
    pub reg_base:    u64,
    pub segment:     u16,
    pub include_all: bool,
}

impl DmarDrhd {
    pub const fn empty() -> Self {
        Self { reg_base: 0, segment: 0, include_all: false }
    }
}

#[derive(Clone, Copy)]
pub struct DmarInfo {
    pub drhds:           [DmarDrhd; MAX_DMAR_DRHDS],
    pub count:           usize,
    pub host_addr_width: u8,
}

impl DmarInfo {
    pub const fn empty() -> Self {
        Self {
            drhds: [DmarDrhd::empty(); MAX_DMAR_DRHDS],
            count: 0,
            host_addr_width: 0,
        }
    }
}

/// Phase 37-B: MADT مخزَّن للاستخدام في ioapic.rs
pub static CACHED_MADT: crate::sync::SpinlockIrq<Option<MadtInfo>> =
    crate::sync::SpinlockIrq::new(None);
static CACHED_MCFG: crate::sync::SpinlockIrq<McfgInfo> =
    crate::sync::SpinlockIrq::new(McfgInfo::empty());
static CACHED_DMAR: crate::sync::SpinlockIrq<DmarInfo> =
    crate::sync::SpinlockIrq::new(DmarInfo::empty());

/// الحصول على معلومات الطاقة (للاستخدام في sys_reboot / sys_shutdown)
pub fn get_power_info() -> AcpiPowerInfo {
    *POWER_INFO.lock()
}

pub fn get_mcfg_info() -> McfgInfo {
    *CACHED_MCFG.lock()
}

pub fn get_dmar_info() -> DmarInfo {
    *CACHED_DMAR.lock()
}

// ── الدالة الرئيسية ───────────────────────────────────────────────────

/// P28-fix: التحقق من checksum جدول ACPI (مجموع كل البايتات يجب أن يساوي 0)
///
/// # Safety
/// يقرأ `len` بايتاً من `ptr` — يجب أن تكون الذاكرة مربوطة ومُحدَّدة.
unsafe fn acpi_checksum(ptr: *const u8, len: usize) -> bool {
    let sum = (0..len).fold(0u8, |acc, i| acc.wrapping_add(ptr.add(i).read_volatile()));
    sum == 0
}

/// P28-fix: التحقق أن عنوان ACPI الفيزيائي ضمن نطاق identity-map الفعلي
/// P100-fix: وسّع الحد إلى 4GB لكنه يسمح بـ 0xC000_0000..0xDFFF_FFFF غير المربوط
/// P156-fix: تضييق النطاق ليشمل فقط المناطق المربوطة فعلياً:
///   0x0000_0000..0x8000_0000 — PD_ID0 + PD_ID1 (identity map 2GB)
///   0x8000_0000..0xC000_0000 — PD_USER (identity map 1GB)
///   0xE000_0000..0xF000_0000 — PD_FB  (Framebuffer 256MB فقط)
/// النطاق 0xC000_0000..0xDFFF_FFFF غير مربوط → أي وصول إليه يُسبّب #PF
fn acpi_addr_in_range(addr: u64) -> bool {
    if addr == 0 { return false; }
    // 0..2GB: PD_ID0 + PD_ID1 — identity mapped كاملاً
    if addr < 0x8000_0000 { return true; }
    // 2GB..3GB: PD_USER — identity mapped
    if addr < 0xC000_0000 { return true; }
    // 3.5GB..3.75GB: PD_FB — Framebuffer mapped فقط
    if addr >= 0xE000_0000 && addr < 0xF000_0000 { return true; }
    // بقية النطاق 0xC000_0000..0xDFFF_FFFF و 0xF000_0000..0xFFFF_FFFF غير مربوطة
    false
}

/// P218-fix: التحقق أن نطاق ACPI [base, base+len) كاملاً ضمن identity-map
/// يفحص كلاً من العنوان الأول والأخير — يمنع جدولاً يبدأ صحيحاً وينتهي خارج النطاق
/// الحد الأقصى للحجم = 1MB لمنع DoS بجدول طوله يمتد لكامل الذاكرة
fn acpi_range_valid(base: u64, len: usize) -> bool {
    if base == 0 || len == 0 { return false; }
    // حد أقصى 1MB لمنع DoS بإدخالات عملاقة
    if len > 0x0010_0000 { return false; }
    // فحص overflow في base + len
    let end = match base.checked_add(len as u64) {
        Some(e) => e,
        None    => return false, // overflow → خارج النطاق
    };
    // كلا الطرفين يجب أن يكونا ضمن النطاق
    acpi_addr_in_range(base) && acpi_addr_in_range(end.saturating_sub(1))
}

/// يقرأ MADT (+ FADT) من الـ RSDP المُمرَّر من UEFI (BootInfo.acpi_rsdp).
///
/// # Safety
/// يقرأ ذاكرة فيزيائية خام — يُستدعى في مرحلة الإقلاع فقط.
pub unsafe fn parse_madt(rsdp_phys: u64) -> MadtInfo {
    let mut info = MadtInfo::empty();
    if rsdp_phys == 0 { return info; }

    // P100-fix: تقديم فحص النطاق قبل أي فك إشارة لمنع #PF في Ring 0
    // الكود السابق كان يُفكّ الإشارة في السطر 255 ثم يفحص النطاق في السطر 265!
    if !acpi_addr_in_range(rsdp_phys) {
        crate::serial_log!("[ACPI] WARN: RSDP addr 0x{:x} outside identity-map (> 4GB)", rsdp_phys);
        return info;
    }

    let rsdp = &*(rsdp_phys as *const RsdpV1);
    if &rsdp.signature != b"RSD PTR " { return info; }

    // P28-fix: التحقق من RSDP checksum (20 بايت للـ v1)
    if !acpi_checksum(rsdp_phys as *const u8, 20) {
        crate::serial_log!("[ACPI] WARN: RSDP checksum invalid — skipping ACPI tables");
        return info;
    }

    let (madt_ptr, fadt_ptr, mcfg_ptr, dmar_ptr): (u64, u64, u64, u64) = if rsdp.revision >= 2 {
        let xsdp = &*(rsdp_phys as *const XsdpV2);
        let xsdt_ptr = xsdp.xsdt_addr as *const SdtHeader;
        (
            find_table_xsdt(xsdt_ptr, b"APIC"),
            find_table_xsdt(xsdt_ptr, b"FACP"),
            find_table_xsdt(xsdt_ptr, b"MCFG"),
            find_table_xsdt(xsdt_ptr, b"DMAR"),
        )
    } else {
        let rsdt_ptr = rsdp.rsdt_addr as *const SdtHeader;
        (
            find_table_rsdt(rsdt_ptr, b"APIC"),
            find_table_rsdt(rsdt_ptr, b"FACP"),
            find_table_rsdt(rsdt_ptr, b"MCFG"),
            find_table_rsdt(rsdt_ptr, b"DMAR"),
        )
    };

    // ── قراءة MADT ────────────────────────────────────────────
    if madt_ptr != 0 {
        // P28-fix: التحقق من نطاق العنوان وchecksum قبل القراءة
        if !acpi_addr_in_range(madt_ptr) {
            crate::serial_log!("[ACPI] WARN: MADT addr 0x{:x} outside identity-map", madt_ptr);
        } else {
        let madt = &*(madt_ptr as *const MadtHeader);
        let madt_len = core::ptr::read_unaligned(core::ptr::addr_of!(madt.sdt.length)) as usize;
        // P28-fix: checksum على كامل جدول MADT
        if !acpi_checksum(madt_ptr as *const u8, madt_len) {
            crate::serial_log!("[ACPI] WARN: MADT checksum invalid — skipping MADT");
        } else {
        info.lapic_base = core::ptr::read_unaligned(core::ptr::addr_of!(madt.lapic_address)) as u64;

        let mut offset: usize = core::mem::size_of::<MadtHeader>();
        while offset + 2 <= madt_len {
            let entry = &*((madt_ptr as usize + offset) as *const MadtEntryHeader);
            if entry.length < 2 { break; }

            match entry.entry_type {
                0 if entry.length >= 8 => {
                    // Type 0: Processor Local APIC
                    let lapic = &*((madt_ptr as usize + offset) as *const MadtLapicEntry);
                    if lapic.flags & 1 != 0 && info.count < MAX_CPUS {
                        info.entries[info.count] = ApicEntry {
                            apic_id: lapic.apic_id,
                        };
                        info.count += 1;
                    }
                }
                1 if entry.length >= 12 => {
                    // Type 1: I/O APIC
                    if info.ioapic_base == 0xFEC0_0000 {
                        let ioapic = &*((madt_ptr as usize + offset) as *const MadtIoapicEntry);
                        let addr = core::ptr::read_unaligned(core::ptr::addr_of!(ioapic.ioapic_addr));
                        if addr != 0 { info.ioapic_base = addr as u64; }
                    }
                }
                2 if entry.length >= 10 => {
                    // Phase 37-B: Type 2 — Interrupt Source Override
                    if info.override_count < MAX_OVERRIDES {
                        let ov = &*((madt_ptr as usize + offset) as *const MadtOverrideEntry);
                        let gsi   = core::ptr::read_unaligned(core::ptr::addr_of!(ov.gsi));
                        let flags = core::ptr::read_unaligned(core::ptr::addr_of!(ov.flags));
                        info.overrides[info.override_count] = IrqOverride {
                            source: ov.source,
                            gsi,
                            flags,
                        };
                        info.override_count += 1;
                    }
                }
                _ => {}
            }

            offset += entry.length as usize;
        }
        } // end checksum-ok block
        } // end addr-in-range block
    }

    // ── قراءة FADT (Phase 37-D) ───────────────────────────────
    if fadt_ptr != 0 {
        // P28-fix: التحقق من نطاق العنوان
        if !acpi_addr_in_range(fadt_ptr) {
            crate::serial_log!("[ACPI] WARN: FADT addr 0x{:x} outside identity-map", fadt_ptr);
        } else {
            let fadt_hdr = &*(fadt_ptr as *const SdtHeader);
            let fadt_len = core::ptr::read_unaligned(core::ptr::addr_of!(fadt_hdr.length)) as usize;
            if !acpi_checksum(fadt_ptr as *const u8, fadt_len) {
                crate::serial_log!("[ACPI] WARN: FADT checksum invalid — skipping FADT");
            } else {
                parse_fadt(fadt_ptr);
            }
        }
    }

    // ── قراءة MCFG (PCIe ECAM) ─────────────────────────────────
    if mcfg_ptr != 0 {
        parse_mcfg(mcfg_ptr);
    }

    // ── قراءة DMAR (Intel VT-d IOMMU) ─────────────────────────
    if dmar_ptr != 0 {
        parse_dmar(dmar_ptr);
    }

    info
}

unsafe fn parse_mcfg(mcfg_phys: u64) {
    let sdt_size = core::mem::size_of::<SdtHeader>();
    if !acpi_range_valid(mcfg_phys, sdt_size) { return; }
    let hdr = &*(mcfg_phys as *const SdtHeader);
    let len = core::ptr::read_unaligned(core::ptr::addr_of!(hdr.length)) as usize;
    if len < 44 || !acpi_range_valid(mcfg_phys, len) || !acpi_checksum(mcfg_phys as *const u8, len) {
        crate::serial_log!("[ACPI] WARN: invalid MCFG table — skipping\n");
        return;
    }

    let mut out = McfgInfo::empty();
    let mut off = 44usize;
    while off + 16 <= len && out.count < MAX_MCFG_ENTRIES {
        let base_addr = ((mcfg_phys as usize + off) as *const u64).read_unaligned();
        let segment   = ((mcfg_phys as usize + off + 8) as *const u16).read_unaligned();
        let start_bus = *((mcfg_phys as usize + off + 10) as *const u8);
        let end_bus   = *((mcfg_phys as usize + off + 11) as *const u8);
        if base_addr != 0 && end_bus >= start_bus {
            out.entries[out.count] = McfgEntry { base_addr, segment, start_bus, end_bus };
            out.count += 1;
        }
        off += 16;
    }
    *CACHED_MCFG.lock() = out;
}

unsafe fn parse_dmar(dmar_phys: u64) {
    let sdt_size = core::mem::size_of::<SdtHeader>();
    if !acpi_range_valid(dmar_phys, sdt_size) { return; }
    let hdr = &*(dmar_phys as *const SdtHeader);
    let len = core::ptr::read_unaligned(core::ptr::addr_of!(hdr.length)) as usize;
    if len < 48 || !acpi_range_valid(dmar_phys, len) || !acpi_checksum(dmar_phys as *const u8, len) {
        crate::serial_log!("[ACPI] WARN: invalid DMAR table — skipping\n");
        return;
    }

    let mut out = DmarInfo::empty();
    let haw_raw = *((dmar_phys as usize + 36) as *const u8);
    out.host_addr_width = haw_raw.saturating_add(1);

    let mut off = 48usize;
    while off + 4 <= len {
        let entry_type = ((dmar_phys as usize + off) as *const u16).read_unaligned();
        let entry_len  = ((dmar_phys as usize + off + 2) as *const u16).read_unaligned() as usize;
        if entry_len < 4 || off + entry_len > len { break; }

        if entry_type == 0 && entry_len >= 16 && out.count < MAX_DMAR_DRHDS {
            let flags    = *((dmar_phys as usize + off + 4) as *const u8);
            let segment  = ((dmar_phys as usize + off + 6) as *const u16).read_unaligned();
            let reg_base = ((dmar_phys as usize + off + 8) as *const u64).read_unaligned();
            if reg_base != 0 {
                out.drhds[out.count] = DmarDrhd {
                    reg_base,
                    segment,
                    include_all: (flags & 1) != 0,
                };
                out.count += 1;
            }
        }
        off += entry_len;
    }
    *CACHED_DMAR.lock() = out;
}

/// قراءة FADT واستخلاص معلومات الطاقة
unsafe fn parse_fadt(fadt_phys: u64) {
    let fadt = &*(fadt_phys as *const FadtPartial);
    let len  = core::ptr::read_unaligned(core::ptr::addr_of!(fadt.sdt.length)) as usize;

    // PM1a_CNT_BLK @ offset 72
    let pm1a_cnt = core::ptr::read_unaligned(core::ptr::addr_of!(fadt.pm1a_cnt_blk));
    let pm1b_cnt = core::ptr::read_unaligned(core::ptr::addr_of!(fadt.pm1b_cnt_blk));

    // RESET_REG @ offset 116 (AcpiGas = 12 bytes) — فقط إذا كان FADT طويلاً كفاية
    let (reset_space, reset_addr, reset_val) = if len >= 129 {
        // RESET_REG يقع في offset 116 من بداية FADT
        let gas_ptr = (fadt_phys as usize + 116) as *const AcpiGas;
        let space = core::ptr::read_unaligned(core::ptr::addr_of!((*gas_ptr).address_space));
        let addr  = core::ptr::read_unaligned(core::ptr::addr_of!((*gas_ptr).address)) as u32;
        // RESET_VALUE @ offset 128
        let val_ptr = (fadt_phys as usize + 128) as *const u8;
        let val = core::ptr::read_volatile(val_ptr);
        (space, addr, val)
    } else {
        (0, 0, 0)
    };

    // SLP_TYP S5: تُستخلص من DSDT (تعقيد كبير — نستخدم القيمة الافتراضية 0x1C00 لـ QEMU/OVMF)
    // على العتاد الحقيقي يجب تحليل AML، لكن معظم BIOS حديثة تستخدم SLP_TYPa=5 → 0x1400
    let slp_typa: u16 = 0x1C00; // S5 sleep type (QEMU/OVMF default)

    *POWER_INFO.lock() = AcpiPowerInfo {
        pm1a_cnt,
        pm1b_cnt,
        slp_typa,
        reset_reg_addr: reset_addr,
        reset_value:    reset_val,
        reset_space,
    };
}

/// يبحث في RSDT (32-bit) عن جدول بتوقيع معيّن
unsafe fn find_table_rsdt(rsdt: *const SdtHeader, sig: &[u8; 4]) -> u64 {
    if rsdt.is_null() { return 0; }
    // P52-fix: تحقق من صحة عنوان RSDT نفسه قبل القراءة
    if !acpi_addr_in_range(rsdt as u64) { return 0; }
    let sdt_size = core::mem::size_of::<SdtHeader>();
    let len = (*rsdt).length as usize;
    if len < sdt_size { return 0; }
    // P218-fix: فحص النطاق الكامل [rsdt, rsdt+len) — ليس العنوان الأول فقط
    if !acpi_range_valid(rsdt as u64, len) { return 0; }
    let entries = (len - sdt_size) / 4;
    // P218-fix: حد أقصى 256 مدخلة لمنع DoS بجدول طويل جداً
    let entries = entries.min(256);
    let base = (rsdt as usize + sdt_size) as *const u32;
    for i in 0..entries {
        let p = base.add(i).read_unaligned();
        if p == 0 { continue; }
        // P52-fix: تحقق من صحة عنوان كل جدول فرعي قبل إلغاء الإشارة
        // P218-fix: فحص الحجم الكامل للجدول الفرعي (SdtHeader على الأقل)
        if !acpi_range_valid(p as u64, sdt_size) { continue; }
        let ptr = p as *const SdtHeader;
        let sub_len = core::ptr::read_unaligned(core::ptr::addr_of!((*ptr).length)) as usize;
        if sub_len < sdt_size || !acpi_range_valid(p as u64, sub_len) { continue; }
        let mut sig_buf = [0u8; 4];
        core::ptr::copy_nonoverlapping((*ptr).signature.as_ptr(), sig_buf.as_mut_ptr(), 4);
        if &sig_buf == sig { return p as u64; }
    }
    0
}

/// يبحث في XSDT (64-bit) عن جدول بتوقيع معيّن
unsafe fn find_table_xsdt(xsdt: *const SdtHeader, sig: &[u8; 4]) -> u64 {
    if xsdt.is_null() { return 0; }
    // P52-fix: تحقق من صحة عنوان XSDT نفسه قبل القراءة
    if !acpi_addr_in_range(xsdt as u64) { return 0; }
    let sdt_size = core::mem::size_of::<SdtHeader>();
    let len = (*xsdt).length as usize;
    if len < sdt_size { return 0; }
    // P218-fix: فحص النطاق الكامل [xsdt, xsdt+len) — ليس العنوان الأول فقط
    if !acpi_range_valid(xsdt as u64, len) { return 0; }
    let entries = (len - sdt_size) / 8;
    // P218-fix: حد أقصى 256 مدخلة لمنع DoS بجدول طويل جداً
    let entries = entries.min(256);
    let base = (xsdt as usize + sdt_size) as *const u64;
    for i in 0..entries {
        let p = base.add(i).read_unaligned();
        if p == 0 { continue; }
        // P52-fix: تحقق من صحة عنوان كل جدول فرعي قبل إلغاء الإشارة
        // P218-fix: فحص الحجم الكامل للجدول الفرعي
        if !acpi_range_valid(p, sdt_size) { continue; }
        let ptr = p as *const SdtHeader;
        let sub_len = core::ptr::read_unaligned(core::ptr::addr_of!((*ptr).length)) as usize;
        if sub_len < sdt_size || !acpi_range_valid(p, sub_len) { continue; }
        let mut sig_buf = [0u8; 4];
        core::ptr::copy_nonoverlapping((*ptr).signature.as_ptr(), sig_buf.as_mut_ptr(), 4);
        if &sig_buf == sig { return p; }
    }
    0
}


