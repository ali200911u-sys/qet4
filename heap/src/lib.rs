// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// heap/src/lib.rs
//
// qet4_heap — مخصص كومة نقي (Pure Linked-List Allocator)
// ========================================================
//
// المبادئ:
//   • لا متغيرات عامة — الحالة كلها في HeapAllocator
//   • لا أقفال تزامن — يُدار من الخارج (النواة تُضيف Mutex)
//   • لا طباعة — يُرجع أخطاء صريحة HeapError
//   • no_std — يعمل في الكرنل وعلى الـ host للاختبارات
//
// هيكل الكتلة المخصصة:
//   ┌──────────────────────────────────────┐
//   │ BlockHeader (ترويسة) — قبل البيانات │
//   │  size:   usize  ← حجم الكتلة الكامل │
//   │  magic:  u32    ← صمام تلف الذاكرة  │
//   │  pad:    u32    ← إزاحة حشو المحاذاة│
//   ├──────────────────────────────────────┤
//   │  [padding bytes]  ← حشو المحاذاة    │
//   ├──────────────────────────────────────┤
//   │  [user data]                         │
//   └──────────────────────────────────────┘
//
// الإزاحة المحفوظة في pad تسمح باسترجاع كامل المساحة عند التحرير.

#![no_std]

// ── ثوابت ────────────────────────────────────────────────────────────────────

/// صمام أمان اكتشاف تلف الذاكرة
const MAGIC: u32 = 0x4845_4150; // "HEAP"

/// الحجم الأدنى لكتلة حرة (يكفي لعقدة FreeNode)
pub const MIN_BLOCK: usize = core::mem::size_of::<FreeNode>();

// ── أخطاء المخصص ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeapError {
    /// الكومة ممتلئة — لا توجد كتلة بالحجم المطلوب
    OutOfMemory,
    /// طلب تخصيص بحجم صفر أو أكبر من السعة
    InvalidSize,
    /// المحاذاة المطلوبة ليست من قوى العدد 2
    InvalidAlignment,
    /// الترويسة تالفة — magic لا يطابق MAGIC
    CorruptHeader,
    /// الـ heap لم يُهيَّأ بعد
    NotInitialized,
}

// ── هياكل البيانات ────────────────────────────────────────────────────────────

/// ترويسة الكتلة المخصصة — تُخزَّن مباشرة قبل المؤشر المُرجَع للمستخدم
#[repr(C)]
struct BlockHeader {
    size:  usize,  // حجم الكتلة الكامل (header + padding + data)
    magic: u32,    // صمام الأمان = MAGIC
    pad:   u32,    // إزاحة الحشو قبل البيانات (لاسترجاعها عند التحرير)
}

/// عقدة في قائمة الكتل الحرة (مرتبة تصاعدياً بالعنوان)
#[repr(C)]
struct FreeNode {
    size: usize,          // حجم الكتلة الكامل
    next: *mut FreeNode,  // الكتلة التالية في القائمة (null = آخر)
}

const HEADER_SIZE: usize = core::mem::size_of::<BlockHeader>();

// ── المخصص الرئيسي ────────────────────────────────────────────────────────────

/// مخصص الكومة النقي — بدون static أو mutex داخلي
pub struct HeapAllocator {
    base:       usize,       // بداية الذاكرة
    size:       usize,       // الحجم الكلي
    head:       *mut FreeNode,
    initialized: bool,
}

// آمن للإرسال — القفل يُدار من الخارج (kernel Mutex)
unsafe impl Send for HeapAllocator {}

impl HeapAllocator {
    pub const fn new() -> Self {
        HeapAllocator {
            base: 0,
            size: 0,
            head: core::ptr::null_mut(),
            initialized: false,
        }
    }

