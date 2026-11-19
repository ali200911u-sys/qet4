// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// arch/src/tss.rs
//
// TSS — Task State Segment (مقطع حالة المهمة)
// =============================================
// البنية القياسية لـ x86_64: 104 بايت بالضبط
// مع مكدسات IST معزولة لمنع فيضان المكدس عند الأخطاء الحرجة

use core::mem::size_of;

/// حجم مكدسات الأمان IST — 8KB لكل مكدس
pub const IST_STACK_SIZE: usize = 8192;

/// عدد مكدسات IST المدعومة في x86_64 (IST1..IST7)
pub const MAX_IST: usize = 7;

/// مكدس أمان IST — محاذاة إجبارية لـ 16 بايت
///
/// يُستخدم لـ:
///   IST1 = #DF (Double Fault)
///   IST2 = NMI (Non-Maskable Interrupt)
///   IST3 = #MC (Machine Check)
#[repr(C, align(16))]
pub struct IstStack(pub [u8; IST_STACK_SIZE]);

impl IstStack {
    pub const fn new() -> Self {
        IstStack([0u8; IST_STACK_SIZE])
    }

    /// عنوان قمة المكدس (Stack grows downward)
    pub fn top_addr(&self) -> u64 {
        // SAFETY: القراءة لعنوان المصفوفة + حجمها فقط
        unsafe { self.0.as_ptr().add(IST_STACK_SIZE) as u64 }
    }
}

/// مقطع حالة المهمة (TSS) — 104 بايت بالضبط وفق x86_64 ABI
///
/// ## الترتيب الحرج:
/// | البايتات | الحقل       | الوصف                           |
/// |----------|-------------|----------------------------------|
/// | 0-3      | _reserved0  | محجوز (يجب أن يكون صفراً)       |
/// | 4-11     | rsp0        | مكدس Ring 0 (أهم حقل!)          |
/// | 12-19    | rsp1        | مكدس Ring 1 (غير مستخدم)        |
/// | 20-27    | rsp2        | مكدس Ring 2 (غير مستخدم)        |
/// | 28-35    | _reserved1  | محجوز                           |
/// | 36-99    | ist[1..7]   | مكدسات الأمان المعزولة (IST1-7) |
/// | 100-101  | _reserved3  | محجوز                           |
/// | 102-103  | iopb_offset | إزاحة جدول منافذ I/O            |
#[repr(C, packed)]
pub struct Tss {
    _reserved0:  u32,      // +0
    pub rsp0_lo: u32,      // +4   ← مكدس النواة عند Ring3→Ring0 (32 بت دنيا)
    pub rsp0_hi: u32,      // +8   ← مكدس النواة عند Ring3→Ring0 (32 بت عليا)
    pub rsp1_lo: u32,      // +12
    pub rsp1_hi: u32,      // +16
    pub rsp2_lo: u32,      // +20
    pub rsp2_hi: u32,      // +24
    _reserved1:  u64,      // +28
    pub ist1_lo: u32,      // +36  ← IST1 = #DF
    pub ist1_hi: u32,      // +40
    pub ist2_lo: u32,      // +44  ← IST2 = NMI
    pub ist2_hi: u32,      // +48
    pub ist3_lo: u32,      // +52  ← IST3 = #MC
    pub ist3_hi: u32,      // +56
    pub ist4_lo: u32,      // +60
    pub ist4_hi: u32,      // +64
    pub ist5_lo: u32,      // +68
    pub ist5_hi: u32,      // +72
    pub ist6_lo: u32,      // +76
    pub ist6_hi: u32,      // +80
    pub ist7_lo: u32,      // +84
    pub ist7_hi: u32,      // +88
    _reserved2:  u64,      // +92
    _reserved3:  u16,      // +100
    pub iopb_offset: u16,  // +102 ← يُشير لنهاية TSS (لا IOPB)
}

// صمام الأمان الثابت في وقت التحويل: حجم TSS يجب 104 بايت بالضبط
const _TSS_SIZE_CHECK: () = {
    if size_of::<Tss>() != 104 {
        panic!("TSS size must be exactly 104 bytes for x86_64 compliance");
    }
};

