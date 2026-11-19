// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// arch/src/gdt.rs
//
// GDT — Global Descriptor Table (جدول الواصفات العام)
// =====================================================
// بنية نقية بلا unsafe خارجي | repr(C) صارم | Kani-verified
//
// ## ترتيب الإدخالات (حرج لـ syscall/sysret!)
//
// | Idx | Selector | الوصف        | DPL |
// |-----|----------|-------------|-----|
// |  0  |   0x00   | Null        |  -  |
// |  1  |   0x08   | Kernel Code |  0  |
// |  2  |   0x10   | Kernel Data |  0  |
// |  3  |   0x18   | User Data   |  3  |  ← User Data قبل User Code لـ sysret!
// |  4  |   0x20   | User Code   |  3  |
// |  5  |   0x28   | TSS low     |  0  |  ← 128-bit (إدخالان)
// |  6  |   0x30   | TSS high    |  0  |
//
// ## لماذا User Data قبل User Code؟
// sysret تحسب: SS = STAR[63:48] + 8,  CS = STAR[63:48] + 16
// إذا STAR[63:48] = 0x18 → SS = 0x18+8 = 0x20 (UData) لكن هذا خطأ!
// الترتيب الصحيح: STAR[63:48] = 0x18 → SS = 0x1B (UData|3), CS = 0x23 (UCode|3)

use core::mem::size_of;
use crate::tss::Tss;
use crate::error::ArchError;

/// مستوى صلاحيات المعالج (Descriptor Privilege Level)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivLevel {
    Ring0 = 0, // مستوى النواة
    Ring3 = 3, // مستوى المستخدم
}

/// واصف GDT — 8 بايت عتادي
///
/// الصيغة الكاملة لـ 64-bit Code/Data Descriptor:
///
/// - Bits 63:56 = Base\[31:24\]
/// - Bits 55:52 = Flags (G, D/B, L, AVL)
/// - Bits 51:48 = Limit\[19:16\]
/// - Bits 47:40 = Access Byte (P, DPL, S, Type)
/// - Bits 39:32 = Base\[23:16\]
/// - Bits 31:16 = Base\[15:0\]
/// - Bits 15:0  = Limit\[15:0\]
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct GdtEntry(u64);

impl GdtEntry {
    /// إنشاء واصف فارغ (Null Descriptor)
    #[inline]
    pub const fn null() -> Self {
        GdtEntry(0)
    }

    /// بناء واصف عام (code أو data)
    ///
    /// # المعاملات
    /// - `access`: بايت الوصول (Bits 47:40) — يحدد النوع والصلاحية
    /// - `flags`:  4 بتات العلوم (Bits 55:52)  — G, D/B, L, AVL
    #[doc(hidden)]
    const fn build(access: u8, flags: u8) -> Self {
        // Limit = 0xFFFFF, Base = 0 في 64-bit mode (تجاهل Base/Limit فعلياً)
        let limit_lo: u64 = 0xFFFF;            // Bits 15:0
        let limit_hi: u64 = 0xF;              // Bits 51:48
        let access64: u64 = (access as u64) << 40;
        let flags64:  u64 = ((flags & 0xF) as u64) << 52;
        GdtEntry(limit_lo | access64 | (limit_hi << 48) | flags64)
    }

    /// واصف كود النواة (Kernel Code Segment)
    /// Access = 0x9A: P=1, DPL=0, S=1, Type=Code+Read+Execute
    /// Flags  = 0xA:  G=1, L=1 (Long Mode 64-bit), D=0, AVL=0
    #[inline]
    pub const fn kernel_code() -> Self {
        Self::build(0x9A, 0xA)
    }

    /// واصف بيانات النواة (Kernel Data Segment)
    /// Access = 0x92: P=1, DPL=0, S=1, Type=Data+Read/Write
    /// Flags  = 0xC:  G=1, D=1 (32-bit), L=0, AVL=0
    #[inline]
    pub const fn kernel_data() -> Self {
        Self::build(0x92, 0xC)
    }

    /// واصف بيانات المستخدم (User Data Segment)
    /// Access = 0xF2: P=1, DPL=3, S=1, Type=Data+Read/Write
    /// Flags  = 0xC:  G=1, D=1, L=0, AVL=0
    #[inline]
    pub const fn user_data() -> Self {
        Self::build(0xF2, 0xC)
    }

    /// واصف كود المستخدم (User Code Segment)
    /// Access = 0xFA: P=1, DPL=3, S=1, Type=Code+Read+Execute
    /// Flags  = 0xA:  G=1, L=1 (Long Mode 64-bit), D=0, AVL=0
    #[inline]
    pub const fn user_code() -> Self {
        Self::build(0xFA, 0xA)
    }

    /// بناء إدخال TSS الأول (64 بت دنيا من الواصف 128-bit)
    ///
    /// # المعاملات
    /// - `tss`: مرجع للـ TSS (لاستخراج عنوانه وحجمه)
    pub fn tss_low(tss: &Tss) -> Self {
        let base = tss.base_addr();
        let size = (size_of::<Tss>() - 1) as u64;

        let val: u64 =
            (size & 0xFFFF)                         // Limit[15:0]
            | ((base & 0xFFFF) << 16)               // Base[15:0]
            | (((base >> 16) & 0xFF) << 32)         // Base[23:16]
            | (0x89u64 << 40)                       // Type=Avail TSS (0x9), P=1, DPL=0
            | (((size >> 16) & 0xF) << 48)          // Limit[19:16]
            | (((base >> 24) & 0xFF) << 56);        // Base[31:24]

        GdtEntry(val)
    }

    /// بناء إدخال TSS الثاني (64 بت عليا — Base[63:32] فقط)
    pub fn tss_high(tss: &Tss) -> Self {
        GdtEntry(tss.base_addr() >> 32)
    }

