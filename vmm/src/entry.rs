// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// vmm/src/entry.rs
//
// PageTableEntry — إدخال جدول الصفحات x86_64
// =============================================
// كل إدخال = u64، يُقسَّم:
//   bits 0..11  : أعلام
//   bits 12..51 : عنوان الإطار الفيزيائي (محاذى 4KB)
//   bits 52..62 : محجوز
//   bit  63     : NX (No-Execute)

/// قناع استخراج العنوان الفيزيائي من إدخال
pub const ADDR_MASK: u64 = 0x000F_FFFF_FFFF_F000;

// ── أعلام الإدخال ─────────────────────────────────────────────────

/// الصفحة موجودة في الذاكرة
pub const PTE_PRESENT:       u64 = 1 << 0;
/// قابلة للكتابة
pub const PTE_WRITABLE:      u64 = 1 << 1;
/// يملك Ring 3 حق الوصول
pub const PTE_USER:          u64 = 1 << 2;
/// Write-Through caching
pub const PTE_WRITE_THROUGH: u64 = 1 << 3;
/// تعطيل الكاش (MMIO, Framebuffer)
pub const PTE_CACHE_DISABLE: u64 = 1 << 4;
/// وُصلت (يضبطه المعالج)
pub const PTE_ACCESSED:      u64 = 1 << 5;
/// كُتب فيها (يضبطه المعالج)
pub const PTE_DIRTY:         u64 = 1 << 6;
/// صفحة ضخمة (2MB عند PD أو 1GB عند PDP)
pub const PTE_HUGE:          u64 = 1 << 7;
/// لا تنفيذ (NX bit)
pub const PTE_NO_EXEC:       u64 = 1 << 63;

/// الأعلام الافتراضية للجداول الوسيطة (kernel)
pub const INTERMEDIATE_KERNEL: u64 = PTE_PRESENT | PTE_WRITABLE;
/// الأعلام الافتراضية للجداول الوسيطة (user)
pub const INTERMEDIATE_USER:   u64 = PTE_PRESENT | PTE_WRITABLE | PTE_USER;

// ── نوع الإدخال ────────────────────────────────────────────────────

/// إدخال جدول الصفحات — غلاف على u64
#[derive(Clone, Copy, PartialEq, Eq, Default)]
#[repr(transparent)]
pub struct PageTableEntry(pub u64);

impl PageTableEntry {
    /// إدخال فارغ (not present)
    pub const fn empty() -> Self { PageTableEntry(0) }

    /// إنشاء إدخال من عنوان فيزيائي وأعلام
    pub const fn new(phys: u64, flags: u64) -> Self {
        PageTableEntry((phys & ADDR_MASK) | flags | PTE_PRESENT)
    }

    /// هل الصفحة موجودة؟
    pub fn is_present(self) -> bool { self.0 & PTE_PRESENT != 0 }

    /// العنوان الفيزيائي للإطار (بدون الأعلام)
    pub fn frame_phys(self) -> u64 { self.0 & ADDR_MASK }

    /// الأعلام فقط (بدون العنوان)
    pub fn flags(self) -> u64 { self.0 & !ADDR_MASK }

    /// هل يملك المستخدم حق الوصول؟
    pub fn is_user(self) -> bool { self.0 & PTE_USER != 0 }

    /// هل هي قابلة للكتابة؟
    pub fn is_writable(self) -> bool { self.0 & PTE_WRITABLE != 0 }

    /// هل التنفيذ ممنوع؟
    pub fn is_no_exec(self) -> bool { self.0 & PTE_NO_EXEC != 0 }

    /// دمج أعلام جديدة مع الموجودة — يُستخدم لـ update_flags
    pub fn merge_flags(self, new_flags: u64) -> Self {
        let mut raw = self.0;
        // لو الجديدة قابلة للكتابة → أضف
        if new_flags & PTE_WRITABLE != 0 { raw |= PTE_WRITABLE; }
        // لو الجديدة تسمح بالتنفيذ → ازل NX
        if new_flags & PTE_NO_EXEC == 0  { raw &= !PTE_NO_EXEC; }
        // لو الجديدة لمستخدم → أضف USER
        if new_flags & PTE_USER != 0     { raw |= PTE_USER; }
        PageTableEntry(raw)
    }

    /// تعيين القيمة الخام
    pub fn set_raw(&mut self, val: u64) { self.0 = val; }
    /// قراءة القيمة الخام
    pub fn raw(self) -> u64 { self.0 }
}
