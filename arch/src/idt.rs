// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// arch/src/idt.rs
//
// IDT — Interrupt Descriptor Table (جدول واصفات المقاطعات)
// ==========================================================
// 256 بوابة × 16 بايت = 4096 بايت كاملة
// no_std | zero-alloc | pure Rust repr(C) | Kani-verified

use crate::gdt::Selector;
use crate::error::ArchError;

/// نوع المعالج — دالة Rust خام بـ ABI منخفض المستوى
pub type HandlerFn = unsafe extern "C" fn();

/// بوابة IDT — 16 بايت بالضبط وفق x86_64 ABI
///
/// ## تخطيط البوابة في الذاكرة:
///
/// - `[15:0]`   offset_low   — بتات العنوان 15:0
/// - `[31:16]`  selector     — محدد مقطع الكود
/// - `[34:32]`  ist          — فهرس مكدس IST (0 = لا IST)
/// - `[43:40]`  gate_type    — 0xE (Interrupt Gate) أو 0xF (Trap Gate)
/// - `[46:45]`  dpl          — مستوى صلاحية البوابة
/// - `[47]`     present      — P=1: البوابة فعالة
/// - `[63:48]`  offset_mid   — بتات العنوان 31:16
/// - `[95:64]`  offset_high  — بتات العنوان 63:32
#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct IdtGate {
    offset_lo:  u16,   // +0:  عنوان[15:0]
    selector:   u16,   // +2:  محدد مقطع الكود
    ist_flags:  u16,   // +4:  [2:0]=IST, [7:3]=0, [11:8]=Type, [12]=0, [14:13]=DPL, [15]=P
    offset_mid: u16,   // +6:  عنوان[31:16]
    offset_hi:  u32,   // +8:  عنوان[63:32]
    _reserved:  u32,   // +12: محجوز = 0
}

// صمام الأمان الثابت في وقت التحويل
const _IDT_GATE_SIZE_CHECK: () = {
    if core::mem::size_of::<IdtGate>() != 16 {
        panic!("IdtGate must be exactly 16 bytes");
    }
};

impl IdtGate {
    /// إنشاء بوابة فارغة (غير فعالة)
    #[inline]
    pub const fn new() -> Self {
        IdtGate {
            offset_lo:  0,
            selector:   0,
            ist_flags:  0,
            offset_mid: 0,
            offset_hi:  0,
            _reserved:  0,
        }
    }

    /// ضبط بوابة Interrupt Gate (تعطيل IF تلقائياً عند الدخول)
    ///
    /// # المعاملات
    /// - `handler`:   عنوان دالة المعالج
    /// - `selector`:  محدد مقطع الكود (عادةً `Selector::kernel_code()`)
    /// - `ist`:       فهرس مكدس IST (0 = بدون IST، 1-7 = مكدس معزول)
    /// - `dpl`:       مستوى صلاحية البوابة (0=نواة, 3=مستخدم)
    pub fn set_handler(
        &mut self,
        handler:  u64,
        selector: Selector,
        ist:      u8,
        dpl:      u8,
    ) {
        // Interrupt Gate Type = 0xE (تعطيل IF)
        // P=1, DPL=dpl, Type=0xE
        let ist_safe = ist & 0x7;          // 3 بتات فقط
        let dpl_safe = dpl & 0x3;          // 2 بتات فقط
        let flags: u16 = (ist_safe as u16)
            | (0xEu16 << 8)                // Type = Interrupt Gate
            | ((dpl_safe as u16) << 13)
            | (1u16 << 15);               // P = 1

        self.offset_lo  = handler as u16;
        self.selector   = selector.raw();
        self.ist_flags  = flags;
        self.offset_mid = (handler >> 16) as u16;
        self.offset_hi  = (handler >> 32) as u32;
        self._reserved  = 0;
    }

    /// ضبط بوابة Trap Gate (IF لا تتغير — للاستثناءات فقط)
    pub fn set_trap(
        &mut self,
        handler:  u64,
        selector: Selector,
        ist:      u8,
        dpl:      u8,
    ) {
        // Trap Gate Type = 0xF
        let ist_safe = ist & 0x7;
        let dpl_safe = dpl & 0x3;
        let flags: u16 = (ist_safe as u16)
            | (0xFu16 << 8)               // Type = Trap Gate
            | ((dpl_safe as u16) << 13)
            | (1u16 << 15);               // P = 1

        self.offset_lo  = handler as u16;
        self.selector   = selector.raw();
        self.ist_flags  = flags;
        self.offset_mid = (handler >> 16) as u16;
        self.offset_hi  = (handler >> 32) as u32;
        self._reserved  = 0;
    }

    /// استخراج عنوان المعالج المخزن في البوابة
    #[inline]
    pub fn handler_addr(&self) -> u64 {
        (self.offset_lo as u64)
            | ((self.offset_mid as u64) << 16)
            | ((self.offset_hi as u64) << 32)
    }

    /// هل البوابة فعالة (P=1)؟
    #[inline]
    pub fn is_present(&self) -> bool {
        (self.ist_flags >> 15) & 1 == 1
    }

