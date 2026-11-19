// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// pmm/src/lib.rs
//
// qet4_pmm — مدير الذاكرة الفيزيائية النقي
// ============================================================
// بدون std / alloc / atomic / static / طباعة.
// كل الحالة في شرائح يمرّرها المستدعي — قابل للاختبار والإثبات.

#![cfg_attr(not(test), no_std)]
#![cfg_attr(test, allow(unused))]

// ── أنواع أساسية ────────────────────────────────────────────────────────────

pub type PhysAddr = u64;
pub const PAGE_SIZE: u64 = 4096;

// ── نوع الخطأ ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PmmError {
    OutOfMemory,
    DoubleFree,
    PageReserved,
    UnalignedAddress,
    OutOfRange,
    InvalidSize,
    NoContiguousRegion,
}

// ── FramePool ─────────────────────────────────────────────────────────────────

/// مدير الذاكرة الفيزيائية القائم على Bitmap
///
/// # الشرائح
/// - `bitmap`   : bit=0 → حرة، bit=1 → مستخدمة
/// - `reserved` : bit=1 → محجوزة دائماً (لا تتغير بالـ alloc/dealloc)
pub struct FramePool<'a> {
    bitmap:     &'a mut [u64],
    reserved:   &'a [u64],
    free_count: usize,
    max_frames: usize,
}

impl<'a> FramePool<'a> {
    // ── البناء ──────────────────────────────────────────────────────────────

    /// إنشاء pool — كل الصفحات مستخدمة ابتداءً ثم تُفتَح بـ mark_range_free
    pub fn new(bitmap: &'a mut [u64], reserved: &'a [u64]) -> Self {
        debug_assert_eq!(bitmap.len(), reserved.len());
        let max_frames = bitmap.len() * 64;
        for w in bitmap.iter_mut() { *w = u64::MAX; }
        FramePool { bitmap, reserved, free_count: 0, max_frames }
    }

    // ── تهيئة النطاقات ───────────────────────────────────────────────────────

    /// تحرير نطاق [phys_start, phys_end) — يتجاهل الصفحات المحجوزة
    pub fn mark_range_free(&mut self, phys_start: u64, phys_end: u64) {
        if phys_end <= phys_start { return; }
        let start_frame = (phys_start / PAGE_SIZE) as usize;
        let end_frame   = (phys_end   / PAGE_SIZE) as usize;
        for frame in start_frame..end_frame.min(self.max_frames) {
            if self.is_reserved(frame) { continue; }
            if self.get_bit(frame) {
                self.clear_bit(frame);
                self.free_count += 1;
            }
        }
    }


    // ── التخصيص ──────────────────────────────────────────────────────────────

    pub fn alloc(&mut self) -> Result<PhysAddr, PmmError> {
        if self.free_count == 0 { return Err(PmmError::OutOfMemory); }
        for (idx, word) in self.bitmap.iter_mut().enumerate() {
            if *word == u64::MAX { continue; }
            let bit   = word.trailing_ones() as usize;
            let frame = idx * 64 + bit;
            if frame >= self.max_frames { break; }
            *word |= 1u64 << bit;
            self.free_count -= 1;
            return Ok((frame as u64) * PAGE_SIZE);
        }
        Err(PmmError::OutOfMemory)
    }

    /// تخصيص إطار واحد يقع دون حد `limit` بايت (حصراً).
    /// P130-fix: يُتجاهل أي إطار ≥ limit — لا يُعاد للـ Pool ولا يسبب Livelock.
    pub fn alloc_below(&mut self, limit: PhysAddr) -> Result<PhysAddr, PmmError> {
        if self.free_count == 0 { return Err(PmmError::OutOfMemory); }
        let limit_frame = (limit / PAGE_SIZE) as usize;
        for (idx, word) in self.bitmap.iter_mut().enumerate() {
            if *word == u64::MAX { continue; }
            let bit   = word.trailing_ones() as usize;
            let frame = idx * 64 + bit;
            if frame >= self.max_frames || frame >= limit_frame {
                // تجاوزنا الحد — كل الإطارات المتبقية ≥ limit
                break;
            }
            *word |= 1u64 << bit;
            self.free_count -= 1;
            return Ok((frame as u64) * PAGE_SIZE);
        }
        Err(PmmError::OutOfMemory)
    }

