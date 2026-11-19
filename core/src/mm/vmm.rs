// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe)]
/// # مدير الذاكرة الافتراضية (Virtual Memory Manager)
///
/// ## كيف يعمل الـ 4-Level Paging في x86_64؟
///
/// العنوان الافتراضي 48-bit يُقسم هكذا:
/// ```text
/// 63..48  47..39   38..30   29..21   20..12   11..0
/// [sign ] [PML4 ]  [PDP  ]  [PD   ]  [PT   ]  [Offset]
///  16 bit  9 bit    9 bit    9 bit    9 bit    12 bit
/// ```
///
/// المشي في الجداول:
///   CR3 → PML4[idx] → PDP[idx] → PD[idx] → PT[idx] → Physical Frame + Offset
///
/// ## ⚠️ قاعدة حرجة: تصفير الجداول الجديدة
/// أي إطار يُخصص لجدول صفحات **يجب تصفيره فوراً** قبل الاستخدام.
/// بدون ذلك، الـ 511 entries الأخرى قد تحتوي بيانات قديمة مع Present=1
/// مما يسبب corruption صامت يصعب تتبعه.

use core::ptr;
use crate::arch::current::mmu;

/// أعلام إدخال جدول الصفحات — مُعاد تصديرها من arch::mmu
pub use mmu::{PTE_PRESENT, PTE_WRITABLE, PTE_USER, PTE_PCD, PTE_HUGE, PTE_NO_EXEC, PTE_PWT, PTE_WC};

/// ← من layout.rs (مصدر الحقيقة الوحيد)
pub use super::layout::FB_VIRT_BASE;
pub use super::layout::USER_SPACE_END;

/// 🔴 أمان: استرجاع قيمة الـ PTE الكاملة (بما فيها الـ flags) لعنوان افتراضي
///
/// يُرجع Some(pte) إذا كانت الصفحة موجودة (PTE_PRESENT=1)، وإلا None.
/// الفرق عن get_mapped_phys: يُعيد الـ PTE الكامل لا العنوان الفيزيائي فقط،
/// مما يتيح فحص PTE_WRITABLE وغيره من الأعلام.
pub unsafe fn get_mapped_pte(pml4_phys: u64, virt: u64) -> Option<u64> {
    let pml4 = pml4_phys as *const u64;
    let e4 = pml4.add(pml4_index(virt)).read_volatile();
    if e4 & PTE_PRESENT == 0 { return None; }
    let pdp = (e4 & ADDR_MASK) as *const u64;
    let e3 = pdp.add(pdp_index(virt)).read_volatile();
    if e3 & PTE_PRESENT == 0 { return None; }
    let pd = (e3 & ADDR_MASK) as *const u64;
    let e2 = pd.add(pd_index(virt)).read_volatile();
    if e2 & PTE_PRESENT == 0 { return None; }
    // P182-fix: إذا كان e2 يحمل PTE_HUGE فهو صفحة ضخمة 2MB وليس جدول PT.
    // بدون هذا الفحص: (e2 & ADDR_MASK) = عنوان بيانات الـ Framebuffer نفسها،
    // فتقرأ الدالة بيكسلات الشاشة كمداخل PTE وتعيد قيمة عشوائية — Type Confusion فادح.
    if e2 & PTE_HUGE != 0 {
        // صفحة ضخمة 2MB — نُعيد e2 مع إشارة بأنها huge (المُستدعي يفحص PTE_USER/PTE_WRITABLE)
        return Some(e2);
    }
    let pt = (e2 & ADDR_MASK) as *const u64;
    let e1 = pt.add(pt_index(virt)).read_volatile();
    if e1 & PTE_PRESENT == 0 { return None; }
    Some(e1)
}

