// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # kernel/mm/shm.rs — الذاكرة المشتركة Zero-Copy (المرحلة ⑨)
///
/// Phase 35-A: تطهير كامل من `static mut` — الجدول مُغلَّف بـ `SpinlockIrq`
///
/// - SYS_SHM_CREATE: حجز إطارات فيزيائية → handle
/// - SYS_SHM_MAP:    ربط الإطارات بفضاء المستدعي
/// - SYS_SHM_GRANT:  ربط نفس الإطارات بعملية أخرى (Zero-Copy)
/// - SYS_SHM_UNMAP:  فك الربط + ref_count -= 1 + تحرير لو 0

use crate::mm::{alloc_frame, PAGE_SIZE};
use crate::mm::vmm::{map_page_in, unmap_page_in, PTE_WRITABLE, PTE_USER, PTE_NO_EXEC};
use crate::mm::vma::{VmaRegion, vma_insert, PROT_READ, PROT_WRITE};
use qet4_sync::SpinlockIrq;

/// الحد الأقصى لصفحات كائن SHM واحد (4MB = 1024 صفحة)
pub const MAX_SHM_PAGES: usize = 1024;

/// الحد الأقصى لكائنات SHM المتزامنة في النظام
pub const MAX_SHM_OBJECTS: usize = 32;

/// P43-fix: الحد الأقصى لعمليات مرتبطة بكائن SHM واحد في نفس الوقت
/// (المالك + عدة ضيوف منحهم المالك حق الوصول)
pub const MAX_SHM_ATTACHMENTS: usize = 8;

/// flags الصلاحيات
pub const SHM_READ:  u8 = 1;
pub const SHM_WRITE: u8 = 2;

/// P43-fix: سجل ربط عملية واحدة بكائن SHM
/// يحفظ (cr3, virt_base) لكل عملية ربطت الكائن بشكل مستقل
#[derive(Clone, Copy)]
struct ShmMapping {
    cr3:       u64,  // CR3 للعملية المرتبطة (0 = خانة فارغة)
    virt_base: u64,  // العنوان الافتراضي الذي رُبط فيه الكائن
}

impl ShmMapping {
    const fn empty() -> Self { ShmMapping { cr3: 0, virt_base: 0 } }
    fn is_active(&self) -> bool { self.cr3 != 0 }
}

/// كائن ذاكرة مشتركة
pub struct ShmObject {
    pub frames:     [u64; MAX_SHM_PAGES],
    pub page_count: usize,
    pub owner_slot: usize,
    pub ref_count:  u8,
    pub valid:      bool,
    /// P43-fix: مصفوفة ربط متعددة بدلاً من (mapped_cr3, mapped_virt) أحادية
    /// تتبع كل عملية ربطت الكائن بشكل مستقل لضمان فك ربط دقيق لكل عملية
    mappings: [ShmMapping; MAX_SHM_ATTACHMENTS],
    /// P53-fix: قائمة المنح — فقط العمليات المدرجة هنا تستطيع استدعاء sys_shm_map
    /// على هذا الـ handle (بالإضافة للمالك نفسه).
    /// يُملأ بـ MAX_TASKS كـ sentinel لـ "خانة فارغة".
    pub granted_to: [usize; MAX_SHM_ATTACHMENTS],
}

impl ShmObject {
    const fn empty() -> Self {
        ShmObject {
            frames:     [0u64; MAX_SHM_PAGES],
            page_count: 0,
            owner_slot: 0,
            ref_count:  0,
            valid:      false,
            mappings:   [ShmMapping::empty(); MAX_SHM_ATTACHMENTS],
            granted_to: [usize::MAX; MAX_SHM_ATTACHMENTS],
        }
    }

    /// إيجاد خانة فارغة في مصفوفة الربط
    fn find_free_mapping(&self) -> Option<usize> {
        self.mappings.iter().position(|m| !m.is_active())
    }

    /// إيجاد ربط عملية بعينها عبر CR3
    fn find_mapping_by_cr3(&self, cr3: u64) -> Option<usize> {
        self.mappings.iter().position(|m| m.cr3 == cr3 && m.is_active())
    }

    /// تسجيل ربط جديد → true إذا نجح، false إذا امتلأت المصفوفة
    fn add_mapping(&mut self, cr3: u64, virt_base: u64) -> bool {
        // لو كان هذا CR3 مسجلاً مسبقاً → حدّث موضع الربط
        if let Some(i) = self.find_mapping_by_cr3(cr3) {
            self.mappings[i].virt_base = virt_base;
            return true;
        }
        if let Some(i) = self.find_free_mapping() {
            self.mappings[i] = ShmMapping { cr3, virt_base };
            true
        } else {
            false // MAX_SHM_ATTACHMENTS وصلنا للحد
        }
    }

