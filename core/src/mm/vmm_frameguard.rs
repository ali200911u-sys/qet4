// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # Req #16: FrameGuard — RAII لإطار فيزيائي بدون تسريب
///
/// يُضمن تحرير الإطار تلقائياً عند خروجه من النطاق ما لم يُستدعَ commit().
/// يحل مشكلة #213: تسريب الإطارات الفيزيائية عند فشل map_page_in.

pub struct FrameGuard {
    pub paddr: u64,
    committed: bool,
}

impl FrameGuard {
    /// يخصص إطاراً جديداً — يُعيد None إذا نفد PMM
    pub fn new() -> Option<Self> {
        // Safety: alloc_frame آمنة داخل سياق النواة
        let paddr = crate::mm::alloc_frame()?;
        Some(Self { paddr, committed: false })
    }

    /// يُسجّل الإطار كـ "مُستخدم" — لن يُحرَّر عند Drop
    pub fn commit(mut self) -> u64 {
        self.committed = true;
        self.paddr
    }
}

impl Drop for FrameGuard {
    fn drop(&mut self) {
        if !self.committed && self.paddr != 0 {
            // Safety: نُحرر إطاراً خصّصناه ولم يُرسم في أي جدول صفحات
            unsafe { crate::mm::dealloc_frame(self.paddr); }
        }
    }
}