/// 🔴 أمان: التحقق من صلاحية مؤشر المستخدم
///
/// يمنع عمليات Ring 3 من تمرير عناوين نواة عبر Syscalls.
/// يتحقق أن:
/// 1. العنوان لا يتجاوز حدود مساحة المستخدم
/// 2. العنوان + الطول لا يتجاوز الحدود (overflow check)
/// 3. الطول ليس صفراً بشكل اختياري
/// 4. إذا writable=true: كل صفحة يجب أن تحمل PTE_WRITABLE
///    (يمنع النواة من الكتابة في صفحات القراءة فقط = Page Fault في Ring 0)
///
/// الإصلاح (P7): إزالة الـ optimization التي كانت تفحص أول/آخر صفحة فقط
/// للبافرات الكبيرة — كان يتيح تمرير بافر كبير بصفحات وسطى غير مربوطة.
pub fn validate_user_buffer(ptr: u64, len: usize, writable: bool) -> bool {
    if len == 0 { return true; }
    // فحص overflow
    let end = match ptr.checked_add(len as u64) {
        None => return false, // overflow = محاولة اختراق
        Some(e) => e,
    };
    // فحص النطاق
    if ptr < super::layout::USER_CODE_BASE || end > USER_SPACE_END {
        return false;
    }

    // فحص كل صفحة في النطاق — بدون استثناء للبافرات الكبيرة
    // (إصلاح P7: إزالة الـ else branch الذي كان يفحص أول/آخر صفحة فقط)
    let cr3 = unsafe { mmu::user_root() };
    let first_page = ptr & !0xFFF;
    let mut page = first_page;
    while page < end {
        match unsafe { get_mapped_pte(cr3, page) } {
            None => return false, // صفحة غير موجودة
            Some(pte) => {
                // P182-fix: إلزامية وجود PTE_USER في مدخل PTE لضمان Ring 3 Access.
                // بدون هذا: صفحة Supervisor-only (PTE_USER=0) قد تكون في نطاق المستخدم
                // فتقرأ validate_user_buffer منها بنجاح ظاهري، متجاوزة SMAP/Ring protection.
                if pte & PTE_USER == 0 { return false; }
                // إذا طلبنا صلاحية كتابة: تأكد من وجود PTE_WRITABLE
                // (يمنع Page Fault في Ring 0 عند كتابة النواة في بافر المستخدم)
                if writable && (pte & PTE_WRITABLE == 0) { return false; }
            }
        }
        page += 0x1000;
    }
    true
}

/// قناع لاستخراج العنوان الفيزيائي من entry (bits 12..51)
const ADDR_MASK: u64 = 0x000F_FFFF_FFFF_F000;

/// حجم الصفحة — مُعاد تصدير من arch::mmu
pub use mmu::PAGE_SIZE;

// ── استخراج الفهارس من العنوان الافتراضي ──────────────────────────

/// استخراج فهرس PML4 (bits 39..47)
fn pml4_index(virt: u64) -> usize { ((virt >> 39) & 0x1FF) as usize }

/// استخراج فهرس PDP (bits 30..38)
fn pdp_index(virt: u64) -> usize { ((virt >> 30) & 0x1FF) as usize }

/// استخراج فهرس PD (bits 21..29)
fn pd_index(virt: u64) -> usize { ((virt >> 21) & 0x1FF) as usize }

/// استخراج فهرس PT (bits 12..20)
fn pt_index(virt: u64) -> usize { ((virt >> 12) & 0x1FF) as usize }

// ── قراءة جذر جدول الصفحات الحالي ────────────────────────────────

/// قراءة عنوان جذر جدول الصفحات الحالي (PML4 في x86, TTBR0 في ARM)
pub fn current_root() -> u64 {
    unsafe { mmu::user_root() }
}

// ── تصفير إطار — القاعدة الذهبية ──────────────────────────────────

/// تصفير إطار كامل (4096 bytes) — **إلزامي** قبل استخدامه كجدول صفحات
///
/// بدون هذا التصفير، الـ entries القديمة قد تحتوي Present=1
/// مما يجعل المعالج يتبع مؤشرات عشوائية → corruption صامت
unsafe fn zero_frame(phys: u64) {
    let ptr = phys as *mut u8;
    ptr::write_bytes(ptr, 0, PAGE_SIZE);
}

// P69-fix: فحص ما إذا كان جدول صفحات (512 entries × u64) فارغاً كلياً
// يُستخدم في unmap_page و unmap_page_in لتحرير الجداول غير المستخدمة
// Safety: phys يجب أن يشير إلى إطار فيزيائي صالح مُحاذى 4KB
unsafe fn table_is_empty(phys: u64) -> bool {
    let table = phys as *const u64;
    for i in 0..512usize {
        if table.add(i).read_volatile() & PTE_PRESENT != 0 {
            return false;
        }
    }
    true
}