    /// القيمة الخام للواصف
    #[inline]
    pub fn raw(self) -> u64 {
        self.0
    }

    /// استخراج مستوى الصلاحيات من الواصف
    pub fn dpl(&self) -> u8 {
        ((self.0 >> 45) & 0x3) as u8
    }
}

// ─────────────────────────────────────────────────────────────────────
// Selector — محدد المقطع (Segment Selector)
// ─────────────────────────────────────────────────────────────────────

/// محدد المقطع (16-bit): Bits[15:3]=Index, Bit[2]=TI, Bits[1:0]=RPL
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selector(u16);

impl Selector {
    const fn from_index(idx: u16, rpl: u16) -> Self {
        Selector((idx << 3) | rpl)
    }

    pub const fn kernel_code()  -> Self { Self::from_index(1, 0) }
    pub const fn kernel_data()  -> Self { Self::from_index(2, 0) }
    pub const fn user_data()    -> Self { Self::from_index(3, 3) }
    pub const fn user_code()    -> Self { Self::from_index(4, 3) }
    pub const fn tss()          -> Self { Self::from_index(5, 0) }

    /// رقم الإدخال في الجدول (Index في GDT)
    pub fn index(self) -> u16 { self.0 >> 3 }

    /// مستوى الصلاحيات (RPL في البتين الدنيين)
    pub fn dpl(self) -> PrivLevel {
        match self.0 & 0x3 {
            0 => PrivLevel::Ring0,
            _ => PrivLevel::Ring3,
        }
    }

    /// القيمة الخام للمحدد
    pub fn raw(self) -> u16 { self.0 }
}

// ─────────────────────────────────────────────────────────────────────
// GdtTable — الجدول الكامل (7 إدخالات)
// ─────────────────────────────────────────────────────────────────────

/// جدول GDT الكامل — 7 إدخالات × 8 بايت = 56 بايت
#[repr(C, align(8))]
pub struct GdtTable {
    entries: [GdtEntry; 7],
}

impl GdtTable {
    /// إنشاء GDT فارغ (كل الإدخالات null)
    pub const fn new() -> Self {
        GdtTable {
            entries: [GdtEntry::null(); 7],
        }
    }

    /// تهيئة GDT الكاملة بالواصفات الصحيحة مع ربط TSS
    ///
    /// يُستدعى مرة واحدة في بداية تشغيل النواة (BSP) أو لكل AP.
    pub fn init(&mut self, tss: &Tss) {
        self.entries[0] = GdtEntry::null();
        self.entries[1] = GdtEntry::kernel_code();
        self.entries[2] = GdtEntry::kernel_data();
        self.entries[3] = GdtEntry::user_data();   // User Data قبل User Code!
        self.entries[4] = GdtEntry::user_code();
        self.entries[5] = GdtEntry::tss_low(tss);
        self.entries[6] = GdtEntry::tss_high(tss);
    }

    /// الوصول لإدخال بالفهرس مع صمام الأمان
    pub fn get(&self, idx: usize) -> Result<GdtEntry, ArchError> {
        if idx < 7 {
            Ok(self.entries[idx])
        } else {
            Err(ArchError::GdtIndexOutOfRange)
        }
    }

    /// عدد الإدخالات
    pub fn len(&self) -> usize { 7 }

    /// عنوان الجدول (للـ GDTR)
    pub fn base_addr(&self) -> u64 {
        self.entries.as_ptr() as u64
    }

    /// حجم الجدول بالبايت - 1 (للـ GDTR limit)
    pub fn limit(&self) -> u16 {
        (7 * 8 - 1) as u16
    }
}

// ─────────────────────────────────────────────────────────────────────
// إثباتات Kani
// ─────────────────────────────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;

    /// إثبات 1: سلامة حدود واصفات GDT
    /// لا يمكن الوصول لفهرس >= 7
    #[kani::proof]
    fn proof_gdt_bounds() {
        let gdt = GdtTable::new();
        let idx: usize = kani::any();
        if idx >= 7 {
            let result = gdt.get(idx);
            assert!(matches!(result, Err(ArchError::GdtIndexOutOfRange)));
        } else {
            let result = gdt.get(idx);
            assert!(result.is_ok());
        }
    }

    /// إثبات 2: عزل صلاحيات المستخدم عن النواة
    /// DPL لواصف المستخدم دائماً 3 ولا يمكن أن يكون 0
    #[kani::proof]
    fn proof_user_kernel_privilege_isolation() {
        let user_cs = GdtEntry::user_code();
        let user_ds = GdtEntry::user_data();
        let kern_cs = GdtEntry::kernel_code();
        let kern_ds = GdtEntry::kernel_data();

        // المستخدم دائماً DPL=3
        assert_eq!(user_cs.dpl(), 3);
        assert_eq!(user_ds.dpl(), 3);

        // النواة دائماً DPL=0
        assert_eq!(kern_cs.dpl(), 0);
        assert_eq!(kern_ds.dpl(), 0);

        // لا تقاطع بين صلاحيات المستخدم والنواة
        assert_ne!(user_cs.dpl(), kern_cs.dpl());
    }

    /// إثبات 3: ترتيب sysret — User Data في 0x18، User Code في 0x20
    #[kani::proof]
    fn proof_sysret_selector_order() {
        let ud = Selector::user_data();
        let uc = Selector::user_code();
        // sysret يحتاج: SS = base+8, CS = base+16
        // أي User Data (0x18) قبل User Code (0x20)
        assert_eq!(ud.index(), 3); // 0x18 >> 3 = 3
        assert_eq!(uc.index(), 4); // 0x20 >> 3 = 4
        assert!(ud.index() < uc.index());
    }
}