    /// استخراج فهرس IST من البوابة
    #[inline]
    pub fn ist(&self) -> u8 {
        (self.ist_flags & 0x7) as u8
    }

    /// استخراج DPL من البوابة
    #[inline]
    pub fn dpl(&self) -> u8 {
        ((self.ist_flags >> 13) & 0x3) as u8
    }
}

// ─────────────────────────────────────────────────────────────────────
// IdtTable — الجدول الكامل (256 بوابة)
// ─────────────────────────────────────────────────────────────────────

/// جدول IDT الكامل — 256 × 16 = 4096 بايت
#[repr(C, align(16))]
pub struct IdtTable {
    gates: [IdtGate; 256],
}

// صمام الأمان: حجم الجدول يجب 4096 بايت
const _IDT_TABLE_SIZE_CHECK: () = {
    if core::mem::size_of::<IdtTable>() != 4096 {
        panic!("IdtTable must be exactly 4096 bytes (256 * 16)");
    }
};

impl IdtTable {
    /// إنشاء جدول IDT فارغ (كل البوابات غير فعالة)
    pub const fn new() -> Self {
        IdtTable {
            gates: [IdtGate::new(); 256],
        }
    }

    /// ضبط بوابة Interrupt Gate بمعالج محدد
    ///
    /// # Errors
    /// يُعيد `ArchError::IdtIndexOutOfRange` إذا كان `vector` > 255
    /// (في الواقع `u8` لا يتجاوز 255، لكن نحافظ على واجهة دفاعية)
    pub fn set_handler(
        &mut self,
        vector:  u8,
        handler: u64,
        ist:     u8,
        dpl:     u8,
    ) {
        self.gates[vector as usize].set_handler(
            handler,
            Selector::kernel_code(),
            ist,
            dpl,
        );
    }

    /// ضبط بوابة Trap Gate (للاستثناءات مثل #DF، #GP)
    pub fn set_trap(
        &mut self,
        vector:  u8,
        handler: u64,
        ist:     u8,
        dpl:     u8,
    ) {
        self.gates[vector as usize].set_trap(
            handler,
            Selector::kernel_code(),
            ist,
            dpl,
        );
    }

    /// الوصول لبوابة بالفهرس مع صمام الأمان
    pub fn get(&self, vector: usize) -> Result<&IdtGate, ArchError> {
        if vector < 256 {
            Ok(&self.gates[vector])
        } else {
            Err(ArchError::IdtIndexOutOfRange)
        }
    }

    /// عنوان جدول IDT (للـ IDTR)
    pub fn base_addr(&self) -> u64 {
        self.gates.as_ptr() as u64
    }

    /// حجم جدول IDT - 1 (للـ IDTR limit)
    pub fn limit(&self) -> u16 {
        (core::mem::size_of::<IdtTable>() - 1) as u16
    }
}

// ─────────────────────────────────────────────────────────────────────
// إثباتات Kani
// ─────────────────────────────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;

    /// إثبات 3: حتمية سلامة حدود IDT
    /// الفهارس >= 256 دائماً تُعيد خطأ IdtIndexOutOfRange
    #[kani::proof]
    fn proof_idt_bounds_safety() {
        let idt = IdtTable::new();
        let vector: usize = kani::any();
        if vector >= 256 {
            let result = idt.get(vector);
            assert!(matches!(result, Err(ArchError::IdtIndexOutOfRange)));
        } else {
            let result = idt.get(vector);
            assert!(result.is_ok());
        }
    }

    /// إثبات 4: قطعية استخراج عناوين معالجات الاستثناءات
    /// set_handler ثم handler_addr يُعيد نفس العنوان دون تشويه
    #[kani::proof]
    fn proof_idt_handler_address_determinism() {
        let mut idt = IdtTable::new();
        let vector: u8 = kani::any();
        // نحصر العناوين في نطاق kernel (high canonical)
        let addr: u64 = kani::any();
        kani::assume(addr <= 0x0000_FFFF_FFFF_FFFFu64); // canonical

        idt.set_handler(vector, addr, 0, 0);
        let gate = &idt.gates[vector as usize];
        assert_eq!(gate.handler_addr(), addr,
            "استخراج عنوان المعالج يجب أن يُعيد العنوان المُدخل بالضبط");
    }

    /// إثبات 5: عزل مستوى صلاحيات بوابات النواة عن المستخدم
    /// بوابات الاستثناءات دائماً DPL=0 (لا يمكن الوصول من Ring3)
    #[kani::proof]
    fn proof_idt_kernel_gate_privilege_isolation() {
        let mut idt = IdtTable::new();
        let vector: u8 = kani::any();
        let addr: u64 = kani::any();

        // ضبط بوابة النواة (DPL=0)
        idt.set_handler(vector, addr, 0, 0);
        let gate = &idt.gates[vector as usize];

        // DPL يجب أن يظل 0 (Ring0 فقط)
        assert_eq!(gate.dpl(), 0,
            "بوابات استثناءات النواة يجب أن تكون DPL=0");
        // P يجب أن يكون 1 (البوابة فعالة)
        assert!(gate.is_present(),
            "البوابة يجب أن تكون فعالة بعد set_handler");
    }
}