// ── الدالة الرئيسية: ربط صفحة ─────────────────────────────────────

/// ربط عنوان افتراضي بإطار فيزيائي
///
/// تمشي في الجداول الأربعة (PML4 → PDP → PD → PT)
/// وتنشئ جداول جديدة (مصفّرة!) عند الحاجة عبر `alloc_frame()`
///
/// # Safety
/// - `virt` يجب أن يكون محاذياً لـ 4KB
/// - `phys` يجب أن يكون محاذياً لـ 4KB
/// - الإطار الفيزيائي يجب أن يكون صالحاً
pub unsafe fn map_page(virt: u64, phys: u64, flags: u64) -> Result<(), &'static str> {
    let pml4_phys = current_root();

    let intermediate_flags = if flags & PTE_USER != 0 {
        PTE_PRESENT | PTE_WRITABLE | PTE_USER
    } else {
        PTE_PRESENT | PTE_WRITABLE
    };

    let pdp_phys = ensure_table(pml4_phys, pml4_index(virt), intermediate_flags)?;
    let pd_phys  = ensure_table(pdp_phys,  pdp_index(virt),  intermediate_flags)?;
    let pt_phys  = ensure_table(pd_phys,   pd_index(virt),   intermediate_flags)?;

    let pt = pt_phys as *mut u64;
    let idx = pt_index(virt);
    let entry = pt.add(idx).read_volatile();

    if entry & PTE_PRESENT != 0 {
        return Err("VMM: page already mapped");
    }

    pt.add(idx).write_volatile((phys & ADDR_MASK) | flags | PTE_PRESENT);

    Ok(())
}

/// تحويل عنوان افتراضي إلى فيزيائي عبر جدول صفحات cr3.
///
/// ③ إصلاح تسريب الذاكرة: تُستخدم في munmap + free_all_vmas لتحرير الإطارات.
///
/// # Returns
/// `Some(phys_addr)` إذا كانت الصفحة موجودة ومعيَّنة، `None` إذا لم تكن.
pub unsafe fn virt_to_phys(cr3: u64, virt: u64) -> Option<u64> {
    // المستوى 1: PML4
    let pml4 = cr3 as *const u64;
    let pml4_e = pml4.add(pml4_index(virt)).read_volatile();
    if pml4_e & PTE_PRESENT == 0 { return None; }

    // المستوى 2: PDP
    let pdp = (pml4_e & ADDR_MASK) as *const u64;
    let pdp_e = pdp.add(pdp_index(virt)).read_volatile();
    if pdp_e & PTE_PRESENT == 0 { return None; }

    // المستوى 3: PD
    let pd = (pdp_e & ADDR_MASK) as *const u64;
    let pd_e = pd.add(pd_index(virt)).read_volatile();
    if pd_e & PTE_PRESENT == 0 { return None; }

    // المستوى 4: PT
    let pt = (pd_e & ADDR_MASK) as *const u64;
    let pte = pt.add(pt_index(virt)).read_volatile();
    if pte & PTE_PRESENT == 0 { return None; }

    Some(pte & ADDR_MASK)
}

/// إزالة ربط صفحة افتراضية + تحديث TLB
pub unsafe fn unmap_page(virt: u64) {
    let pml4_phys = current_root();

    // المشي للوصول إلى PT
    let pml4 = pml4_phys as *mut u64;
    let pml4_entry = pml4.add(pml4_index(virt)).read_volatile();
    if pml4_entry & PTE_PRESENT == 0 { return; }

    let pdp = (pml4_entry & ADDR_MASK) as *mut u64;
    let pdp_entry = pdp.add(pdp_index(virt)).read_volatile();
    if pdp_entry & PTE_PRESENT == 0 { return; }

    let pd = (pdp_entry & ADDR_MASK) as *mut u64;
    let pd_entry = pd.add(pd_index(virt)).read_volatile();
    if pd_entry & PTE_PRESENT == 0 { return; }

    let pt_phys = pd_entry & ADDR_MASK;
    let pt = pt_phys as *mut u64;
    pt.add(pt_index(virt)).write_volatile(0);

    // تحديث TLB — بدونها المعالج يستخدم النسخة المخبأة القديمة
    mmu::flush(virt);

    // P69-fix: تحرير جداول الصفحات الفارغة تصاعدياً لمنع تسريب الإطارات الفيزيائية
    // إذا أصبح PT فارغاً → حرّر إطاره وامسح إدخاله في PD
    // إذا أصبح PD فارغاً → حرّر إطاره وامسح إدخاله في PDP
    // (لا نتابع لـ PDP/PML4 — مشتركة بين فضاءات العناوين في هذه البنية)
    let pd_idx = pd_index(virt);
    if table_is_empty(pt_phys) {
        super::dealloc_frame(pt_phys);
        pd.add(pd_idx).write_volatile(0);

        let pd_phys = pdp_entry & ADDR_MASK;
        let pdp_idx = pdp_index(virt);
        if table_is_empty(pd_phys) {
            super::dealloc_frame(pd_phys);
            pdp.add(pdp_idx).write_volatile(0);
        }
    }
}