    /// حذف ربط عملية بعينها → Some((cr3, virt_base)) إذا وُجد
    fn remove_mapping(&mut self, cr3: u64) -> Option<(u64, u64)> {
        let i = self.find_mapping_by_cr3(cr3)?;
        let m = self.mappings[i];
        self.mappings[i] = ShmMapping::empty();
        Some((m.cr3, m.virt_base))
    }

    // ── P53-fix: دوال إدارة Grant Tokens ────────────────────────────

    /// منح عملية (slot) حق الربط بهذا الـ handle. true إن نجح.
    fn grant_slot(&mut self, slot: usize) -> bool {
        // هل مُنحت مسبقاً؟
        if self.granted_to.iter().any(|&s| s == slot) { return true; }
        if let Some(i) = self.granted_to.iter().position(|&s| s == usize::MAX) {
            self.granted_to[i] = slot;
            true
        } else {
            false // امتلأت قائمة المنح
        }
    }

    /// سحب منح عملية (slot). يُستدعى عند موت العملية.
    fn revoke_grant(&mut self, slot: usize) {
        for s in self.granted_to.iter_mut() {
            if *s == slot { *s = usize::MAX; }
        }
    }

    /// هل هذه العملية (slot) مخوّلة بالربط؟ (مالك أو مُمنَح)
    pub fn is_granted(&self, slot: usize) -> bool {
        self.owner_slot == slot || self.granted_to.iter().any(|&s| s == slot)
    }
}

// ── الجدول مُغلَّف بـ SpinlockIrq — صفر static mut ──────────────────

struct ShmTable {
    objects: [ShmObject; MAX_SHM_OBJECTS],
}

impl ShmTable {
    const fn empty() -> Self {
        const EMPTY: ShmObject = ShmObject::empty();
        ShmTable { objects: [EMPTY; MAX_SHM_OBJECTS] }
    }

    fn find_free(&self) -> Option<usize> {
        self.objects.iter().position(|o| !o.valid)
    }
}

static SHM_TABLE: SpinlockIrq<ShmTable> = SpinlockIrq::new(ShmTable::empty());

// ── syscall handlers ─────────────────────────────────────────────────

/// SYS_SHM_CREATE(page_count) → handle | u64::MAX
pub unsafe fn sys_shm_create(page_count: u64, owner_slot: usize) -> u64 {
    let n = page_count as usize;
    if n == 0 || n > MAX_SHM_PAGES { return u64::MAX; }

    let mut table = SHM_TABLE.lock();

    let slot = match table.find_free() {
        Some(s) => s,
        None    => return u64::MAX,
    };

    let obj = &mut table.objects[slot];

    for i in 0..n {
        match alloc_frame() {
            Some(phys) => {
                // P107-fix: تصفير الإطار قبل تسليمه لـ userspace — يمنع تسريب بيانات kernel/processes السابقة
                // (Information Disclosure). مماثل لـ P63-fix في mmap.rs.
                unsafe { core::ptr::write_bytes(phys as *mut u8, 0, crate::mm::PAGE_SIZE); }
                obj.frames[i] = phys;
            }
            None => {
                for j in 0..i {
                    crate::mm::dealloc_frame(obj.frames[j]);
                    obj.frames[j] = 0;
                }
                return u64::MAX;
            }
        }
    }

    obj.page_count = n;
    obj.owner_slot = owner_slot;
    obj.ref_count  = 0;
    obj.valid      = true;

    slot as u64
}