    /// تهيئة المخصص فوق شريحة ذاكرة خام
    ///
    /// # Safety
    /// - يجب أن تكون [base, base+size) ذاكرة صالحة وغير مستخدمة
    /// - `size` يجب أن يكون ≥ MIN_BLOCK
    pub unsafe fn init(&mut self, base: usize, size: usize) -> Result<(), HeapError> {
        if size < MIN_BLOCK { return Err(HeapError::InvalidSize); }

        self.base        = base;
        self.size        = size;
        self.initialized = true;

        // أضف كتلة حرة واحدة كبيرة تغطي كل الـ heap
        let node = base as *mut FreeNode;
        (*node).size = size;
        (*node).next = core::ptr::null_mut();
        self.head = node;

        Ok(())
    }

    /// P54-fix: توسيع الكومة بإضافة منطقة ذاكرة جديدة كـ free block.
    ///
    /// # Safety
    /// - [new_base, new_base + new_size) يجب أن تكون ذاكرة صالحة ومُعيَّنة
    /// - يجب أن تكون المنطقة مُرتبة عنوانياً بعد المنطقة الأصلية (grow من الأعلى فقط)
    /// - new_size يجب أن يكون ≥ MIN_BLOCK
    pub unsafe fn extend(&mut self, new_base: usize, new_size: usize) -> Result<(), HeapError> {
        if !self.initialized { return Err(HeapError::NotInitialized); }
        // نضيف كتلة حرة عبر insert_free — تتكامل مع الكومة ودمج الجيران تلقائياً
        self.size = self.size.saturating_add(new_size);
        self.insert_free(new_base, new_base + new_size)
    }

    // ── الإحصائيات ───────────────────────────────────────────────────────────

    /// إجمالي الكتل الحرة (بالبايت)
    pub fn free_bytes(&self) -> usize {
        let mut total = 0usize;
        let mut cur   = self.head;
        while !cur.is_null() {
            unsafe { total = total.saturating_add((*cur).size); cur = (*cur).next; }
        }
        total
    }

    // ── التخصيص ──────────────────────────────────────────────────────────────

    /// تخصيص كتلة بحجم `size` ومحاذاة `align`
    ///
    /// يحفظ إزاحة الحشو في الترويسة لاسترجاعها عند التحرير بدون تسريب.
    pub fn alloc(&mut self, size: usize, align: usize) -> Result<*mut u8, HeapError> {
        if !self.initialized { return Err(HeapError::NotInitialized); }
        if size == 0 || size > self.size { return Err(HeapError::InvalidSize); }
        if align == 0 || !align.is_power_of_two() { return Err(HeapError::InvalidAlignment); }

        // المساحة الكلية المطلوبة: header + حشو محتمل + data
        // نضيف align-1 كحد أقصى للحشو
        let needed = HEADER_SIZE
            .checked_add(align.saturating_sub(1))
            .and_then(|x| x.checked_add(size))
            .ok_or(HeapError::InvalidSize)?;

        let mut prev: *mut FreeNode = core::ptr::null_mut();
        let mut cur  = self.head;

        while !cur.is_null() {
            let block_size = unsafe { (*cur).size };

            if block_size >= needed.max(MIN_BLOCK) {
                // وجدنا كتلة مناسبة — احسب الحشو الفعلي
                let data_start_raw = (cur as usize).checked_add(HEADER_SIZE)
                    .ok_or(HeapError::InvalidSize)?;
                let data_start = align_up(data_start_raw, align);
                let pad = data_start - data_start_raw; // ← الحشو الفعلي

                let total_needed = HEADER_SIZE + pad + size;
                // ← تقريب لمضاعفات محاذاة FreeNode (8 بايت)
                // يضمن أن new_node_addr دائماً محاذٍ لـ usize
                let total_needed = align_up(total_needed, core::mem::align_of::<FreeNode>());

                if block_size < total_needed {
                    // هذه الكتلة لا تكفي بعد احتساب الحشو الدقيق
                    prev = cur;
                    cur  = unsafe { (*cur).next };
                    continue;
                }

                // احسب الباقي بعد التخصيص
                let remainder = block_size - total_needed;

                // هل يمكن تقسيم الكتلة؟
                if remainder >= MIN_BLOCK {
                    // أنشئ كتلة حرة جديدة من الباقي
                    let new_node_addr = (cur as usize)
                        .checked_add(total_needed)
                        .ok_or(HeapError::InvalidSize)?;
                    let new_node = new_node_addr as *mut FreeNode;
                    unsafe {
                        (*new_node).size = remainder;
                        (*new_node).next = (*cur).next;
                    }
                    // حدّث القائمة
                    unsafe { self.link_remove(prev, cur, new_node); }
                } else {
                    // استخدم الكتلة كلها
                    unsafe { self.link_remove(prev, cur, (*cur).next); }
                }

                // اكتب الترويسة
                let header_addr = data_start - HEADER_SIZE;
                let header = header_addr as *mut BlockHeader;
                unsafe {
                    (*header).size  = total_needed + if remainder < MIN_BLOCK { remainder } else { 0 };
                    (*header).magic = MAGIC;
                    (*header).pad   = pad as u32;
                }

                return Ok(data_start as *mut u8);
            }

            prev = cur;
            cur  = unsafe { (*cur).next };
        }

        Err(HeapError::OutOfMemory)
    }