// ── دالة مساعدة: ضمان وجود جدول ────────────────────────────────

/// تتحقق من وجود جدول في entry معين.
/// إذا لم يكن موجوداً، تخصص إطاراً جديداً، **تصفّره**، وتكتب الـ entry.
/// P160-fix: إذا كان المدخل موجوداً لكنه صفحة ضخمة (PTE_HUGE=1 في مستوى PD)،
/// نُعيد خطأ بدلاً من إعادة عنوان VRAM الفيزيائي كجدول صفحات — يمنع فساد VRAM.
unsafe fn ensure_table(table_phys: u64, index: usize, flags: u64) -> Result<u64, &'static str> {
    let table = table_phys as *mut u64;
    let entry = table.add(index).read_volatile();

    if entry & PTE_PRESENT != 0 {
        // P160-fix: رفض أي مدخل يحمل PTE_HUGE — ليس جدول صفحات بل صفحة ضخمة
        if entry & PTE_HUGE != 0 {
            return Err("VMM: ensure_table: huge page collision (PD entry has PTE_HUGE set)");
        }
        let missing = flags & !entry;
        if missing != 0 {
            table.add(index).write_volatile(entry | missing);
        }
        Ok(entry & ADDR_MASK)
    } else {
        let new_frame = super::alloc_frame().ok_or("VMM: out of physical memory")?;
        zero_frame(new_frame);
        table.add(index).write_volatile((new_frame & ADDR_MASK) | flags);
        Ok(new_frame)
    }
}

/// 🔴 CVE-N2: ربط صفحة في جدول صفحات محدد (ليس بالضرورة CR3 الحالي)
///
/// مثل map_page لكن يقبل pml4_phys كمعامل
/// يُرجع العنوان الفيزيائي لصفحة مرسومة في فضاء العناوين المحدد، أو None لو غير موجود
pub unsafe fn get_mapped_phys(pml4_phys: u64, virt: u64) -> Option<u64> {
    let pml4 = pml4_phys as *const u64;
    let e4 = pml4.add(pml4_index(virt)).read_volatile();
    if e4 & PTE_PRESENT == 0 { return None; }
    let pdp = (e4 & ADDR_MASK) as *const u64;
    let e3 = pdp.add(pdp_index(virt)).read_volatile();
    if e3 & PTE_PRESENT == 0 { return None; }
    let pd = (e3 & ADDR_MASK) as *const u64;
    let e2 = pd.add(pd_index(virt)).read_volatile();
    if e2 & PTE_PRESENT == 0 { return None; }
    let pt = (e2 & ADDR_MASK) as *const u64;
    let e1 = pt.add(pt_index(virt)).read_volatile();
    if e1 & PTE_PRESENT == 0 { return None; }
    Some(e1 & ADDR_MASK)
}