/// SYS_SHM_MAP(handle, virt_hint, flags, cr3) → عنوان | u64::MAX
pub unsafe fn sys_shm_map(handle: u64, virt_hint: u64, flags: u64, cr3: u64, caller_slot: usize) -> u64 {
    let h = handle as usize;
    if h >= MAX_SHM_OBJECTS { return u64::MAX; }

    let mut table = SHM_TABLE.lock();
    let obj = &mut table.objects[h];
    if !obj.valid { return u64::MAX; }
    // P53-fix: رفض الربط إن لم يكن المستدعي مالكاً أو مُمنَحاً صراحةً
    if !obj.is_granted(caller_slot) { return u64::MAX; }

    use crate::mm::layout::{USER_CODE_BASE, USER_SPACE_END};
    let virt_base = virt_hint & !0xFFF;
    let pages     = obj.page_count;
    let virt_end  = virt_base.saturating_add(pages as u64 * PAGE_SIZE as u64);
    if virt_base < USER_CODE_BASE { return u64::MAX; }
    if virt_end  > USER_SPACE_END { return u64::MAX; }

    let writable = (flags & SHM_WRITE as u64) != 0;
    // P66-fix: فرض PTE_NO_EXEC إلزامياً على جميع صفحات الذاكرة المشتركة
    // بدونه: كل صفحة SHM قابلة للتنفيذ (bit63=0) → هجوم Shellcode injection
    // الذاكرة المشتركة للبيانات حصراً — الكود يُحمَّل فقط من ELF موثوق عبر spawn_from_elf
    let mut pte_flags = PTE_USER | PTE_NO_EXEC;
    if writable { pte_flags |= PTE_WRITABLE; }

    // P169-fix: قبل ربط أي صفحة، تحقق من عدم التقاطع مع VMAs مسجّلة.
    // sys_mmap يفحص task.vma فقط — إذا لم نسجّل shm في vma، يعتقد sys_mmap أن
    // النطاق [virt_base, virt_end) فارغ ويمنح نفس العنوان للتطبيق → يكتب فوق SHM.
    let tasks = crate::sched::tasks_ptr();
    let task = match &mut (*tasks)[caller_slot] {
        Some(t) => t,
        None    => return u64::MAX,
    };

    // P169-fix: فحص التقاطع مع VMAs الموجودة قبل أي تعديل لجداول الصفحات
    use crate::mm::vma::check_hint;
    if !check_hint(&task.vma, virt_base, pages) {
        return u64::MAX; // العنوان محجوز مسبقاً → رفض لمنع التداخل
    }

    for i in 0..pages {
        let phys = obj.frames[i];
        let virt = virt_base + (i * PAGE_SIZE) as u64;
        if map_page_in(cr3, virt, phys, pte_flags).is_err() {
            // P113-fix: Rollback — فك ربط الصفحات من 0..i قبل الخروج بالخطأ.
            // بدون هذا: الصفحات 0..i تبقى مربوطة في cr3 لكن كائن SHM لا يعلم بها،
            // فعند موت العملية يقوم free_user_address_space بتحرير إطاراتها (Double Free).
            for j in 0..i {
                let rollback_virt = virt_base + (j * PAGE_SIZE) as u64;
                unmap_page_in(cr3, rollback_virt);
            }
            return u64::MAX;
        }
    }

    obj.ref_count = obj.ref_count.saturating_add(1);
    // P43-fix: تسجيل ربط المستدعي في مصفوفة الربط المستقلة
    // بدلاً من الكتابة فوق mapped_cr3 وحيد وفقدان سجل العملية السابقة
    if !obj.add_mapping(cr3, virt_base) {
        // امتلأت مصفوفة الربط — تراجع عن الربط
        obj.ref_count = obj.ref_count.saturating_sub(1);
        for i in 0..pages {
            let virt = virt_base + (i * PAGE_SIZE) as u64;
            let _ = unmap_page_in(cr3, virt);
        }
        return u64::MAX;
    }

    // P169-fix: تسجيل VMA للنطاق المربوط لمنع sys_mmap من منح نفس العنوان مرة أخرى
    let prot = PROT_READ | if writable { PROT_WRITE } else { 0 };
    let region = VmaRegion { virt_start: virt_base, page_count: pages, prot };
    if !vma_insert(&mut task.vma, region) {
        // vma[] ممتلئة — تراجع عن الربط والإحصاء
        obj.ref_count = obj.ref_count.saturating_sub(1);
        obj.remove_mapping(cr3); // P169-fix: إزالة السجل من مصفوفة الربط
        for i in 0..pages {
            let virt = virt_base + (i * PAGE_SIZE) as u64;
            let _ = unmap_page_in(cr3, virt);
        }
        return u64::MAX;
    }

    virt_hint
}