    /// تحرير كتلة بمحاذاة `align`
    ///
    /// يقرأ الحشو من الترويسة لاسترجاع بداية الكتلة الحقيقية.
    pub fn dealloc(&mut self, ptr: *mut u8, _size: usize) -> Result<(), HeapError> {
        if !self.initialized  { return Err(HeapError::NotInitialized); }
        if ptr.is_null()      { return Err(HeapError::InvalidSize); }

        let data_addr   = ptr as usize;
        let header_addr = data_addr - HEADER_SIZE;
        let header = header_addr as *mut BlockHeader;

        // فحص صمام الأمان
        let magic = unsafe { (*header).magic };
        if magic != MAGIC { return Err(HeapError::CorruptHeader); }

        // حجم الكتلة واسترجاع بداية الكتلة الأصلية قبل الحشو
        let block_size = unsafe { (*header).size };
        let pad        = unsafe { (*header).pad as usize };
        let block_start = header_addr - pad; // ← بداية الكتلة الحقيقية!

        // أبطل الترويسة لمنع double-free
        unsafe { (*header).magic = 0; }

        // أعد إدراج الكتلة في القائمة المرتبة بالعنوان
        self.insert_free(block_start, block_start + block_size)
    }

    // ── الدمج ثنائي الاتجاه ──────────────────────────────────────────────────

    /// إدراج كتلة حرة في القائمة مع دمج الجيران
    fn insert_free(&mut self, start: usize, end: usize) -> Result<(), HeapError> {
        if end <= start || end - start < MIN_BLOCK {
            return Err(HeapError::InvalidSize);
        }

        let mut prev: *mut FreeNode = core::ptr::null_mut();
        let mut cur  = self.head;

        // ابحث عن الموضع الصحيح (مرتب تصاعدياً بالعنوان)
        while !cur.is_null() {
            if cur as usize >= start { break; }
            prev = cur;
            cur  = unsafe { (*cur).next };
        }

        // ← الآن: prev < new_block < cur
        // فحص الدمج مع الجار الأيمن (cur)
        let merge_right = !cur.is_null() && (cur as usize == end);
        // فحص الدمج مع الجار الأيسر (prev)
        let prev_end = if !prev.is_null() {
            unsafe { prev as usize + (*prev).size }
        } else { 0 };
        let merge_left = !prev.is_null() && prev_end == start;

        match (merge_left, merge_right) {
            (true, true) => {
                // دمج الثلاثة: prev + new + cur
                let new_size = unsafe {
                    (*prev).size
                        .saturating_add(end - start)
                        .saturating_add((*cur).size)
                };
                unsafe {
                    (*prev).size = new_size;
                    (*prev).next = (*cur).next;
                }
            }
            (true, false) => {
                // دمج مع الأيسر فقط
                let add = end - start;
                unsafe { (*prev).size = (*prev).size.saturating_add(add); }
            }
            (false, true) => {
                // دمج مع الأيمن فقط — الكتلة الجديدة تمتص cur
                let new_size = (end - start).saturating_add(unsafe { (*cur).size });
                let new_node = start as *mut FreeNode;
                unsafe {
                    (*new_node).size = new_size;
                    (*new_node).next = (*cur).next;
                    self.link_update_prev(prev, new_node);
                }
            }
            (false, false) => {
                // لا دمج — أدرج كعقدة جديدة
                let new_node = start as *mut FreeNode;
                unsafe {
                    (*new_node).size = end - start;
                    (*new_node).next = cur;
                    self.link_update_prev(prev, new_node);
                }
            }
        }

        Ok(())
    }