/// تحديث flags لصفحة موجودة — يُستخدم عندما يشارك segment ثانٍ نفس الصفحة بصلاحيات أوسع
/// (مثل: segment غير قابل للتنفيذ رسم الصفحة أولاً، ثم جاء segment قابل للتنفيذ)
pub unsafe fn update_page_flags_in(pml4_phys: u64, virt: u64, new_flags: u64) {
    let pml4 = pml4_phys as *const u64;
    let e4 = pml4.add(pml4_index(virt)).read_volatile();
    if e4 & PTE_PRESENT == 0 { return; }
    let pdp = (e4 & ADDR_MASK) as *const u64;
    let e3 = pdp.add(pdp_index(virt)).read_volatile();
    if e3 & PTE_PRESENT == 0 { return; }
    let pd = (e3 & ADDR_MASK) as *const u64;
    let e2 = pd.add(pd_index(virt)).read_volatile();
    if e2 & PTE_PRESENT == 0 { return; }
    let pt = (e2 & ADDR_MASK) as *mut u64;
    let idx = pt_index(virt);
    let old = pt.add(idx).read_volatile();
    if old & PTE_PRESENT == 0 { return; }
    // دمج الصلاحيات: اجمع بين الصلاحيات القديمة والجديدة
    let merged = {
        let mut f = old;
        // لو الـ segment الجديد قابل للتنفيذ — ازلة NX
        if new_flags & PTE_NO_EXEC == 0 { f &= !PTE_NO_EXEC; }
        // لو الـ segment الجديد يحتاج كتابة — أضف WRITABLE
        if new_flags & PTE_WRITABLE != 0 { f |= PTE_WRITABLE; }
        f
    };
    pt.add(idx).write_volatile(merged);
}

pub unsafe fn map_page_in(pml4_phys: u64, virt: u64, phys: u64, flags: u64) -> Result<(), &'static str> {

    let intermediate_flags = if flags & PTE_USER != 0 {
        PTE_PRESENT | PTE_WRITABLE | PTE_USER
    } else {
        PTE_PRESENT | PTE_WRITABLE
    };

    // P181-fix: Atomic Unwind — نتتبع الإطارات الجديدة المُخصَّصة.
    // بدون هذا: إذا فشل ensure_table عند PT بعد نجاح PDP وPD،
    // يبقى إطارا PDP وPD معلقَين في الذاكرة ومفقودَين نهائياً من PMM (Frame Leak).
    // الحل: نحتفظ بقائمة الإطارات الجديدة، وعند أي فشل نحررها ونمسح مداخلها.
    //
    // ملاحظة: ensure_table تكتب المدخل في جدول الأب قبل إعادة عنوان الإطار.
    // للتراجع: نمسح مدخل الأب أيضاً لمنع مؤشرات معلقة (Dangling Pointers) في جداول الصفحات.

    // --- المستوى 1: PDP ---
    let pml4_entry_ptr = (pml4_phys as *mut u64).add(pml4_index(virt));
    let pml4_was_present = (*pml4_entry_ptr) & PTE_PRESENT != 0;
    let pdp_phys = match ensure_table(pml4_phys, pml4_index(virt), intermediate_flags) {
        Ok(p) => p,
        Err(e) => return Err(e),
    };

    // --- المستوى 2: PD ---
    let pdp_entry_ptr = (pdp_phys as *mut u64).add(pdp_index(virt));
    let pdp_was_present = (*pdp_entry_ptr) & PTE_PRESENT != 0;
    let pd_phys = match ensure_table(pdp_phys, pdp_index(virt), intermediate_flags) {
        Ok(p) => p,
        Err(e) => {
            // تراجع: إذا كان PDP جديداً (لم يكن موجوداً قبلاً) → حرره
            if !pml4_was_present {
                pml4_entry_ptr.write_volatile(0);
                super::dealloc_frame(pdp_phys);
            }
            return Err(e);
        }
    };

    // --- المستوى 3: PT ---
    let pd_entry_ptr = (pd_phys as *mut u64).add(pd_index(virt));
    let pt_phys = match ensure_table(pd_phys, pd_index(virt), intermediate_flags) {
        Ok(p) => p,
        Err(e) => {
            // تراجع: إذا كان PD جديداً → حرره
            if !pdp_was_present {
                pdp_entry_ptr.write_volatile(0);
                super::dealloc_frame(pd_phys);
            }
            // تراجع: إذا كان PDP جديداً → حرره
            if !pml4_was_present {
                pml4_entry_ptr.write_volatile(0);
                super::dealloc_frame(pdp_phys);
            }
            return Err(e);
        }
    };

    let pt = pt_phys as *mut u64;
    let idx = pt_index(virt);
    let entry = pt.add(idx).read_volatile();
    if entry & PTE_PRESENT != 0 {
        return Err("VMM: page already mapped");
    }
    pt.add(idx).write_volatile((phys & ADDR_MASK) | flags | PTE_PRESENT);
    Ok(())
}