    /// تخصيص `count` إطار متصلة كلها دون حد `limit` بايت.
    /// P131-fix: نفس منطق alloc_contiguous لكن مع سقف limit_frame.
    pub fn alloc_contiguous_below(&mut self, count: usize, limit: PhysAddr) -> Result<PhysAddr, PmmError> {
        if count == 0 { return Err(PmmError::InvalidSize); }
        if count > self.max_frames { return Err(PmmError::InvalidSize); }
        if self.free_count < count { return Err(PmmError::OutOfMemory); }
        let limit_frame = (limit / PAGE_SIZE) as usize;
        let max = self.max_frames.min(limit_frame);
        let bound = max.saturating_sub(count) + 1;
        'outer: for start in 0..bound {
            for i in 0..count {
                if self.get_bit(start + i) { continue 'outer; }
            }
            for i in 0..count {
                self.set_bit(start + i);
                self.free_count -= 1;
            }
            return Ok((start as u64) * PAGE_SIZE);
        }
        Err(PmmError::NoContiguousRegion)
    }

    pub fn alloc_contiguous(&mut self, count: usize) -> Result<PhysAddr, PmmError> {
        if count == 0 { return Err(PmmError::InvalidSize); }
        if count > self.max_frames { return Err(PmmError::InvalidSize); }
        if self.free_count < count { return Err(PmmError::OutOfMemory); }

        let limit = self.max_frames.saturating_sub(count) + 1;
        'outer: for start in 0..limit {
            for i in 0..count {
                if self.get_bit(start + i) { continue 'outer; }
            }
            for i in 0..count {
                self.set_bit(start + i);
                self.free_count -= 1;
            }
            return Ok((start as u64) * PAGE_SIZE);
        }
        Err(PmmError::NoContiguousRegion)
    }

    // ── التحرير ──────────────────────────────────────────────────────────────

    pub fn dealloc(&mut self, addr: PhysAddr) -> Result<(), PmmError> {
        if addr % PAGE_SIZE != 0        { return Err(PmmError::UnalignedAddress); }
        let frame = (addr / PAGE_SIZE) as usize;
        if frame >= self.max_frames     { return Err(PmmError::OutOfRange); }
        if self.is_reserved(frame)      { return Err(PmmError::PageReserved); }
        if !self.get_bit(frame)         { return Err(PmmError::DoubleFree); }
        self.clear_bit(frame);
        self.free_count += 1;
        Ok(())
    }

    // ── الاستعلام ────────────────────────────────────────────────────────────

    pub fn free_frames(&self)      -> usize { self.free_count }
    pub fn total_frames(&self)     -> usize { self.max_frames }
    pub fn free_mb(&self)          -> u64   { (self.free_count as u64 * PAGE_SIZE) / (1024*1024) }
    pub fn is_frame_free(&self, f: usize) -> bool { f < self.max_frames && !self.get_bit(f) }

    // ── دوال داخلية ──────────────────────────────────────────────────────────

    #[inline] pub fn get_bit(&self, frame: usize) -> bool {
        (self.bitmap[frame / 64] >> (frame % 64)) & 1 == 1
    }
    #[inline] fn set_bit(&mut self, frame: usize) {
        self.bitmap[frame / 64] |= 1u64 << (frame % 64);
    }
    #[inline] fn clear_bit(&mut self, frame: usize) {
        self.bitmap[frame / 64] &= !(1u64 << (frame % 64));
    }
    #[inline] pub fn is_reserved(&self, frame: usize) -> bool {
        if frame / 64 >= self.reserved.len() { return false; }
        (self.reserved[frame / 64] >> (frame % 64)) & 1 == 1
    }
}