    // ── مساعدات القائمة ──────────────────────────────────────────────────────

    unsafe fn link_remove(&mut self, prev: *mut FreeNode, _cur: *mut FreeNode, next: *mut FreeNode) {
        if prev.is_null() {
            self.head = next;
        } else {
            (*prev).next = next;
        }
    }

    unsafe fn link_update_prev(&mut self, prev: *mut FreeNode, node: *mut FreeNode) {
        if prev.is_null() {
            self.head = node;
        } else {
            (*prev).next = node;
        }
    }
}

// ── المحاذاة ─────────────────────────────────────────────────────────────────

#[inline]
fn align_up(addr: usize, align: usize) -> usize {
    (addr + align - 1) & !(align - 1)
}

// ── اختبارات الوحدة ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    // ← Vec و vec! متاحان فقط في بيئة الـ host (std)
    extern crate std;
    use std::vec::Vec;
    use std::vec;

    const HEAP_SIZE: usize = 64 * 1024; // 64KB

    fn make_heap() -> (HeapAllocator, Vec<u8>) {
        let mut buf = vec![0u8; HEAP_SIZE];
        let base = buf.as_mut_ptr() as usize;
        let mut h = HeapAllocator::new();
        unsafe { h.init(base, HEAP_SIZE).unwrap(); }
        (h, buf)
    }

    #[test]
    fn test_basic_alloc_dealloc() {
        let (mut h, _buf) = make_heap();
        let free_before = h.free_bytes();
        let ptr = h.alloc(64, 8).unwrap();
        assert!(!ptr.is_null());
        assert!(h.free_bytes() < free_before);
        h.dealloc(ptr, 64).unwrap();
        assert_eq!(h.free_bytes(), free_before, "Padding leak detected!");
    }

    #[test]
    fn test_alignment_8() {
        let (mut h, _buf) = make_heap();
        let ptr = h.alloc(16, 8).unwrap();
        assert_eq!(ptr as usize % 8, 0);
        h.dealloc(ptr, 16).unwrap();
    }

    #[test]
    fn test_alignment_16() {
        let (mut h, _buf) = make_heap();
        let ptr = h.alloc(32, 16).unwrap();
        assert_eq!(ptr as usize % 16, 0);
        h.dealloc(ptr, 32).unwrap();
    }

    #[test]
    fn test_alignment_64() {
        let (mut h, _buf) = make_heap();
        let ptr = h.alloc(64, 64).unwrap();
        assert_eq!(ptr as usize % 64, 0);
        h.dealloc(ptr, 64).unwrap();
    }

    #[test]
    fn test_alignment_4096() {
        let (mut h, _buf) = make_heap();
        let ptr = h.alloc(128, 4096).unwrap();
        assert_eq!(ptr as usize % 4096, 0);
        h.dealloc(ptr, 128).unwrap();
    }

    #[test]
    fn test_padding_leak_zero() {
        // صمام تسريب الحشو — الذاكرة الحرة يجب أن تعود كاملة
        let (mut h, _buf) = make_heap();
        let free_before = h.free_bytes();
        for align in [8usize, 16, 64, 256] {
            let ptr = h.alloc(100, align).unwrap();
            assert_eq!(ptr as usize % align, 0);
            h.dealloc(ptr, 100).unwrap();
            assert_eq!(h.free_bytes(), free_before,
                "Padding leak at align={}: {} != {}", align, h.free_bytes(), free_before);
        }
    }

    #[test]
    fn test_multiple_allocs_different_sizes() {
        let (mut h, _buf) = make_heap();
        let p1 = h.alloc(16,  8).unwrap();
        let p2 = h.alloc(128, 16).unwrap();
        let p3 = h.alloc(512, 64).unwrap();
        assert!(!p1.is_null()); assert!(!p2.is_null()); assert!(!p3.is_null());
        h.dealloc(p2, 128).unwrap();
        h.dealloc(p1, 16).unwrap();
        h.dealloc(p3, 512).unwrap();
    }

    #[test]
    fn test_coalescing_no_fragmentation() {
        let (mut h, _buf) = make_heap();
        let free_start = h.free_bytes();
        // تخصيص وتحرير متكرر
        for _ in 0..50 {
            let p1 = h.alloc(100, 8).unwrap();
            let p2 = h.alloc(200, 16).unwrap();
            let p3 = h.alloc(300, 8).unwrap();
            h.dealloc(p1, 100).unwrap();
            h.dealloc(p2, 200).unwrap();
            h.dealloc(p3, 300).unwrap();
        }
        // بعد الدمج، الكومة يجب أن تعود لحجمها الأولي
        assert_eq!(h.free_bytes(), free_start,
            "Fragmentation detected: {} != {}", h.free_bytes(), free_start);
    }

    #[test]
    fn test_out_of_memory() {
        let (mut h, _buf) = make_heap();
        let err = h.alloc(HEAP_SIZE * 2, 8);
        assert_eq!(err, Err(HeapError::InvalidSize));
    }

    #[test]
    fn test_invalid_alignment_not_pow2() {
        let (mut h, _buf) = make_heap();
        assert_eq!(h.alloc(16, 3), Err(HeapError::InvalidAlignment));
        assert_eq!(h.alloc(16, 7), Err(HeapError::InvalidAlignment));
        assert_eq!(h.alloc(16, 0), Err(HeapError::InvalidAlignment));
    }

    #[test]
    fn test_zero_size() {
        let (mut h, _buf) = make_heap();
        assert_eq!(h.alloc(0, 8), Err(HeapError::InvalidSize));
    }

    #[test]
    fn test_corrupt_header_detected() {
        let (mut h, _buf) = make_heap();
        let ptr = h.alloc(64, 8).unwrap();
        // تلف الترويسة عمداً
        unsafe {
            let header = (ptr as usize - HEADER_SIZE) as *mut BlockHeader;
            (*header).magic = 0xDEAD_BEEF;
        }
        assert_eq!(h.dealloc(ptr, 64), Err(HeapError::CorruptHeader));
    }

    #[test]
    fn test_driver_simulation() {
        // محاكاة عمل driver: تخصيصات متتالية بأحجام مختلفة
        let (mut h, _buf) = make_heap();
        let free_before = h.free_bytes();
        let mut ptrs = [(core::ptr::null_mut::<u8>(), 0usize); 10];
        let sizes = [32, 64, 128, 256, 512, 128, 64, 32, 256, 64];
        for (i, &sz) in sizes.iter().enumerate() {
            ptrs[i] = (h.alloc(sz, 16).unwrap(), sz);
        }
        for (ptr, sz) in ptrs.iter() {
            h.dealloc(*ptr, *sz).unwrap();
        }
        assert_eq!(h.free_bytes(), free_before, "Driver simulation: memory not fully recovered");
    }
}