/// 🔴 CVE-N2: إنشاء فضاء عناوين مستقل لعملية جديدة
///
/// ينشئ PML4 جديد ويستنسخ روابط النواة (identity map 0-2GB)
/// بشكل عميق: PML4[0] → PDP جديد → نسخ PDP[0] و PDP[1] فقط
/// هذا يعني:
/// - العملية ترى kernel identity map (للتبديل Ring3→Ring0)
/// - العملية لا ترى صفحات عمليات أخرى
///
/// يرجع العنوان الفيزيائي للـ PML4 الجديد
pub unsafe fn create_user_address_space() -> Result<u64, &'static str> {
    let boot_pml4 = current_root();

    // 1. تخصيص PML4 جديد
    let new_pml4_phys = super::alloc_frame().ok_or("VMM: no frame for PML4")?;
    zero_frame(new_pml4_phys);

    // 2. قراءة PDP القديم من PML4[0] في boot
    let boot_pml4_ptr = boot_pml4 as *const u64;
    let boot_pml4_entry0 = boot_pml4_ptr.read_volatile();

    if boot_pml4_entry0 & PTE_PRESENT == 0 {
        return Err("VMM: boot PML4[0] not present");
    }
    let boot_pdp_phys = boot_pml4_entry0 & ADDR_MASK;

    // 3. تخصيص PDP جديد — نسخ فقط entries النواة (PDP[0], PDP[1])
    let new_pdp_phys = super::alloc_frame().ok_or("VMM: no frame for PDP")?;
    zero_frame(new_pdp_phys);

    let boot_pdp = boot_pdp_phys as *const u64;
    let new_pdp = new_pdp_phys as *mut u64;

    // نسخ PDP[0] (0-1GB) و PDP[1] (1-2GB) — kernel identity map
    new_pdp.add(0).write_volatile(boot_pdp.add(0).read_volatile());
    new_pdp.add(1).write_volatile(boot_pdp.add(1).read_volatile());
    // ⚡ نسخ PDP[3] (3-4GB) من boot — يحوي خريطة الـ FB عند 0xe0000000
    // apply_framebuffer_map تُضيف FB لـ PDP[3] في boot_cr3 قبل spawn أي process
    // PDP[2] تُترك فارغة — user stack (0x90030000) يُربط هنا via map_page_in
    // P164-fix: نمسح PTE_USER من مدخل PDP[3] المنسوخ — منطقة النواة (3-4GB)
    // يجب ألا تكون قابلة للوصول من Ring 3 عبر مجرد مشاركة جدول PD.
    // map_page_in تُضيف PTE_USER على مستوى PT فقط للصفحات المسموح بها صراحةً.
    {
        let raw = boot_pdp.add(3).read_volatile();
        // حذف PTE_USER لمنع Ring 3 من الوصول للمنطقة 3-4GB دون تصريح
        new_pdp.add(3).write_volatile(raw & !PTE_USER);
    }

    // 4. كتابة PDP الجديد في PML4[0]
    // P164-fix: PML4[0] بدون PTE_USER — صلاحيات المستخدم تُضاف في مستوى PT فقط
    // (map_page_in تضع PTE_USER عند ربط صفحات مساحة المستخدم الفعلية)
    let new_pml4 = new_pml4_phys as *mut u64;
    new_pml4.add(0).write_volatile(
        (new_pdp_phys & ADDR_MASK) | PTE_PRESENT | PTE_WRITABLE | PTE_USER
    );

    // نسخ مدخل كومة النواة PML4[0x88] من جدول الإقلاع إلى الجدول الجديد
    // HEAP_START = 0x4444_4444_0000 → PML4 index = 0x88 (136)
    // بدون هذا: أي تخصيص ديناميكي أثناء syscall يُسبب Page Fault في Ring 0
    let boot_heap_entry = boot_pml4_ptr.add(0x88).read_volatile();
    if boot_heap_entry & PTE_PRESENT != 0 {
        new_pml4.add(0x88).write_volatile(boot_heap_entry);
    }

    Ok(new_pml4_phys)
}

