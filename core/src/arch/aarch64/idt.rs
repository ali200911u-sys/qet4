// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

//! Exception Vector Table — AArch64 stub
//!
//! ## ⚠️ P30-fix: غير مُنفَّذ
//! AArch64 لا تملك IDT — تستخدم Exception Vector Table عبر سجل VBAR_EL1.
//! هذا الملف سُمِّي `idt.rs` للتوافق مع واجهة HAL الموحدة، لكن التنفيذ
//! الفعلي يتطلب جدول 2KB مُحاذٍ على 2KB يحتوي على 16 vector handler.

pub fn init() {
    // P30-fix: loop+log بدلاً من todo!() panic مجهول
    // على العتاد الحقيقي: اكتب عنوان vector table في VBAR_EL1
    unsafe {
        crate::serial_log!("[arm64] FATAL: idt::init() not implemented — VBAR_EL1 setup required");
        loop { core::hint::spin_loop(); }
    }
}