// ── إثباتات Kani الرياضية ─────────────────────────────────────────────────────

#[cfg(kani)]
mod proofs {
    use super::*;

    const PROOF_HEAP_SIZE: usize = 512; // حجم رمزي مضبوط لسرعة التحقق ومنع نفاد الذاكرة

    unsafe fn make_proof_heap(buf: *mut u8) -> HeapAllocator {
        let mut h = HeapAllocator::new();
        h.init(buf as usize, PROOF_HEAP_SIZE).unwrap();
        h
    }

    /// [1] إثبات عدم التداخل: كتلتان مخصصتان لا تتقاطعان أبداً
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_no_overlap() {
        let mut buf = [0u8; PROOF_HEAP_SIZE];
        let mut h = unsafe { make_proof_heap(buf.as_mut_ptr()) };

        let size1: usize = kani::any();
        let size2: usize = kani::any();
        kani::assume(size1 >= 8 && size1 <= 48);
        kani::assume(size2 >= 8 && size2 <= 48);

        if let (Ok(p1), Ok(p2)) = (h.alloc(size1, 8), h.alloc(size2, 8)) {
            let s1 = p1 as usize; let e1 = s1 + size1;
            let s2 = p2 as usize; let e2 = s2 + size2;
            // لا يوجد تداخل
            assert!(e1 <= s2 || e2 <= s1, "Overlap detected!");
        }
    }

