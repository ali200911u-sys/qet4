// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// vmm/src/lib.rs
//
// qet4_vmm — مدير الذاكرة الافتراضية النقي (4-Level Paging)
// ===========================================================
// no_std | لا عتاد | لا static | لا mutex
// التجريد يمر عبر FrameAllocator + PhysAccess traits

#![no_std]

pub mod addr;
pub mod entry;
pub mod error;
pub mod space;
pub mod table;

pub use entry::{
    PageTableEntry,
    PTE_PRESENT, PTE_WRITABLE, PTE_USER,
    PTE_CACHE_DISABLE, PTE_WRITE_THROUGH,
    PTE_HUGE, PTE_NO_EXEC, PTE_ACCESSED, PTE_DIRTY,
    ADDR_MASK,
};
pub use error::VmmError;
pub use table::{FrameAllocator, PhysAccess, PAGE_SIZE, map_page, translate, unmap_page, update_flags};
pub use space::{create_user_space, validate_user_buffer};
pub use addr::{
    pml4_idx, pdp_idx, pd_idx, pt_idx, page_offset,
    is_canonical, check_canonical, check_page_addr,
    validate_user_range, assemble_virt,
    USER_CANONICAL_MAX,
};

// ── اختبارات الوحدة ───────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    extern crate std;
    use std::vec::Vec;
    use std::collections::HashMap;

    // ── مُخصص إطارات وهمي للاختبار ──────────────────────────────────────

    struct BumpAlloc {
        pool: Vec<u64>, // إطارات متاحة
        next: usize,
    }

    impl BumpAlloc {
        fn new(count: usize) -> Self {
            // إطارات وهمية على عناوين محاذية 4KB ولا تبدأ من الصفر
            let pool: Vec<u64> = (1..=count as u64)
                .map(|i| i * 0x1000)
                .collect();
            BumpAlloc { pool, next: 0 }
        }
        #[allow(dead_code)]
        fn free_count(&self) -> usize { self.pool.len() - self.next }
    }

    impl FrameAllocator for BumpAlloc {
        fn alloc_frame(&mut self) -> Option<u64> {
            if self.next < self.pool.len() {
                let f = self.pool[self.next];
                self.next += 1;
                Some(f)
            } else { None }
        }
        fn free_frame(&mut self, _phys: u64) {}
    }

    // ── وصول وهمي للذاكرة الفيزيائية ───────────────────────────────────

    struct FlatMem {
        // محاكاة الذاكرة: phys → [512 إدخال]
        frames: HashMap<u64, [u64; 512]>,
    }

    impl FlatMem {
        fn new() -> Self { FlatMem { frames: HashMap::new() } }
    }

    impl PhysAccess for FlatMem {
        fn read_entry(&self, phys: u64, idx: usize) -> PageTableEntry {
            let val = self.frames.get(&phys).map(|f| f[idx]).unwrap_or(0);
            PageTableEntry(val)
        }
        fn write_entry(&mut self, phys: u64, idx: usize, entry: PageTableEntry) {
            self.frames.entry(phys).or_insert([0u64; 512])[idx] = entry.raw();
        }
        fn zero_frame(&mut self, phys: u64) {
            self.frames.insert(phys, [0u64; 512]);
        }
    }

    fn setup() -> (FlatMem, BumpAlloc, u64) {
        let mut mem   = FlatMem::new();
        let mut alloc = BumpAlloc::new(64);
        let pml4 = alloc.alloc_frame().unwrap();
        mem.zero_frame(pml4);
        (mem, alloc, pml4)
    }

    // ── [1] تفكيك العنوان الافتراضي ───────────────────────────────────

    #[test]
    fn test_index_extraction() {
        // 0xFFFF_8000_0000_0000 = kernel canonical min
        // bits: sign=1111 pml4=256 pdp=0 pd=0 pt=0 offset=0
        let virt = 0xFFFF_8000_0000_0000u64;
        assert_eq!(pml4_idx(virt), 256);
        assert_eq!(pdp_idx(virt),  0);
        assert_eq!(pd_idx(virt),   0);
        assert_eq!(pt_idx(virt),   0);
        assert_eq!(page_offset(virt), 0);
    }

    #[test]
    fn test_index_extraction_user() {
        // 0x0000_8002_0041_0ABC
        let virt = 0x0000_8002_0041_0ABCu64;
        assert_eq!(pml4_idx(virt), 0x100); // bit 39..47 = 0x100
        assert_eq!(page_offset(virt), 0xABC);
    }

    // ── [2] العناوين غير الكانونية ────────────────────────────────────

    #[test]
    fn test_non_canonical_rejected() {
        // 0x0001_0000_0000_0000 — bit47=0 لكن bits[63:48]≠0
        assert!(!is_canonical(0x0001_0000_0000_0000));
        assert_eq!(check_canonical(0x0001_0000_0000_0000), Err(VmmError::NonCanonical));
    }

    #[test]
    fn test_canonical_valid() {
        assert!(is_canonical(0x0000_7FFF_FFFF_FFFF)); // user max
        assert!(is_canonical(0xFFFF_8000_0000_0000)); // kernel min
        assert!(is_canonical(0x0000_0000_0000_0000)); // null (canonical)
        assert!(is_canonical(0xFFFF_FFFF_FFFF_FFFF)); // max kernel
    }

    // ── [3] PageTableEntry: أعلام وعناوين ────────────────────────────

    #[test]
    fn test_pte_flags_and_addr() {
        let pte = PageTableEntry::new(0x5000, PTE_WRITABLE | PTE_USER);
        assert!(pte.is_present());
        assert!(pte.is_writable());
        assert!(pte.is_user());
        assert_eq!(pte.frame_phys(), 0x5000);
        // العنوان لا يتداخل مع الأعلام
        assert_eq!(pte.frame_phys() & !ADDR_MASK, 0);
    }

    #[test]
    fn test_pte_addr_not_corrupted_by_flags() {
        let phys = 0x0004_0000_0000_5000u64;
        let flags = PTE_WRITABLE | PTE_NO_EXEC | PTE_USER;
        let pte = PageTableEntry::new(phys, flags);
        assert_eq!(pte.frame_phys(), phys & ADDR_MASK);
    }

    // ── [4] ربط صفحة واحدة بنجاح ─────────────────────────────────────

    #[test]
    fn test_map_single_page() {
        let (mut mem, mut alloc, pml4) = setup();
        let virt = 0x0000_1000u64;
        let phys = 0x2_0000u64;
        map_page(&mut mem, &mut alloc, pml4, virt, phys, PTE_WRITABLE).unwrap();

        let result = translate(&mem, pml4, virt);
        assert_eq!(result, Some(phys));
    }

    // ── [5] منع Double-Map ────────────────────────────────────────────

    #[test]
    fn test_double_map_rejected() {
        let (mut mem, mut alloc, pml4) = setup();
        map_page(&mut mem, &mut alloc, pml4, 0x1000, 0x2000, PTE_WRITABLE).unwrap();
        let result = map_page(&mut mem, &mut alloc, pml4, 0x1000, 0x3000, PTE_WRITABLE);
        assert_eq!(result, Err(VmmError::AlreadyMapped));
    }

    // ── [6] الترجمة مع الإزاحة ────────────────────────────────────────

    #[test]
    fn test_translate_with_offset() {
        let (mut mem, mut alloc, pml4) = setup();
        let virt_page = 0x5000u64;
        let phys_page = 0x9000u64;
        map_page(&mut mem, &mut alloc, pml4, virt_page, phys_page, PTE_WRITABLE).unwrap();

        // ترجمة مع إزاحة 0xABC
        let virt_with_offset = virt_page | 0xABC;
        let result = translate(&mem, pml4, virt_with_offset);
        assert_eq!(result, Some(phys_page | 0xABC));
    }

    // ── [7] فك ربط + التأكد من إرجاع الإطار وتصفير الإدخال ──────────

    #[test]
    fn test_unmap_clears_entry() {
        let (mut mem, mut alloc, pml4) = setup();
        map_page(&mut mem, &mut alloc, pml4, 0x1000, 0xA000, 0).unwrap();

        let frame = unmap_page(&mut mem, pml4, 0x1000);
        assert_eq!(frame, Some(0xA000));
        // الترجمة يجب أن تُرجع None بعد فك الربط
        assert!(translate(&mem, pml4, 0x1000).is_none());
    }

    // ── [8] نفاد الإطارات أثناء إنشاء جداول وسيطة ───────────────────

    #[test]
    fn test_out_of_frames() {
        let mut mem = FlatMem::new();
        // إطار واحد فقط — يُستخدم كـ PML4، لا يتبقى شيء للجداول الوسيطة
        let mut alloc = BumpAlloc::new(1);
        let pml4 = alloc.alloc_frame().unwrap();
        mem.zero_frame(pml4);

        let result = map_page(&mut mem, &mut alloc, pml4, 0x1000, 0x2000, 0);
        assert_eq!(result, Err(VmmError::OutOfFrames));
    }

    // ── [9] دمج أعلام الصلاحيات ──────────────────────────────────────

    #[test]
    fn test_merge_flags() {
        let (mut mem, mut alloc, pml4) = setup();
        // رُبطت أولاً بدون كتابة + NX
        map_page(&mut mem, &mut alloc, pml4, 0x1000, 0x2000, PTE_NO_EXEC).unwrap();

        // نضيف WRITABLE ونزيل NX
        update_flags(&mut mem, pml4, 0x1000, PTE_WRITABLE);
        // فك الربط لقراءة الإدخال مباشرة
        use crate::addr::pt_idx;
        let e4 = mem.read_entry(pml4, pml4_idx(0x1000));
        let e3 = mem.read_entry(e4.frame_phys(), pdp_idx(0x1000));
        let e2 = mem.read_entry(e3.frame_phys(), pd_idx(0x1000));
        let e1 = mem.read_entry(e2.frame_phys(), pt_idx(0x1000));
        assert!(e1.is_writable());
    }

    // ── [10] عزل فضاء المستخدم ───────────────────────────────────────

    #[test]
    fn test_user_space_isolation() {
        let (mut mem, mut alloc, boot_pml4) = setup();
        // ربط صفحة في منطقة المستخدم (PDP[2] = 0x8000_0000..0xBFFF_FFFF)
        // هذه المنطقة لا تُستنسخ في create_user_space
        let user_virt = 0x8000_1000u64;
        map_page(&mut mem, &mut alloc, boot_pml4, user_virt, 0xA000, PTE_USER).unwrap();
        // التأكد من وجودها في boot
        assert!(translate(&mem, boot_pml4, user_virt).is_some());

        // إنشاء فضاء مستخدم جديد
        let new_pml4 = create_user_space(&mut mem, &mut alloc, boot_pml4).unwrap();

        // الصفحة المربوطة في boot (PDP[2]) يجب ألا تظهر في الفضاء الجديد
        let result = translate(&mem, new_pml4, user_virt);
        assert!(result.is_none(), "New user space must not inherit boot user mappings");
    }

    // ── [11] فحص بافر المستخدم — عناوين نواة مرفوضة ────────────────

    #[test]
    fn test_validate_user_buffer_rejects_kernel_addr() {
        let (mem, _, pml4) = setup();
        // عنوان نواة كانوني: 0xFFFF_8000_0000_0000
        assert!(!validate_user_buffer(&mem, pml4, 0xFFFF_8000_0000_0000, 64, false));
    }

    #[test]
    fn test_validate_user_buffer_overflow() {
        let (mem, _, pml4) = setup();
        // ptr + len يفيض usize/u64
        assert!(!validate_user_buffer(&mem, pml4, 0xFFFF_FFFF_FFFF_FFF0, 64, false));
    }

    // ── [12] تصفير الجداول الجديدة ───────────────────────────────────

    #[test]
    fn test_new_tables_zeroed() {
        let (mut mem, mut alloc, pml4) = setup();
        // ربط صفحة يُنشئ 3 جداول وسيطة — يجب تصفيرها
        map_page(&mut mem, &mut alloc, pml4, 0x8000_0000, 0xB000, 0).unwrap();

        // قراءة PML4[index(0x8000_0000)] → PDP → PD → PT
        let e4 = mem.read_entry(pml4, pml4_idx(0x8000_0000));
        assert!(e4.is_present());

        let pdp_phys = e4.frame_phys();
        // جميع الإدخالات الأخرى في PDP يجب أن تكون صفراً
        for i in 0..512usize {
            if i == pdp_idx(0x8000_0000) { continue; }
            assert_eq!(
                mem.read_entry(pdp_phys, i).raw(), 0,
                "PDP[{}] should be zero (zeroed frame)", i
            );
        }
    }
}

