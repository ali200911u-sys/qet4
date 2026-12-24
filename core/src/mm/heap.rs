// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

// kernel/mm/heap.rs
//
// مغلّف كومة النواة — يربط qet4_heap بـ GlobalAlloc
// =====================================================
// التصميم:
//   • qet4_heap::HeapAllocator — المخصص النقي (بلا state عام)
//   • qet4_sync::SpinlockIrq    — حماية من التزامن (صفر تبعيات خارجية)
//   • irq_save/restore         — حماية من reentrancy (معالجات المقاطعات)
//   • GlobalAlloc impl         — يُسجَّل كمخصص عام للنواة

use core::alloc::{GlobalAlloc, Layout};
use crate::sync::SpinlockIrq;
use qet4_heap::{HeapAllocator, HeapError};
use super::vmm;

/// ← من layout.rs (مصدر الحقيقة الوحيد)
pub use super::layout::HEAP_START;

/// حجم الكومة الأولي: 1MB (256 صفحة)
/// P54-fix: رُفع من 256KB إلى 1MB لاستيعاب ELFs الكبيرة وbuffers النواة
pub const HEAP_INITIAL_SIZE: usize = 1024 * 1024;

/// حجم كتلة الـ grow عند نفاد الكومة: 512KB لكل grow
/// P54-fix: تُضاف عند أول نفاد حتى MAX_HEAP_SIZE
const HEAP_GROW_SIZE: usize = 512 * 1024;

/// الحد الأقصى الكلي للكومة: 16MB (يمنع استنزاف الذاكرة المادية)
const MAX_HEAP_SIZE: usize = 16 * 1024 * 1024;

// ── المخصص العام ─────────────────────────────────────────────────────────────

/// غلاف آمن — SpinlockIrq + تعطيل المقاطعات ضد reentrancy
pub struct LockedAllocator {
    inner:        SpinlockIrq<HeapAllocator>,
    /// الحجم الكلي الحالي للكومة (أولي + grow blocks مُضافة)
    current_size: core::sync::atomic::AtomicUsize,
    /// P135-fix: قفل توسيع الكومة — يمنع نواتين من الـ Grow في نفس الوقت
    /// يحمي نافذة: قراءة current_size → ربط الصفحات → extend → تحديث current_size
    grow_lock:    SpinlockIrq<()>,
}

impl LockedAllocator {
    pub const fn new() -> Self {
        LockedAllocator {
            inner:        SpinlockIrq::new(HeapAllocator::new()),
            current_size: core::sync::atomic::AtomicUsize::new(HEAP_INITIAL_SIZE),
            grow_lock:    SpinlockIrq::new(()),
        }
    }
}

/// تعطيل المقاطعات (irq_save) لمنع reentrancy من معالجات المقاطعات
unsafe fn interrupts_disable() -> usize { crate::arch::irq_save() }
unsafe fn interrupts_restore(state: usize) { crate::arch::irq_restore(state); }

