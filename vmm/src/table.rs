// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// vmm/src/table.rs
//
// PageTable — جدول صفحات (512 إدخال) + المشي والعمليات
// ======================================================
// التصميم النقي: لا عتاد، لا static. الوصول للذاكرة الفيزيائية
// يمر عبر Trait (FrameAllocator + PhysAccess).

use crate::entry::{PageTableEntry, INTERMEDIATE_KERNEL, INTERMEDIATE_USER, PTE_PRESENT, PTE_USER};
use crate::error::VmmError;

/// عدد الإدخالات في كل جدول
pub const TABLE_ENTRIES: usize = 512;

/// حجم الصفحة: 4096 بايت
pub const PAGE_SIZE: usize = 4096;

// ── Traits النقية ─────────────────────────────────────────────────────

/// حجز وتحرير الإطارات الفيزيائية — تُنفَّذ من PMM في النواة
/// أو من مصفوفة في الـ Host للاختبارات
pub trait FrameAllocator {
    /// حجز إطار 4KB محاذى — يُرجع None عند نفاد الذاكرة
    fn alloc_frame(&mut self) -> Option<u64>;
    /// تحرير إطار فيزيائي
    fn free_frame(&mut self, phys: u64);
}

/// الوصول للذاكرة الفيزيائية — قراءة وكتابة إدخالات الجداول
/// في النواة: Identity Map (phys == virt)
/// في الـ Host: مصفوفة تمثيل
pub trait PhysAccess {
    /// قراءة u64 من عنوان فيزيائي بإزاحة (بالـ u64)
    fn read_entry(&self, phys: u64, idx: usize) -> PageTableEntry;
    /// كتابة u64 في عنوان فيزيائي بإزاحة (بالـ u64)
    fn write_entry(&mut self, phys: u64, idx: usize, entry: PageTableEntry);
    /// تصفير 4096 بايت في عنوان فيزيائي — لازم قبل أي جدول جديد
    fn zero_frame(&mut self, phys: u64);
}

// ── المشي في الجداول: الدالة المشتركة ──────────────────────────────

/// ضمان وجود جدول وسيط — إنشاؤه مصفّراً إذا لم يكن موجوداً
/// يُرجع العنوان الفيزيائي للجدول الوسيط
fn ensure_table<A: FrameAllocator, M: PhysAccess>(
    mem:   &mut M,
    alloc: &mut A,
    parent_phys: u64,
    idx:         usize,
    user:        bool,
) -> Result<u64, VmmError> {
    let entry = mem.read_entry(parent_phys, idx);
    if entry.is_present() {
        return Ok(entry.frame_phys());
    }
    // لا يوجد جدول وسيط — اطلب إطاراً جديداً
    let new_frame = alloc.alloc_frame().ok_or(VmmError::OutOfFrames)?;
    // ← القاعدة الذهبية: تصفير فوري قبل أي استخدام
    mem.zero_frame(new_frame);
    // أعلام الجداول الوسيطة: دائماً Present + Writable
    let flags = if user { INTERMEDIATE_USER } else { INTERMEDIATE_KERNEL };
    mem.write_entry(parent_phys, idx, PageTableEntry::new(new_frame, flags & !PTE_PRESENT));
    Ok(new_frame)
}

// ── عمليات الجدول الأساسية ────────────────────────────────────────────