// ── إثباتات Kani الرياضية ──────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;

    // ── مُخصص بسيط للإثباتات (3 إطارات كحد أقصى) ──────────────────

    struct KaniAlloc { frames: [u64; 6], next: usize }

    impl KaniAlloc {
        fn new() -> Self {
            // إطارات محاذية ومعروفة
            KaniAlloc {
                frames: [0x1000, 0x2000, 0x3000, 0x4000, 0x5000, 0x6000],
                next: 0,
            }
        }
    }

    impl FrameAllocator for KaniAlloc {
        fn alloc_frame(&mut self) -> Option<u64> {
            if self.next < self.frames.len() {
                let f = self.frames[self.next]; self.next += 1; Some(f)
            } else { None }
        }
        fn free_frame(&mut self, _: u64) {}
    }

    // ── ذاكرة بسيطة للإثباتات (10 إطارات فقط) ──────────────────────

    struct KaniMem { data: [[u64; 8]; 16], base: u64 }

    impl KaniMem {
        fn new(base: u64) -> Self { KaniMem { data: [[0u64; 8]; 16], base } }
        fn frame_idx(&self, phys: u64) -> usize {
            ((phys - self.base) / 0x1000) as usize
        }
    }

    impl PhysAccess for KaniMem {
        fn read_entry(&self, phys: u64, idx: usize) -> PageTableEntry {
            let fi = self.frame_idx(phys);
            // Kani: استخدام أول 8 إدخالات فقط للتبسيط
            PageTableEntry(self.data[fi][idx % 8])
        }
        fn write_entry(&mut self, phys: u64, idx: usize, e: PageTableEntry) {
            let fi = self.frame_idx(phys);
            self.data[fi][idx % 8] = e.raw();
        }
        fn zero_frame(&mut self, phys: u64) {
            let fi = self.frame_idx(phys);
            self.data[fi] = [0u64; 8];
        }
    }

    /// [1] إثبات الحفاظ على الإزاحة:
    /// ترجمة عنوان افتراضي تحتفظ بالبتات 0..11
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_offset_preserved() {
        let mut mem   = KaniMem::new(0x1000);
        let mut alloc = KaniAlloc::new();
        let pml4 = alloc.alloc_frame().unwrap();
        mem.zero_frame(pml4);

        let offset: u64 = kani::any();
        kani::assume(offset < 0x1000);

        let virt_page = 0x1_0000u64; // عنوان محاذٍ ومعروف
        let phys_page = 0x2_0000u64;

        if map_page(&mut mem, &mut alloc, pml4, virt_page, phys_page, 0).is_ok() {
            if let Some(result) = translate(&mem, pml4, virt_page | offset) {
                // الإزاحة يجب أن تُحفظ بالضبط
                assert_eq!(result & 0xFFF, offset, "Offset not preserved!");
            }
        }
    }

    /// [2] إثبات العنونة الكانونية:
    /// تفكيك عنوان كانوني وإعادة تجميعه يُعطي نفس القيمة
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_canonical_roundtrip() {
        let virt: u64 = kani::any();
        kani::assume(is_canonical(virt));

        let rebuilt = assemble_virt(
            pml4_idx(virt),
            pdp_idx(virt),
            pd_idx(virt),
            pt_idx(virt),
            page_offset(virt),
        );
        assert_eq!(virt, rebuilt, "Canonical address roundtrip failed!");
    }

    /// [3] إثبات سلامة أقنعة الأعلام:
    /// الأعلام لا تشوّه العنوان الفيزيائي في PageTableEntry
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_flags_dont_corrupt_addr() {
        let phys: u64 = kani::any();
        let flags: u64 = kani::any();
        kani::assume(phys & 0xFFF == 0);    // محاذٍ 4KB
        kani::assume(phys <= ADDR_MASK);    // داخل نطاق 52-bit
        kani::assume(flags & ADDR_MASK == 0); // أعلام فقط بدون عنوان

        let pte = PageTableEntry::new(phys, flags);
        // العنوان يجب أن يُستخرج بدقة
        assert_eq!(pte.frame_phys(), phys & ADDR_MASK, "Flags corrupted physical address!");
        // الأعلام لا تُلوّث العنوان
        assert_eq!(pte.frame_phys() & !ADDR_MASK, 0);
    }

    /// [4] إثبات عزل الصلاحيات:
    /// إدخال بدون USER flag لا يُقرأ كـ user-accessible
    #[kani::proof]
    #[kani::unwind(2)]
    pub fn proof_privilege_isolation() {
        let phys: u64 = kani::any();
        let flags: u64 = kani::any();
        kani::assume(phys & 0xFFF == 0 && phys <= ADDR_MASK);
        // بدون USER flag
        kani::assume(flags & PTE_USER == 0);

        let pte = PageTableEntry::new(phys, flags);
        assert!(!pte.is_user(), "Non-user entry must not grant user access!");
    }

    /// [5] إثبات فك الربط الآمن:
    /// unmap يمسح PRESENT ويمنع الترجمة
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_unmap_determinism() {
        let mut mem   = KaniMem::new(0x1000);
        let mut alloc = KaniAlloc::new();
        let pml4 = alloc.alloc_frame().unwrap();
        mem.zero_frame(pml4);

        let virt = 0x1_0000u64;
        let phys = 0x2_0000u64;

        if map_page(&mut mem, &mut alloc, pml4, virt, phys, 0).is_ok() {
            // التأكد من وجود الصفحة
            assert!(translate(&mem, pml4, virt).is_some());

            // فك الربط
            let frame = unmap_page(&mut mem, pml4, virt);
            assert_eq!(frame, Some(phys), "Unmap must return the physical frame");

            // بعد فك الربط — الترجمة تُرجع None
            assert!(translate(&mem, pml4, virt).is_none(),
                "Translate after unmap must return None!");
        }
    }
}