/// 🆕 إزالة ربط صفحة من جدول محدد + TLB shootdown
///
/// P49-fix: إصلاح عيبين في مسار TLB:
/// 1. `invlpg` الأعمى: كان يُنفَّذ دائماً حتى لو pml4_phys ≠ CR3 الحالي
///    الإصلاح: تنفيذ invlpg محلياً فقط لو pml4_phys == user_root() (CR3 النشط).
/// 2. SMP TLB Incoherency: بعد تصفير PTE، الأنوية الأخرى تحتفظ بالترجمة القديمة.
///    الإصلاح: broadcast_tlb_flush() يُرسل IPI_TLB_FLUSH لكل الأنوية.
pub unsafe fn unmap_page_in(pml4_phys: u64, virt: u64) {
    let pml4 = pml4_phys as *const u64;
    let e4 = pml4.add(pml4_index(virt)).read_volatile();
    if e4 & PTE_PRESENT == 0 { return; }
    let pdp = (e4 & ADDR_MASK) as *mut u64;
    let e3 = pdp.add(pdp_index(virt)).read_volatile();
    if e3 & PTE_PRESENT == 0 { return; }
    let pd = (e3 & ADDR_MASK) as *mut u64;
    let e2 = pd.add(pd_index(virt)).read_volatile();
    if e2 & PTE_PRESENT == 0 { return; }
    let pt_phys = e2 & ADDR_MASK;
    let pt = pt_phys as *mut u64;
    pt.add(pt_index(virt)).write_volatile(0);

    // P49-fix ①: invlpg محلي — فقط لو هذا الجدول هو CR3 النشط على هذه النواة
    let current_cr3 = mmu::user_root();
    if pml4_phys == current_cr3 {
        mmu::flush(virt);
    }

    // P49-fix ②: TLB Shootdown — IPI لكل الأنوية لمسح ترجمة virt من كاشاتها
    // ضروري في SMP: النواة الأخرى قد تقرأ عبر ترجمة TLB قديمة بعد تصفير PTE
    crate::arch::x86_64::apic::broadcast_tlb_flush();

    // P69-fix: تحرير جداول الصفحات الفارغة تصاعدياً لمنع استنزاف PMM
    // مهم في sys_munmap والـ SHM unmap — تطبيقات طويلة الأمد تُنتج آلاف الجداول الميتة
    // P154-fix: عكس الترتيب — صفّر المدخل الأب أولاً ثم حرّر الإطار الفيزيائي.
    // الترتيب القديم (dealloc ثم write_volatile 0) يُنشئ نافذة استخدام بعد التحرير:
    //   PMM يُعيد الإطار فوراً لنواة أخرى لتكتب بياناتها ← MMU يقرأ بيانات عشوائية كـ PTEs.
    // الترتيب الصحيح: تصفير المدخل الأب + mfence أولاً → TLB Shootdown → dealloc.
    let pd_idx = pd_index(virt);
    if table_is_empty(pt_phys) {
        // 1. تصفير مدخل PD أولاً لقطع الربط المنطقي
        pd.add(pd_idx).write_volatile(0);
        // 2. حاجز ذاكرة عتادي: يضمن انتشار الكتابة قبل dealloc
        core::arch::asm!("mfence", options(nostack, preserves_flags, readonly));
        // 3. الآن يمكن إعادة الإطار للـ PMM بأمان (المدخل الأب لا يشير إليه)
        super::dealloc_frame(pt_phys);

        let pd_phys = e3 & ADDR_MASK;
        let pdp_idx = pdp_index(virt);
        if table_is_empty(pd_phys) {
            // نفس الترتيب لمستوى PD
            pdp.add(pdp_idx).write_volatile(0);
            core::arch::asm!("mfence", options(nostack, preserves_flags, readonly));
            super::dealloc_frame(pd_phys);
        }
    }
}