/// ربط عنوان افتراضي بعنوان فيزيائي
///
/// # الأخطاء
/// - `AlreadyMapped`  : الصفحة مربوطة مسبقاً
/// - `OutOfFrames`    : لا إطارات متاحة لجداول وسيطة
/// - `NotAligned`     : العناوين غير محاذية
/// - `NonCanonical`   : العنوان الافتراضي غير كانوني
pub fn map_page<A: FrameAllocator, M: PhysAccess>(
    mem:      &mut M,
    alloc:    &mut A,
    pml4_phys: u64,
    virt:      u64,
    phys:      u64,
    flags:     u64,
) -> Result<(), VmmError> {
    use crate::addr::{check_page_addr, pml4_idx, pdp_idx, pd_idx, pt_idx};

    check_page_addr(virt)?;
    check_page_addr(phys)?;

    let user = flags & PTE_USER != 0;

    let pdp_phys = ensure_table(mem, alloc, pml4_phys, pml4_idx(virt), user)?;
    let pd_phys  = ensure_table(mem, alloc, pdp_phys,  pdp_idx(virt),  user)?;
    let pt_phys  = ensure_table(mem, alloc, pd_phys,   pd_idx(virt),   user)?;

    let idx   = pt_idx(virt);
    let entry = mem.read_entry(pt_phys, idx);

    if entry.is_present() {
        return Err(VmmError::AlreadyMapped);
    }

    mem.write_entry(pt_phys, idx, PageTableEntry::new(phys, flags));
    Ok(())
}

/// ترجمة عنوان افتراضي → فيزيائي مع الإزاحة
pub fn translate<M: PhysAccess>(
    mem:      &M,
    pml4_phys: u64,
    virt:      u64,
) -> Option<u64> {
    use crate::addr::{pml4_idx, pdp_idx, pd_idx, pt_idx, page_offset};

    let e4 = mem.read_entry(pml4_phys, pml4_idx(virt));
    if !e4.is_present() { return None; }

    let e3 = mem.read_entry(e4.frame_phys(), pdp_idx(virt));
    if !e3.is_present() { return None; }

    let e2 = mem.read_entry(e3.frame_phys(), pd_idx(virt));
    if !e2.is_present() { return None; }

    let e1 = mem.read_entry(e2.frame_phys(), pt_idx(virt));
    if !e1.is_present() { return None; }

    Some(e1.frame_phys() | page_offset(virt))
}

/// فك ربط صفحة — يُرجع العنوان الفيزيائي كي يُحرَّر في PMM
pub fn unmap_page<M: PhysAccess>(
    mem:      &mut M,
    pml4_phys: u64,
    virt:      u64,
) -> Option<u64> {
    use crate::addr::{pml4_idx, pdp_idx, pd_idx, pt_idx};

    let e4 = mem.read_entry(pml4_phys, pml4_idx(virt));
    if !e4.is_present() { return None; }

    let e3 = mem.read_entry(e4.frame_phys(), pdp_idx(virt));
    if !e3.is_present() { return None; }

    let e2 = mem.read_entry(e3.frame_phys(), pd_idx(virt));
    if !e2.is_present() { return None; }

    let pt_phys = e2.frame_phys();
    let idx = pt_idx(virt);
    let e1 = mem.read_entry(pt_phys, idx);
    if !e1.is_present() { return None; }

    let frame = e1.frame_phys();
    mem.write_entry(pt_phys, idx, PageTableEntry::empty());
    Some(frame)
}

/// تحديث أعلام صفحة موجودة (دمج صلاحيات)
pub fn update_flags<M: PhysAccess>(
    mem:      &mut M,
    pml4_phys: u64,
    virt:      u64,
    new_flags: u64,
) {
    use crate::addr::{pml4_idx, pdp_idx, pd_idx, pt_idx};

    let e4 = mem.read_entry(pml4_phys, pml4_idx(virt));
    if !e4.is_present() { return; }
    let e3 = mem.read_entry(e4.frame_phys(), pdp_idx(virt));
    if !e3.is_present() { return; }
    let e2 = mem.read_entry(e3.frame_phys(), pd_idx(virt));
    if !e2.is_present() { return; }

    let pt_phys = e2.frame_phys();
    let idx = pt_idx(virt);
    let e1 = mem.read_entry(pt_phys, idx);
    if !e1.is_present() { return; }

    mem.write_entry(pt_phys, idx, e1.merge_flags(new_flags));
}