/// SYS_SHM_GRANT(handle, caller_slot, target_pid) → 0 | u64::MAX
///
/// P53-fix: نموذج الصلاحية (Grant-Token Model).
/// لا يرسم أي صفحات في فضاء الضحية مباشرةً — يسجّل فقط أن target_slot
/// مخوّل لاستدعاء sys_shm_map على هذا الـ handle لاحقاً بمحض إرادته.
/// يمنع حقن الكود وتلف فضاء العنوان دون موافقة العملية الضيف.
///
/// P119-fix: target_pid هو PID حقيقي لا slot index.
///   - يترجم PID → slot عبر find_task_slot() لمنع Slot-Reuse Hijacking.
///   - يرفض المنح إذا كانت الخانة شاغرة أو ميتة.
///   - يمنع تسجيل خانة شاغرة ثم يستغلها عملية جديدة تُخصَّص لها لاحقاً.
pub unsafe fn sys_shm_grant(handle: u64, caller_slot: usize, target_pid: u64) -> u64 {
    let h = handle as usize;
    if h >= MAX_SHM_OBJECTS { return u64::MAX; }

    let mut table = SHM_TABLE.lock();
    let obj = &mut table.objects[h];
    if !obj.valid { return u64::MAX; }
    // فقط المالك يستطيع منح صلاحية الوصول
    if obj.owner_slot != caller_slot { return u64::MAX; }

    // P119-fix: ترجمة target_pid → target_slot مع التحقق من حياة العملية
    // يمنع تسجيل خانة عشوائية بدلاً من العملية المقصودة، ويمنع منح صلاحية لخانة ميتة/فارغة
    let tasks = crate::sched::tasks_ptr();
    let target_slot = match (*tasks).iter().position(|t| {
        t.as_ref().map_or(false, |task| {
            task.pid == target_pid
                && task.state != crate::sched::task::TaskState::Exited
                && task.state != crate::sched::task::TaskState::Dead
        })
    }) {
        Some(s) => s,
        None    => return u64::MAX, // العملية غير موجودة أو ميتة
    };

    if obj.grant_slot(target_slot) { 0 } else { u64::MAX }
}

/// SYS_SHM_UNMAP(handle, caller_slot, caller_cr3) → 0 | u64::MAX
///
/// P43-fix: يبحث عن سجل CR3 المستدعي في مصفوفة الربط، ثم يفك ربط صفحاته
/// بشكل مستقل دون المساس بأرباط العمليات الأخرى.
/// فحص الملكية: المالك (owner_slot) أو أي عملية لها سجل في mappings[].
pub unsafe fn sys_shm_unmap(handle: u64, caller_slot: usize, caller_cr3: u64) -> u64 {
    let h = handle as usize;
    if h >= MAX_SHM_OBJECTS { return u64::MAX; }

    let mut table = SHM_TABLE.lock();
    let obj = &mut table.objects[h];
    if !obj.valid { return u64::MAX; }

    // فحص الصلاحية: المالك أو عملية مسجّلة في مصفوفة الربط
    let is_owner  = obj.owner_slot == caller_slot;
    let is_mapper = caller_cr3 != 0 && obj.find_mapping_by_cr3(caller_cr3).is_some();
    if !is_owner && !is_mapper { return u64::MAX; } // EACCES

    // P43-fix: فك ربط صفحات المستدعي فقط عبر سجله المستقل
    // P112-fix: إنقاص ref_count فقط إذا كان للمستدعي سجل ربط حقيقي (remove_mapping نجح).
    // إذا كان المالك يستدعي sys_shm_unmap دون أن يكون قد ربط الكائن في فضاء عنوانه،
    // فلا يجوز له إنقاص عداد مراجع الضيوف → يمنع تحرير إطارات لا يزال الضيوف يستخدمونها (UAF/Double Free).
    let did_unmap = if caller_cr3 != 0 {
        if let Some((cr3, virt_base)) = obj.remove_mapping(caller_cr3) {
            for i in 0..obj.page_count {
                let virt = virt_base + (i * PAGE_SIZE) as u64;
                unmap_page_in(cr3, virt);
            }
            true // ربط حقيقي أُزيل → يُعدّ كمرجع
        } else {
            false // المستدعي لم يربط الكائن → لا تلمس ref_count
        }
    } else {
        false
    };

    if did_unmap && obj.ref_count > 0 { obj.ref_count -= 1; }

    if obj.ref_count == 0 {
        // آخر مرجع — نصفّر الإطارات ونحررها
        for i in 0..obj.page_count {
            if obj.frames[i] != 0 {
                // تصفير الإطار الفيزيائي قبل التحرير لمنع تسريب بيانات العمليات السابقة
                core::ptr::write_bytes(obj.frames[i] as *mut u8, 0, PAGE_SIZE);
                crate::mm::dealloc_frame(obj.frames[i]);
                obj.frames[i] = 0;
            }
        }
        *obj = ShmObject::empty();
    }
    0
}