    /// [2] إثبات صيانة المحاذاة: المؤشر المُرجَع يلبي المحاذاة دائماً
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_alignment_maintained() {
        let mut buf = [0u8; PROOF_HEAP_SIZE];
        let mut h = unsafe { make_proof_heap(buf.as_mut_ptr()) };

        let size:  usize = kani::any();
        let align: usize = kani::any();
        kani::assume(size  >= 1 && size  <= 64);
        kani::assume(align == 1 || align == 2 || align == 4 || align == 8
                  || align == 16 || align == 32 || align == 64);

        if let Ok(ptr) = h.alloc(size, align) {
            assert!(ptr as usize % align == 0, "Alignment violated!");
        }
    }

    /// [3] إثبات بقاء الذاكرة: free + used = heap_size دائماً
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_memory_conservation() {
        let mut buf = [0u8; PROOF_HEAP_SIZE];
        let mut h = unsafe { make_proof_heap(buf.as_mut_ptr()) };

        let free_before = h.free_bytes();
        kani::assume(free_before <= PROOF_HEAP_SIZE);

        let size: usize = kani::any();
        kani::assume(size >= 8 && size <= 32);

        if let Ok(ptr) = h.alloc(size, 8) {
            let free_after = h.free_bytes();
            // الذاكرة الحرة تنقص (أو تبقى نفسها إذا استُخدمت كتلة بالكامل)
            assert!(free_after <= free_before);

            // بعد التحرير: الذاكرة تعود
            h.dealloc(ptr, size).unwrap();
            assert_eq!(h.free_bytes(), free_before, "Memory not conserved after dealloc!");
        }
    }

    /// [4] إثبات كمال الدمج: كتلتان متجاورتان تُنتجان كتلة واحدة
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_coalescing_complete() {
        let mut buf = [0u8; PROOF_HEAP_SIZE];
        let mut h = unsafe { make_proof_heap(buf.as_mut_ptr()) };

        let size: usize = kani::any();
        kani::assume(size >= MIN_BLOCK && size <= 48);

        let free_start = h.free_bytes();

        if let (Ok(p1), Ok(p2)) = (h.alloc(size, 8), h.alloc(size, 8)) {
            // تحرير بالترتيب — يجب أن يدمج الجيران
            h.dealloc(p1, size).unwrap();
            h.dealloc(p2, size).unwrap();
            // بعد الدمج، الكومة يجب أن تعود لحجمها الأصلي
            assert_eq!(h.free_bytes(), free_start,
                "Coalescing incomplete: fragmentation remains");
        }
    }

    /// [5] إثبات صمام التسريب: الحشو يُسترجع دائماً
    #[kani::proof]
    #[kani::unwind(3)]
    pub fn proof_no_padding_leak() {
        let mut buf = [0u8; PROOF_HEAP_SIZE];
        let mut h = unsafe { make_proof_heap(buf.as_mut_ptr()) };

        let free_before = h.free_bytes();

        let size: usize = kani::any();
        kani::assume(size >= 8 && size <= 32);

        // اختبر محاذاة قاسية تسبب حشواً
        if let Ok(ptr) = h.alloc(size, 64) {
            assert_eq!(ptr as usize % 64, 0);
            h.dealloc(ptr, size).unwrap();
            assert_eq!(h.free_bytes(), free_before, "Padding leak detected by Kani!");
        }
    }
}