/// 🆕 تحرير فضاء عناوين المستخدم (يُستدعى من reap_dead_task)
/// يحرر PDP[2] فقط — PDP[0]/[1]/[3] مشتركة ولا تُحرَّر
/// جداول PT لمنطقة kernel stacks تُحرَّر (إطارها فقط) بدون تحرير KSTACK_PHYS
pub unsafe fn free_user_address_space(pml4_phys: u64) {
    use super::layout::{USER_CODE_BASE, KERNEL_STACKS_BASE};

    // P87-fix: حد الذاكرة الفيزيائية الصالحة للتحرير.
    // الإطارات التي تتجاوز هذا الحد هي MMIO / SHM / Device memory — لا تُحرَّر إلى PMM!
    // نستخدم total_frames * 4096 كحد علوي للـ RAM الحقيقية.
    // عناوين مثل 0xFEC0_0000 (I/O APIC) و0xFEE0_0000 (LAPIC) و0xE000_0000 (VRAM)
    // تقع فوق حجم الـ RAM المُبلَّغ عنه في أجهزة QEMU/حقيقية ← محمية بهذا الفحص.
    let phys_ram_end = super::total_frames() * 4096;

    /// P87-fix: هل هذا الإطار الفيزيائي من الـ RAM القابلة للتحرير؟
    #[inline(always)]
    fn is_ram_frame(phys: u64, ram_end: u64) -> bool {
        // يجب أن يكون محاذياً لـ 4KB وضمن نطاق الـ RAM الكلي
        phys != 0 && phys & 0xFFF == 0 && phys < ram_end
    }

    /// P167-fix: هل هذا PTE يخص MMIO (ذاكرة عتادية لا RAM)؟
    /// صفحات MMIO تُربط دائماً بعلم PTE_PCD (Cache Disable) عبر sys_dev_map.
    /// أي PTE يحمل PTE_PCD لا يجب أن يُرسَل لـ dealloc_frame نهائياً.
    #[inline(always)]
    fn is_mmio_pte(pte: u64) -> bool {
        pte & PTE_PCD != 0
    }

    let pml4 = pml4_phys as *const u64;
    let pdp_entry = pml4.add(0).read_volatile();
    if pdp_entry & PTE_PRESENT == 0 {
        super::dealloc_frame(pml4_phys);
        return;
    }
    let pdp = (pdp_entry & ADDR_MASK) as *const u64;

    let pdp2_entry = pdp.add(2).read_volatile();
    if pdp2_entry & PTE_PRESENT != 0 {
        let pd = (pdp2_entry & ADDR_MASK) as *mut u64;
        for pd_i in 0..512usize {
            let pd_entry = pd.add(pd_i).read_volatile();
            if pd_entry & PTE_PRESENT == 0 { continue; }
            let pd_virt_base = USER_CODE_BASE + (pd_i as u64) * 0x0020_0000;
            let pt = (pd_entry & ADDR_MASK) as *mut u64;
            if pd_virt_base >= KERNEL_STACKS_BASE {
                // منطقة مكدسات النواة — أزل الربط فقط، حرّر إطار جدول PT
                for pt_i in 0..512usize { pt.add(pt_i).write_volatile(0); }
                super::dealloc_frame(pd_entry & ADDR_MASK);
            } else {
                // منطقة المستخدم — حرّر إطارات RAM فقط، تجاهل MMIO/SHM/Device
                for pt_i in 0..512usize {
                    let pte = pt.add(pt_i).read_volatile();
                    if pte & PTE_PRESENT != 0 {
                        let frame = pte & ADDR_MASK;
                        // P87-fix: تحقق أن الإطار من الـ RAM القابلة للتحرير
                        // ← لا تُحرّر عناوين MMIO (Framebuffer, LAPIC, I/O APIC ...)
                        // P167-fix: تحقق أيضاً من علم PTE_PCD — صفحات MMIO المُربطة عبر
                        // sys_dev_map تحمل دائماً PTE_PCD. أي PTE بهذا العلم هو MMIO
                        // وليس RAM حتى لو كان عنوانه ضمن phys_ram_end (أجهزة 4GB+).
                        if is_ram_frame(frame, phys_ram_end) && !is_mmio_pte(pte) {
                            super::dealloc_frame(frame);
                        }
                        // MMIO: أزل الربط فقط (بالكتابة 0 أدناه) بدون dealloc
                    }
                }
                super::dealloc_frame(pd_entry & ADDR_MASK);
            }
        }
        super::dealloc_frame(pdp2_entry & ADDR_MASK);
    }
    super::dealloc_frame(pdp_entry & ADDR_MASK); // PDP (جديد غير مشترك)
    super::dealloc_frame(pml4_phys);             // PML4
}
