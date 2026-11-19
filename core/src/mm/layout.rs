// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # تخطيط الذاكرة الافتراضية — مصدر الحقيقة الوحيد
///
/// كل الثوابت المتعلقة بتخطيط الذاكرة مُعرّفة هنا.
/// لا تكتب أرقام عناوين مباشرة في ملفات أخرى!
///
/// ## الخريطة (أول 4GB):
/// ```text
/// 0x0000_0000 ─ 0x7FFF_FFFF  (0-2GB)    identity map (نواة + أجهزة)
/// 0x8000_0000 ─ 0x8FFF_FFFF  (2-2.25GB) كود المستخدم (USER_CODE_BASE)
/// 0x9000_0000 ─ 0x9FFF_FFFF  (2.25-2.5GB) مكدسات المستخدم (USER_STACK_BASE)
/// 0xA000_0000 ─ 0xBFFF_FFFF  (2.5-3GB)  مكدسات النواة (KERNEL_STACKS_BASE)
/// 0xE000_0000 ─ 0xEFFF_FFFF  (3.5-3.75GB) framebuffer (FB_VIRT_BASE)
/// ```

/// بداية منطقة كود المستخدم — كل slot يحصل على USER_SLOT_SIZE
pub const USER_CODE_BASE: u64 = 0x8000_0000;

/// بداية منطقة heap المستخدم (sys_mmap) — فوق ELF مباشرة
/// لمنع تصادم mmap مع كود الـ ELF أو مكدسات النواة
pub const USER_HEAP_BASE: u64 = 0x8100_0000;

/// بداية منطقة مكدسات المستخدم — كل slot يحصل على USER_SLOT_SIZE
pub const USER_STACK_BASE: u64 = 0x9000_0000;

/// نهاية مساحة المستخدم = بداية مكدسات النواة
/// أي عنوان ≥ هذا يُرفض في validate_user_buffer
pub const USER_SPACE_END: u64 = 0xA000_0000;

/// بداية مكدسات النواة — cross-mapped في كل CR3
/// كل slot يحصل على KERNEL_STACK_SIZE + 4096 (guard page)
pub const KERNEL_STACKS_BASE: u64 = 0xA000_0000;

/// عنوان الـ Framebuffer الافتراضي (PDP[3])
pub const FB_VIRT_BASE: u64 = 0xE000_0000;

/// بداية كومة النواة (kernel heap)
pub const HEAP_START: u64 = 0x4444_4444_0000;

/// حجم كل slot لكود/مكدس المستخدم
pub const USER_SLOT_SIZE: u64 = 0x10000; // 64KB (للكود)

/// Phase 38-A: حجم منطقة مكدس المستخدم الافتراضية (2MB لكل عملية)
/// الصفحات تُحجز on-demand بواسطة Page Fault handler
pub const USER_STACK_VIRT_SIZE: u64 = 0x20_0000; // 2MB
/// عدد الصفحات المُحجزة مبدئياً عند spawn (4 صفحات = 16KB)
pub const USER_STACK_INITIAL_PAGES: usize = 4;

/// عدد صفحات مكدس النواة لكل عملية
pub const KERNEL_STACK_PAGES: usize = 2;

/// حجم مكدس النواة لكل عملية (بالبايت)
pub const KERNEL_STACK_SIZE: usize = KERNEL_STACK_PAGES * 4096; // 8KB