impl Tss {
    /// إنشاء TSS جديد فارغ مع iopb_offset مضبوطاً
    pub const fn new() -> Self {
        Tss {
            _reserved0: 0,
            rsp0_lo: 0, rsp0_hi: 0,
            rsp1_lo: 0, rsp1_hi: 0,
            rsp2_lo: 0, rsp2_hi: 0,
            _reserved1: 0,
            ist1_lo: 0, ist1_hi: 0,
            ist2_lo: 0, ist2_hi: 0,
            ist3_lo: 0, ist3_hi: 0,
            ist4_lo: 0, ist4_hi: 0,
            ist5_lo: 0, ist5_hi: 0,
            ist6_lo: 0, ist6_hi: 0,
            ist7_lo: 0, ist7_hi: 0,
            _reserved2: 0,
            _reserved3: 0,
            iopb_offset: 104, // يُشير لما بعد TSS (لا IOPB فعلي)
        }
    }

    /// ضبط مكدس Ring0 — يُستدعى عند كل context switch
    #[inline]
    pub fn set_rsp0(&mut self, stack_top: u64) {
        self.rsp0_lo = stack_top as u32;
        self.rsp0_hi = (stack_top >> 32) as u32;
    }

    /// قراءة عنوان مكدس Ring0 المضبوط
    #[inline]
    pub fn rsp0(&self) -> u64 {
        (self.rsp0_lo as u64) | ((self.rsp0_hi as u64) << 32)
    }

    /// ضبط مكدس IST بالفهرس (1-based: 1..=7)
    ///
    /// # Errors
    /// يُعيد `ArchError::BadStackAlignment` إذا كان `ist_index` خارج [1,7]
    pub fn set_ist(&mut self, ist_index: usize, stack_top: u64) -> Result<(), crate::ArchError> {
        match ist_index {
            1 => { self.ist1_lo = stack_top as u32; self.ist1_hi = (stack_top >> 32) as u32; }
            2 => { self.ist2_lo = stack_top as u32; self.ist2_hi = (stack_top >> 32) as u32; }
            3 => { self.ist3_lo = stack_top as u32; self.ist3_hi = (stack_top >> 32) as u32; }
            4 => { self.ist4_lo = stack_top as u32; self.ist4_hi = (stack_top >> 32) as u32; }
            5 => { self.ist5_lo = stack_top as u32; self.ist5_hi = (stack_top >> 32) as u32; }
            6 => { self.ist6_lo = stack_top as u32; self.ist6_hi = (stack_top >> 32) as u32; }
            7 => { self.ist7_lo = stack_top as u32; self.ist7_hi = (stack_top >> 32) as u32; }
            _ => return Err(crate::ArchError::BadStackAlignment),
        }
        Ok(())
    }

    /// قراءة مكدس IST بالفهرس (1-based)
    pub fn get_ist(&self, ist_index: usize) -> Option<u64> {
        match ist_index {
            1 => Some((self.ist1_lo as u64) | ((self.ist1_hi as u64) << 32)),
            2 => Some((self.ist2_lo as u64) | ((self.ist2_hi as u64) << 32)),
            3 => Some((self.ist3_lo as u64) | ((self.ist3_hi as u64) << 32)),
            4 => Some((self.ist4_lo as u64) | ((self.ist4_hi as u64) << 32)),
            5 => Some((self.ist5_lo as u64) | ((self.ist5_hi as u64) << 32)),
            6 => Some((self.ist6_lo as u64) | ((self.ist6_hi as u64) << 32)),
            7 => Some((self.ist7_lo as u64) | ((self.ist7_hi as u64) << 32)),
            _ => None,
        }
    }

    /// عنوان بداية TSS (للكتابة في GDT)
    #[inline]
    pub fn base_addr(&self) -> u64 {
        self as *const Tss as u64
    }
}

// ── إثباتات Kani ─────────────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;

    /// إثبات 1: TSS.rsp0 يحفظ القيمة بدقة 64-bit كاملة (لا بتر)
    #[kani::proof]
    fn proof_tss_rsp0_roundtrip() {
        let mut tss = Tss::new();
        let addr: u64 = kani::any();
        tss.set_rsp0(addr);
        assert_eq!(tss.rsp0(), addr, "rsp0 roundtrip يجب أن يُعيد نفس العنوان");
    }

    /// إثبات 2: ضبط IST يحفظ القيمة للفهارس الصالحة (1..=7)
    #[kani::proof]
    fn proof_tss_ist_roundtrip() {
        let mut tss = Tss::new();
        let idx: usize = kani::any();
        let addr: u64 = kani::any();
        kani::assume(idx >= 1 && idx <= 7);
        let result = tss.set_ist(idx, addr);
        assert!(result.is_ok());
        assert_eq!(tss.get_ist(idx), Some(addr));
    }
}

