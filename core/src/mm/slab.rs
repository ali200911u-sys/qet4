// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.


/// # Req #33: Kernel SLUB / Slab Object Allocator
///
/// كاشات كائنات متخصصة لهياكل النواة المتكررة:
/// - `TaskCache`:    كائنات Task (512B)
/// - `IpcMsgCache`:  رسائل IPC (128B)
/// - `CapNodeCache`: عقد صلاحيات CDT (64B)
/// - `VmaCache`:     مناطق الذاكرة VmaRegion (64B)
///
/// التخصيص في O(1) بلا قفل عام — قائمة حرة مترابطة بسيطة.
/// المرجع: Bonwick Slab Allocator & Linux SLUB mm/slub.c

use crate::sync::SpinlockIrq;

// ── هيكل خانة حرة ───────────────────────────────────────────────────────────

/// عقدة في القائمة الحرة — تُخزَّن داخل الكائن المحرر نفسه
#[repr(C)]
struct FreeSlot {
    next: *mut FreeSlot,
}

// ── كاش كائنات ──────────────────────────────────────────────────────────────

/// كاش كائنات ذات حجم ثابت
pub struct SlabCache {
    /// حجم الكائن الواحد بالبايت
    object_size: usize,
    /// رأس القائمة الحرة
    freelist: *mut FreeSlot,
    /// عدد الكائنات المتاحة حالياً
    free_count: usize,
}

unsafe impl Send for SlabCache {}
unsafe impl Sync for SlabCache {}

impl SlabCache {
    pub const fn new(object_size: usize) -> Self {
        SlabCache {
            object_size,
            freelist: core::ptr::null_mut(),
            free_count: 0,
        }
    }

    /// توسيع الكاش بصفحة 4KB جديدة من PMM
    unsafe fn grow(&mut self) {
        // تخصيص صفحة 4KB من PMM الخطي (أو Buddy إن كان جاهزاً)
        let page_paddr = match crate::mm::buddy::buddy_alloc_page()
            .or_else(|| crate::mm::alloc_frame()) {
            Some(p) => p,
            None => {
                serial_log!("[slab] grow: OOM — no free pages\n");
                return;
            }
        };

        // بناء القائمة الحرة داخل الصفحة
        // Req #87 Fix: استخدام DPM بدل cast فيزيائي مباشر → آمن لكامل نطاق 512GB
        let page_ptr = crate::mm::phys_to_virt_ptr(page_paddr);
        let obj_size = self.object_size;
        let count    = 4096 / obj_size;

        // تصفير الصفحة
        core::ptr::write_bytes(page_ptr, 0, 4096);

        // ربط الخانات
        for i in 0..count {
            let slot = page_ptr.add(i * obj_size) as *mut FreeSlot;
            (*slot).next = if i + 1 < count {
                page_ptr.add((i + 1) * obj_size) as *mut FreeSlot
            } else {
                self.freelist // ربط ذيل القائمة بالقائمة السابقة
            };
        }

        self.freelist   = page_ptr as *mut FreeSlot;
        self.free_count += count;
    }

    /// تخصيص كائن — O(1)
    pub unsafe fn allocate(&mut self) -> Option<*mut u8> {
        if self.freelist.is_null() {
            self.grow();
        }

        if self.freelist.is_null() {
            None
        } else {
            let slot = self.freelist;
            self.freelist = (*slot).next;
            self.free_count -= 1;
            // تصفير الكائن قبل التسليم
            core::ptr::write_bytes(slot as *mut u8, 0, self.object_size);
            Some(slot as *mut u8)
        }
    }

    /// تحرير كائن — O(1)
    /// [3] double-free guard: فحص إن كان ptr موجود مسبقاً في القائمة الحرة
    pub unsafe fn deallocate(&mut self, ptr: *mut u8) {
        if ptr.is_null() { return; }
        // [3] حماية من double-free — مسح القائمة الحرة بحثاً عن ptr
        let mut cur = self.freelist;
        while !cur.is_null() {
            if cur as *mut u8 == ptr {
                serial_log!("[slab] BUG: double-free @ {:p}\n", ptr);
                return;
            }
            cur = (*cur).next;
        }
        let slot = ptr as *mut FreeSlot;
        (*slot).next  = self.freelist;
        self.freelist = slot;
        self.free_count += 1;
    }
}

// ── الكاشات العالمية ─────────────────────────────────────────────────────────

pub const CAP_NODE_OBJ_SIZE: usize = 64;

pub static CAP_NODE_CACHE: SpinlockIrq<SlabCache> = SpinlockIrq::new(SlabCache::new(CAP_NODE_OBJ_SIZE));

// ── واجهة التهيئة ────────────────────────────────────────────────────────────

/// تهيئة كاشات الـ Slab — تُستدعى بعد تهيئة PMM
pub fn init_slab_caches() {
    serial_log!("[slab] caches initialized (cap={}B)\n", CAP_NODE_OBJ_SIZE);
}

// ── واجهة عامة مبسطة ────────────────────────────────────────────────────────

/// تخصيص عقدة صلاحية من الكاش
pub fn alloc_cap_node() -> Option<*mut u8> {
    unsafe { CAP_NODE_CACHE.lock().allocate() }
}

/// تحرير عقدة صلاحية
pub fn free_cap_node(ptr: *mut u8) {
    unsafe { CAP_NODE_CACHE.lock().deallocate(ptr) }
}