unsafe impl GlobalAlloc for LockedAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let were_enabled = interrupts_disable();
        let result = self.inner.lock()
            .alloc(layout.size(), layout.align())
            .unwrap_or(core::ptr::null_mut());

        // P54-fix: grow عند نفاد الكومة — نحجز صفحات PMM جديدة ونُضيفها
        // P135-fix: حيازة grow_lock قبل أي عمل توسيع — يمنع نواتين من تنفيذ
        //   grow_base = HEAP_START + cur في نفس اللحظة وإدراج نفس النطاق مرتين
        //   (Free-List Double Insertion → Aliasing Bug → Heap Corruption).
        // P136-fix: Rollback Loop — فك ربط الصفحات 0..i وإعادة إطاراتها عند أي فشل جزئي
        //   بدونه: الصفحات المربوطة تبقى معلّقة ولا يمكن إعادة استخدامها → Heap Growth Stall.
        let result = if result.is_null() {
            // حِيازة grow_lock — تضمن أن نواة واحدة فقط تُوسِّع الكومة في كل لحظة
            let _grow_guard = self.grow_lock.lock();

            // Double-Checked: أعد الفحص بعد حيازة القفل — نواة أخرى ربما أضافت ذاكرة كافية
            let retry = self.inner.lock()
                .alloc(layout.size(), layout.align())
                .unwrap_or(core::ptr::null_mut());
            if !retry.is_null() {
                interrupts_restore(were_enabled);
                return retry;
            }

            let cur = self.current_size.load(core::sync::atomic::Ordering::Relaxed);
            if cur < MAX_HEAP_SIZE {
                let grow_base = HEAP_START as usize + cur;
                // P187-fix: نحسب الحجم المطلوب ونختار الأكبر من HEAP_GROW_SIZE أو حجم الطلب.
                // الخلل: grow_size = HEAP_GROW_SIZE ثابت (512KB)، فإذا طلب المُخصّص 1MB
                // يفشل التخصيص بعد الـ grow لأن الكتلة الجديدة أصغر من الطلب → alloc_error_handler → Panic.
                // الحل: grow بما يكفي لتلبية الطلب الحالي على الأقل.
                let needed = layout.size().next_power_of_two().max(HEAP_GROW_SIZE);
                let grow_size = needed.min(MAX_HEAP_SIZE - cur);
                let pages = grow_size / vmm::PAGE_SIZE;
                let mut grow_ok = true;
                let mut mapped = 0usize; // عدد الصفحات المربوطة بنجاح حتى الآن

                for i in 0..pages {
                    let virt = (grow_base + i * vmm::PAGE_SIZE) as u64;
                    match super::alloc_frame() {
                        Some(phys) => {
                            if vmm::map_page(virt, phys, vmm::PTE_WRITABLE).is_err() {
                                // فشل الربط — حرّر الإطار الحالي
                                super::dealloc_frame(phys);
                                grow_ok = false;
                                break;
                            }
                            mapped += 1;
                        }
                        None => { grow_ok = false; break; }
                    }
                }

                if grow_ok {
                    self.current_size.fetch_add(grow_size, core::sync::atomic::Ordering::Relaxed);
                    // P212-fix: دمج extend+alloc تحت نفس القفل ذرياً لمنع Lost-Wakeup Race.
                    // الخلل السابق: قفلان منفصلان (extend ثم alloc) تتيحان لنواة أخرى سرقة
                    // الذاكرة المضافة بين إغلاق قفل extend وفتح قفل alloc → alloc تعود NULL
                    // → alloc_error_handler → Kernel Halt رغم توفر الذاكرة.
                    // الحل: حيازة القفل مرة واحدة وإجراء العمليتين ذرياً.
                    let mut inner_guard = self.inner.lock();
                    let _ = inner_guard.extend(grow_base, grow_size);
                    inner_guard.alloc(layout.size(), layout.align())
                        .unwrap_or(core::ptr::null_mut())
                } else {
                    // P136-fix: Rollback — فك ربط الصفحات 0..mapped وإعادة إطاراتها
                    // يمنع: (أ) تسريب الإطارات الفيزيائية، (ب) انسداد الـ Grow في المرة القادمة
                    // (بدونه: map_page في الدورة التالية تفشل بـ "already mapped")
                    for j in 0..mapped {
                        let v = (grow_base + j * vmm::PAGE_SIZE) as u64;
                        // استرداد الإطار الفيزيائي من جدول الصفحات قبل الـ unmap
                        if let Some(phys) = vmm::virt_to_phys(vmm::current_root(), v) {
                            vmm::unmap_page(v);
                            super::dealloc_frame(phys);
                        }
                    }
                    core::ptr::null_mut()
                }
            } else {
                core::ptr::null_mut()
            }
        } else {
            result
        };

        interrupts_restore(were_enabled);
        result
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let were_enabled = interrupts_disable();
        let result = self.inner.lock().dealloc(ptr, layout.size());
        interrupts_restore(were_enabled);
        // أخطاء حقيقية في الكرنل — يجب التحقيق فيها
        if let Err(e) = result {
            match e {
                HeapError::CorruptHeader => {
                    crate::serial_log!(
                        "[heap] BUG: dealloc({:#x}) — ترويسة تالفة (heap corruption)\n",
                        ptr as usize
                    );
                }
                HeapError::NotInitialized => {
                    crate::serial_log!(
                        "[heap] BUG: dealloc قبل init — الكومة لم تُهيَّأ\n"
                    );
                }
                _ => {}
            }
        }
    }
}

#[global_allocator]
static ALLOCATOR: LockedAllocator = LockedAllocator::new();

// ── تهيئة الكومة ─────────────────────────────────────────────────────────────

/// تهيئة الكومة: حجز إطارات فيزيائية + ربطها افتراضياً + تهيئة المخصص
///
/// # التصميم
/// يعمل مع VMM لحجز صفحات 4KB ويُهيِّئ HeapAllocator النقي فوقها.
pub unsafe fn init_heap() -> Result<(), &'static str> {
    let pages = HEAP_INITIAL_SIZE / vmm::PAGE_SIZE;

    for i in 0..pages {
        let virt = HEAP_START + (i * vmm::PAGE_SIZE) as u64;
        let phys = super::alloc_frame().ok_or("Heap: out of physical memory")?;
        vmm::map_page(virt, phys, vmm::PTE_WRITABLE)?;
    }

    ALLOCATOR.inner.lock()
        .init(HEAP_START as usize, HEAP_INITIAL_SIZE)
        .map_err(|e| match e {
            HeapError::InvalidSize => "Heap: حجم غير صالح",
            _                      => "Heap: خطأ في التهيئة",
        })
}