// ══════════════════════════════════════════════════════════════════════════════
// اختبارات الوحدة
// ══════════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    // ── مساعد: pool بـ N كلمة (N×64 صفحة) ───────────────────────────────────
    // نستخدم arrays محلية + coerce إلى slices صراحةً

    #[test]
    fn test_initial_all_used() {
        let mut bm = [u64::MAX; 2]; // 128 صفحة
        let     rs = [0u64;     2];
        // new() يُعيد ضبط bm إلى u64::MAX داخلياً
        let pool = FramePool::new(&mut bm[..], &rs[..]);
        assert_eq!(pool.free_frames(), 0);
        assert_eq!(pool.total_frames(), 128);
    }

    #[test]
    fn test_mark_free_and_alloc() {
        let mut bm = [0u64; 2];
        let     rs = [0u64; 2];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        pool.mark_range_free(0, 4 * PAGE_SIZE);
        assert_eq!(pool.free_frames(), 4);

        let addr = pool.alloc().unwrap();
        assert_eq!(addr % PAGE_SIZE, 0);
        assert_eq!(pool.free_frames(), 3);
    }

    #[test]
    fn test_alloc_dealloc_cycle() {
        let mut bm = [0u64; 4];
        let     rs = [0u64; 4];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        pool.mark_range_free(0, 10 * PAGE_SIZE);

        let addr  = pool.alloc().unwrap();
        let after = pool.free_frames();
        pool.dealloc(addr).unwrap();
        assert_eq!(pool.free_frames(), after + 1);

        // first-fit → نفس العنوان
        let addr2 = pool.alloc().unwrap();
        assert_eq!(addr, addr2);
    }

    #[test]
    fn test_double_free_rejected() {
        let mut bm = [0u64; 2];
        let     rs = [0u64; 2];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        pool.mark_range_free(0, PAGE_SIZE);

        let addr = pool.alloc().unwrap();
        pool.dealloc(addr).unwrap();
        assert_eq!(pool.dealloc(addr).unwrap_err(), PmmError::DoubleFree);
    }

    #[test]
    fn test_reserved_page_not_freed() {
        let mut bm = [0u64; 2];
        let     rs = [1u64, 0u64]; // الصفحة 0 محجوزة
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        pool.mark_range_free(0, 2 * PAGE_SIZE);

        // الصفحة 0 محجوزة → تبقى مستخدمة
        assert!(!pool.is_frame_free(0));
        // الصفحة 1 حرة
        assert!( pool.is_frame_free(1));
        assert_eq!(pool.free_frames(), 1);
    }

    #[test]
    fn test_dealloc_reserved_rejected() {
        let mut bm = [0u64; 2];
        let     rs = [1u64, 0u64];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        assert_eq!(pool.dealloc(0).unwrap_err(), PmmError::PageReserved);
    }

    #[test]
    fn test_unaligned_address_rejected() {
        let mut bm = [0u64; 2];
        let     rs = [0u64; 2];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        assert_eq!(pool.dealloc(1).unwrap_err(),    PmmError::UnalignedAddress);
        assert_eq!(pool.dealloc(4095).unwrap_err(), PmmError::UnalignedAddress);
    }

    #[test]
    fn test_out_of_range_rejected() {
        let mut bm = [0u64; 2];  // 128 صفحة
        let     rs = [0u64; 2];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        // صفحة 128 خارج النطاق
        assert_eq!(pool.dealloc(128 * PAGE_SIZE).unwrap_err(), PmmError::OutOfRange);
    }

    #[test]
    fn test_out_of_memory() {
        let mut bm = [0u64; 2];
        let     rs = [0u64; 2];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        // لا نحرر شيئاً
        assert_eq!(pool.alloc().unwrap_err(), PmmError::OutOfMemory);
    }

    #[test]
    fn test_alloc_contiguous_basic() {
        let mut bm = [0u64; 4];
        let     rs = [0u64; 4];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        pool.mark_range_free(0, 16 * PAGE_SIZE);

        let addr = pool.alloc_contiguous(4).unwrap();
        assert_eq!(addr % PAGE_SIZE, 0);
        assert_eq!(pool.free_frames(), 12);
    }

    #[test]
    fn test_alloc_contiguous_fragmented() {
        let mut bm = [0u64; 4];
        let     rs = [0u64; 4];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        // صفحتان متفرقتان: 0 و 2 (بينهما 1 مستخدمة)
        pool.mark_range_free(0,             PAGE_SIZE);
        pool.mark_range_free(2 * PAGE_SIZE, 3 * PAGE_SIZE);

        let err = pool.alloc_contiguous(2).unwrap_err();
        assert!(err == PmmError::NoContiguousRegion || err == PmmError::OutOfMemory);
    }

    #[test]
    fn test_free_count_invariant() {
        let mut bm = [0u64; 4];
        let     rs = [0u64; 4];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        pool.mark_range_free(0, 8 * PAGE_SIZE);
        let initial = pool.free_frames();

        // تخصيص الكل بمصفوفة ثابتة بدل Vec
        let mut addrs = [0u64; 8];
        let mut n = 0usize;
        while let Ok(addr) = pool.alloc() {
            addrs[n] = addr;
            n += 1;
        }
        assert_eq!(pool.free_frames(), 0);

        // تحرير الكل
        for i in 0..n { pool.dealloc(addrs[i]).unwrap(); }
        assert_eq!(pool.free_frames(), initial);
    }

    #[test]
    fn test_invalid_contiguous_size() {
        let mut bm = [0u64; 2];
        let     rs = [0u64; 2];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        assert_eq!(pool.alloc_contiguous(0).unwrap_err(), PmmError::InvalidSize);
        assert_eq!(pool.alloc_contiguous(9999).unwrap_err(), PmmError::InvalidSize);
    }
}

// ══════════════════════════════════════════════════════════════════════════════
// إثباتات Kani الرياضية الخمسة
// ══════════════════════════════════════════════════════════════════════════════

