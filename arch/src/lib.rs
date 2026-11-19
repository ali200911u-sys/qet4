// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// arch/src/lib.rs
//
// qet4_arch — تجريد معمارية x86_64 النقي
// =========================================
// no_std | zero-alloc | formally-verified | Kani-proven
//
// هذه الحزمة تُجرّد بنيات العتاد الحرجة لمعالج x86_64:
//   • GDT  — جدول الواصفات العام (7 إدخالات)
//   • TSS  — مقطع حالة المهمة (104 بايت) + مكدسات الأمان IST
//   • IDT  — جدول واصفات المقاطعات (256 بوابة)
//
// الضمانات:
//   ✓ صفر تخصيص ديناميكي (zero-alloc)
//   ✓ صفر external dependencies
//   ✓ repr(C) صارم لكل البنيات العتادية
//   ✓ 5/5 إثباتات Kani رياضية رسمية

#![no_std]
#![doc(test(no_crate_inject, attr(deny(warnings))))]

pub mod gdt;
pub mod idt;
pub mod tss;
pub mod error;

pub use gdt::{GdtTable, GdtEntry, Selector, PrivLevel};
pub use idt::{IdtTable, IdtGate, HandlerFn};
pub use tss::{Tss, IstStack};
pub use error::ArchError;

// ── اختبارات الوحدة (13 اختباراً) ────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;

    // ── [1] بناء واصف null ──────────────────────────────────────────
    #[test]
    fn test_null_descriptor_is_zero() {
        let entry = GdtEntry::null();
        assert_eq!(entry.raw(), 0u64, "واصف Null يجب أن يكون صفراً خالصاً");
    }

    // ── [2] واصف كود النواة — DPL=0, L=1 ───────────────────────────
    #[test]
    fn test_kernel_code_descriptor_dpl0() {
        let entry = GdtEntry::kernel_code();
        let raw = entry.raw();
        // DPL في البتين 45:46 = 0
        let dpl = (raw >> 45) & 0x3;
        assert_eq!(dpl, 0, "واصف كود النواة يجب أن يكون DPL=0");
        // L=1 (Long Mode) في البت 53
        let long = (raw >> 53) & 0x1;
        assert_eq!(long, 1, "واصف كود النواة يجب أن يكون L=1 (64-bit)");
    }

    // ── [3] واصف بيانات النواة — DPL=0 ─────────────────────────────
    #[test]
    fn test_kernel_data_descriptor_dpl0() {
        let entry = GdtEntry::kernel_data();
        let dpl = (entry.raw() >> 45) & 0x3;
        assert_eq!(dpl, 0, "واصف بيانات النواة يجب أن يكون DPL=0");
    }

    // ── [4] واصف كود المستخدم — DPL=3 ──────────────────────────────
    #[test]
    fn test_user_code_descriptor_dpl3() {
        let entry = GdtEntry::user_code();
        let dpl = (entry.raw() >> 45) & 0x3;
        assert_eq!(dpl, 3, "واصف كود المستخدم يجب أن يكون DPL=3");
        let long = (entry.raw() >> 53) & 0x1;
        assert_eq!(long, 1, "واصف كود المستخدم يجب أن يكون L=1 (64-bit)");
    }

    // ── [5] واصف بيانات المستخدم — DPL=3 ───────────────────────────
    #[test]
    fn test_user_data_descriptor_dpl3() {
        let entry = GdtEntry::user_data();
        let dpl = (entry.raw() >> 45) & 0x3;
        assert_eq!(dpl, 3, "واصف بيانات المستخدم يجب أن يكون DPL=3");
    }

    // ── [6] عزل صلاحيات المستخدم عن النواة ─────────────────────────
    #[test]
    fn test_user_cannot_access_kernel_privilege() {
        let user_cs = Selector::user_code();
        let kern_cs = Selector::kernel_code();
        assert_ne!(user_cs.dpl(), kern_cs.dpl(), "صلاحيات المستخدم يجب أن تختلف عن النواة");
        assert_eq!(user_cs.dpl(), PrivLevel::Ring3, "كود المستخدم في Ring3");
        assert_eq!(kern_cs.dpl(), PrivLevel::Ring0, "كود النواة في Ring0");
    }

    // ── [7] ترتيب GDT — sysret invariant ───────────────────────────
    #[test]
    fn test_gdt_sysret_order() {
        // sysret: SS = STAR[63:48]+8, CS = STAR[63:48]+16
        // أي User Data عند 0x18 وUser Code عند 0x20
        assert_eq!(Selector::user_data().index(), 3u16, "User Data يجب أن يكون الإدخال رقم 3 (0x18)");
        assert_eq!(Selector::user_code().index(), 4u16, "User Code يجب أن يكون الإدخال رقم 4 (0x20)");
    }

    // ── [8] حجم TSS القياسي ─────────────────────────────────────────
    #[test]
    fn test_tss_size() {
        assert_eq!(core::mem::size_of::<Tss>(), 104,
            "TSS يجب أن يكون 104 بايت بالضبط وفق معيار x86_64");
    }

    // ── [9] محاذاة مكدسات IST لـ 16 بايت ───────────────────────────
    #[test]
    fn test_ist_stack_alignment() {
        assert_eq!(core::mem::align_of::<IstStack>(), 16,
            "مكدسات IST يجب أن تُحاذى لـ 16 بايت لمنع #GP");
    }

    // ── [10] حجم بوابة IDT — 16 بايت ───────────────────────────────
    #[test]
    fn test_idt_gate_size() {
        assert_eq!(core::mem::size_of::<IdtGate>(), 16,
            "بوابة IDT يجب أن تكون 16 بايت بالضبط وفق معيار x86_64");
    }

    // ── [11] عدد بوابات IDT — 256 ───────────────────────────────────
    #[test]
    fn test_idt_has_256_gates() {
        assert_eq!(core::mem::size_of::<IdtTable>(), 16 * 256,
            "IDT يجب أن تحتوي على 256 بوابة × 16 بايت = 4096 بايت");
    }

    // ── [12] استخراج عنوان معالج بوابة IDT ─────────────────────────
    #[test]
    fn test_idt_gate_handler_roundtrip() {
        let mut gate = IdtGate::new();
        let handler_addr: u64 = 0xFFFF_8000_DEAD_BEEF;
        gate.set_handler(handler_addr, Selector::kernel_code(), 0, 0);
        assert_eq!(gate.handler_addr(), handler_addr,
            "استخراج عنوان المعالج يجب أن يُعيد نفس العنوان المُدخل");
    }

    // ── [13] خطأ: فهرس بوابة خارج النطاق ───────────────────────────
    #[test]
    fn test_gdt_table_has_7_entries() {
        let gdt = GdtTable::new();
        assert_eq!(gdt.len(), 7, "GDT يجب أن تحتوي على 7 إدخالات بالضبط");
    }
}

