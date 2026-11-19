// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// نقطة الدخول الوهمية — الإثباتات تعمل عبر cargo kani
fn main() {}

// ─── تضمين bootloader-core مباشرةً (نفس الملف الثنائي) ──────────────────
// هذا يضمن أن Kani يترجم نفس كود lib.rs الذي يُبنى في qet4-bootloader.efi
// أي تغيير في core/src/lib.rs يؤثر فوراً على هذه الإثباتات
#[path = "../../core/src/lib.rs"]
mod core_lib;

// ─── استيراد ملفات الإثبات ────────────────────────────────────────────────
mod verify_elf;
mod verify_mmap;
mod verify_gop;
mod verify_handover;   // شروط التسليم للنواة (RSP, RDI, entry_point)
mod verify_fsm;        // آلة الحالات برمجياً
mod verify_refinement; // ربط الإثباتات بالكود الحقيقي
mod verify_contracts;  // إثباتات العقود على الكود المشترك الحقيقي