#[cfg(kani)]
mod proofs {
    use super::*;

    const PROOF_FRAMES: usize = 64;
    const PROOF_WORDS:  usize = PROOF_FRAMES / 64; // = 1

    // [1] عداد free_count يطابق دائماً عدد البتات الصفرية في الـ bitmap
    #[kani::proof]
    fn proof_free_count_matches_zero_bits() {
        let mut bm = [0u64; PROOF_WORDS];
        let     rs = [0u64; PROOF_WORDS];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);

        let start: u64 = kani::any();
        let end:   u64 = kani::any();
        kani::assume(start < end);
        kani::assume(end <= PROOF_FRAMES as u64 * PAGE_SIZE);
        kani::assume(start % PAGE_SIZE == 0);
        kani::assume(end   % PAGE_SIZE == 0);

        pool.mark_range_free(start, end);

        let zero_bits: usize = pool.bitmap.iter()
            .map(|w| w.count_zeros() as usize).sum();
        assert_eq!(pool.free_count, zero_bits);
    }

    // [2] التخصيص يُرجع عنواناً محاذياً كان حراً ويصبح مستخدماً
    #[kani::proof]
    fn proof_alloc_returns_aligned_free_frame() {
        let mut bm = [0u64; PROOF_WORDS];
        let     rs = [0u64; PROOF_WORDS];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        pool.mark_range_free(0, PROOF_FRAMES as u64 * PAGE_SIZE);

        let before = pool.free_count;
        match pool.alloc() {
            Ok(addr) => {
                assert_eq!(addr % PAGE_SIZE, 0);
                assert!(addr < PROOF_FRAMES as u64 * PAGE_SIZE);
                let frame = (addr / PAGE_SIZE) as usize;
                assert!(pool.get_bit(frame));
                assert_eq!(pool.free_count, before - 1);
            }
            Err(PmmError::OutOfMemory) => { assert_eq!(before, 0); }
            Err(_) => { kani::assert(false, "unexpected error"); }
        }
    }

    // [3] التحرير لا ينجح إلا لصفحة مخصصة وغير محجوزة
    #[kani::proof]
    fn proof_dealloc_only_succeeds_for_used_non_reserved() {
        let mut bm = [0u64; PROOF_WORDS];
        let     rs = [0u64; PROOF_WORDS];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        pool.mark_range_free(0, (PROOF_FRAMES / 2) as u64 * PAGE_SIZE);

        let addr: u64 = kani::any();
        kani::assume(addr % PAGE_SIZE == 0);
        kani::assume(addr < PROOF_FRAMES as u64 * PAGE_SIZE);

        let frame        = (addr / PAGE_SIZE) as usize;
        let was_used     = pool.get_bit(frame);
        let was_reserved = pool.is_reserved(frame);

        match pool.dealloc(addr) {
            Ok(())                      => { assert!(was_used && !was_reserved); }
            Err(PmmError::DoubleFree)   => { assert!(!was_used); }
            Err(PmmError::PageReserved) => { assert!(was_reserved); }
            Err(_) => {}
        }
    }

    // [4] الصفحات المحجوزة تبقى مستخدمة دائماً
    #[kani::proof]
    fn proof_reserved_pages_stay_used() {
        let mut bm = [0u64; PROOF_WORDS];
        let     rs = [0xFFu64]; // البتات 0..7 محجوزة

        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        pool.mark_range_free(0, PROOF_FRAMES as u64 * PAGE_SIZE);

        for f in 0..8usize {
            assert!(pool.get_bit(f), "reserved page must stay used");
        }
    }

    // [5] التخصيص المتصل يُعيد صفحات كانت حرة فعلاً ويُحدّث العداد
    #[kani::proof]
    fn proof_contiguous_alloc_uses_free_frames() {
        let mut bm = [0u64; PROOF_WORDS];
        let     rs = [0u64; PROOF_WORDS];
        let mut pool = FramePool::new(&mut bm[..], &rs[..]);
        pool.mark_range_free(0, PROOF_FRAMES as u64 * PAGE_SIZE);

        let count: usize = kani::any();
        kani::assume(count > 0 && count <= 4);

        let before = pool.free_count;
        match pool.alloc_contiguous(count) {
            Ok(addr) => {
                assert_eq!(addr % PAGE_SIZE, 0);
                assert!(addr < PROOF_FRAMES as u64 * PAGE_SIZE);
                assert_eq!(pool.free_count, before - count);
                for i in 0..count {
                    assert!(pool.get_bit((addr / PAGE_SIZE) as usize + i));
                }
            }
            Err(_) => {}
        }
    }
}