/// P34+P43-fix: تنظيف SHM عند موت عملية — يُستدعى من reap_dead_task قبل free_user_address_space
///
/// يُعالج حالتين باستخدام مصفوفة الربط المستقلة (P43):
/// 1. slot هو المالك: ref_count--, إذا وصل لـ 0 → حرّر الإطارات
/// 2. slot هو مستخدم (يملكه غيره): فك الربط من فضاء العنوان فقط + ref_count--
///
/// الاستدعاء قبل free_user_address_space يضمن أن PTEs لصفحات SHM تُصفَّر أولاً،
/// فلا تحررها free_user_address_space بشكل أعمى (Double-Free Prevention).
pub unsafe fn reap_task_shm(slot: usize) {
    // جلب CR3 للعملية الميتة قبل قفل الجدول
    let aspace: u64 = {
        let tasks = crate::sched::tasks_ptr();
        (*tasks)[slot].as_ref().map_or(0, |t| t.aspace_root)
    };

    let mut table = SHM_TABLE.lock();
    for obj in table.objects.iter_mut() {
        if !obj.valid { continue; }

        // هل للعملية الميتة سجل ربط في هذا الكائن؟
        let mapping = if aspace != 0 { obj.remove_mapping(aspace) } else { None };
        // P53-fix: سحب أي منح كانت للعملية الميتة (لو كانت ضيفاً مُمنَحاً)
        obj.revoke_grant(slot);

        if obj.owner_slot == slot {
            // الحالة 1: slot هو المالك
            // فك الربط من mappings[] أولاً لمنع free_user_address_space من تحرير الإطارات
            if let Some((cr3, virt_base)) = mapping {
                for i in 0..obj.page_count {
                    let virt = virt_base + (i * crate::mm::PAGE_SIZE) as u64;
                    crate::mm::vmm::unmap_page_in(cr3, virt);
                }
                // P94-fix: نُنقص ref_count فقط إذا كان المالك قد ربط الذاكرة فعلاً (mapping.is_some())
                // إذا لم يستدعِ المالك sys_shm_map قط (mapping.is_none):
                //   ref_count يمثّل عدد الضيوف المرتبطين → لا نُنقصه → الإطارات تبقى صالحة للضيوف.
                if obj.ref_count > 0 { obj.ref_count -= 1; }
            }
            // إذا كان ref_count وصل لصفر (بعد الإنقاص أعلاه، أو لم يكن هناك ضيوف أصلاً):
            // تحرير الإطارات الفيزيائية وإعادة تهيئة الكائن
            if obj.ref_count == 0 {
                for i in 0..obj.page_count {
                    if obj.frames[i] != 0 {
                        crate::mm::dealloc_frame(obj.frames[i]);
                        obj.frames[i] = 0;
                    }
                }
                *obj = ShmObject::empty();
            }
        } else if let Some((cr3, virt_base)) = mapping {
            // الحالة 2: slot هو مستخدم (يملكه غيره) — فك الربط + ref_count--
            for i in 0..obj.page_count {
                let virt = virt_base + (i * crate::mm::PAGE_SIZE) as u64;
                crate::mm::vmm::unmap_page_in(cr3, virt);
            }
            if obj.ref_count > 0 { obj.ref_count -= 1; }
            // P147-fix: إذا وصل ref_count=0 والمالك ميت (owner_slot != slot أي المالك سبق وخرج)،
            // نحرر الإطارات الفيزيائية ونُعيد تهيئة الخانة.
            // بدون هذا: الإطارات وخانة SHM_TABLE تبقى مسربة للأبد رغم موت الجميع.
            if obj.ref_count == 0 {
                // تحقق أن المالك ليس حياً (إذا كان حياً سيُحرر لاحقاً بنفسه عبر reap الخاص به)
                let owner_alive = {
                    let tasks = crate::sched::tasks_ptr();
                    (*tasks)[obj.owner_slot].as_ref().map_or(false, |t| {
                        t.state != crate::sched::task::TaskState::Exited
                            && t.state != crate::sched::task::TaskState::Dead
                    })
                };
                if !owner_alive {
                    // المالك ميت وآخر ضيف خرج — حرّر الإطارات وأعد الخانة
                    for i in 0..obj.page_count {
                        if obj.frames[i] != 0 {
                            crate::mm::dealloc_frame(obj.frames[i]);
                            obj.frames[i] = 0;
                        }
                    }
                    *obj = ShmObject::empty();
                }
            }
        }
    }
}
