// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

/// # arch/x86_64/boot.rs — نقطة دخول UEFI للنواة
///
/// يُستدعى من inline asm في البوتلودر (bootloader/src/main.rs).
/// البوتلودر يبني BootInfo كاملاً ويمرر مؤشرها في rdi.

use crate::hal::boot::BootInfo;

// ── Static Page Tables (قبل الـ heap) ─────────────────────────────────────
//
// UEFI يُنشئ page tables خاصة به وهي read-only بالنسبة للكرنل.
// نُنشئ جداول جديدة كاملة قبل kernel_main حتى تستطيع vmm.rs الكتابة فيها.
//
// المناطق المُعيَّنة (identity map كلها):
//   0x0000_0000 → 0x4000_0000  (1GB)  ← كرنل + UEFI mem + mmap buffers
//   0x4000_0000 → 0x8000_0000  (1GB)  ← إصلاح P9: تغطية RAM فوق 1GB
//   0x8000_0000 → 0xC000_0000  (1GB)  ← user space + kernel stacks
//   0xE000_0000 → 0xF000_0000  (256MB) ← framebuffer (write-through)
//   0x4444_4444_0000 → +2MB   ← kernel heap (سيُوسَّع بـ alloc_frame)

#[repr(C, align(4096))]
struct PageTable([u64; 512]);
impl PageTable {
    const fn zero() -> Self { Self([0u64; 512]) }
}

static PML4:      crate::sync::SyncCell<PageTable> = crate::sync::SyncCell::new(PageTable::zero());
static PDPT_LOW:  crate::sync::SyncCell<PageTable> = crate::sync::SyncCell::new(PageTable::zero()); // أول 512GB
static PD_ID0:    crate::sync::SyncCell<PageTable> = crate::sync::SyncCell::new(PageTable::zero()); // 0x0000_0000 - 0x4000_0000
static PD_ID1:    crate::sync::SyncCell<PageTable> = crate::sync::SyncCell::new(PageTable::zero()); // 0x4000_0000 - 0x8000_0000
static PD_USER:   crate::sync::SyncCell<PageTable> = crate::sync::SyncCell::new(PageTable::zero()); // 0x8000_0000 - 0xC000_0000
static PD_MMIO3G: crate::sync::SyncCell<PageTable> = crate::sync::SyncCell::new(PageTable::zero()); // 0xC000_0000 - 0xFFFF_FFFF (LAPIC/IOAPIC)

// Req #1 + Section 4: Higher-Half Kernel Window — PML4[511] + PML4[256] (DPM)
// PML4[511] يُنسخ لكل CR3 جديد → الكرنل والـ FB والـ Heap ومكدسات النواة كلها في النصف العلوي
static PDPT_KERN:   crate::sync::SyncCell<PageTable> = crate::sync::SyncCell::new(PageTable::zero()); // PML4[511]
static PD_FB:       crate::sync::SyncCell<PageTable> = crate::sync::SyncCell::new(PageTable::zero()); // PDPT_KERN[448] (0xFFFF_FFF0_0000_0000)
static PD_HEAP:     crate::sync::SyncCell<PageTable> = crate::sync::SyncCell::new(PageTable::zero()); // PDPT_KERN[452] (0xFFFF_FFF1_0000_0000)
static PD_KSTACK:   crate::sync::SyncCell<PageTable> = crate::sync::SyncCell::new(PageTable::zero()); // PDPT_KERN[510] (0xFFFF_FFFF_8000_0000)
static PDPT_DPM:    crate::sync::SyncCell<PageTable> = crate::sync::SyncCell::new(PageTable::zero()); // PML4[256]: DPM PDPT (يُعين أول 512GB)
static PD_DPM_FALLBACK: crate::sync::SyncCell<[PageTable; 4]> =
    crate::sync::SyncCell::new([
        PageTable::zero(),
        PageTable::zero(),
        PageTable::zero(),
        PageTable::zero(),
    ]);

const PRES: u64 = 1 << 0;
const WRIT: u64 = 1 << 1;
const HUGE: u64 = 1 << 7; // 2MB pages

static HAS_1GB_PAGES: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// هل المعالج يدعم صفحات 1GB ضخمة (PDPE1GB)
#[inline(always)]
pub fn has_1gb_pages() -> bool {
    HAS_1GB_PAGES.load(core::sync::atomic::Ordering::Relaxed)
}

/// فحص دعم المعالج لصفحات 1GB (PDPE1GB) عبر CPUID.80000001H:EDX[26]
/// حفظ واستعادة ebx عبر مسجل مؤقت بدون تعديل المكدس (push/pop) تفادياً لـ UB
unsafe fn cpu_has_1gb_pages() -> bool {
    let max_ext: u32;
    let edx: u32;
    core::arch::asm!(
        "mov {tmp:e}, ebx",
        "cpuid",
        "mov ebx, {tmp:e}",
        inout("eax") 0x8000_0000u32 => max_ext,
        lateout("ecx") _,
        lateout("edx") _,
        tmp = out(reg) _,
        options(preserves_flags),
    );
    if max_ext < 0x8000_0001 {
        return false;
    }

    core::arch::asm!(
        "mov {tmp:e}, ebx",
        "cpuid",
        "mov ebx, {tmp:e}",
        inout("eax") 0x8000_0001u32 => _,
        lateout("ecx") _,
        lateout("edx") edx,
        tmp = out(reg) _,
        options(preserves_flags),
    );
    (edx & (1 << 26)) != 0
}

/// إنشاء page tables جديدة (writable) بديلاً عن UEFI read-only tables
/// NQ[6]: boot: &BootInfo لتطبيق W^X على قطاعات الكرنل بعد تحميل CR3
unsafe fn setup_page_tables(boot: &BootInfo) {
    // [Issue-1 Fix]: الـ statics موجودة في النصف العلوي (VMA = 0xFFFF_FF80_...).
    // CR3 ومداخل جداول الصفحات يستلزمان عناوين **فيزيائية** خالصة.
    // نحسب الإزاحة: virt_to_phys_off = kernel_virt_base - kernel_phys_base
    // ثم كل عنوان افتراضي → فيزيائي = virt - virt_to_phys_off
    //
    // إذا كان kernel_virt_base == 0 (ET_EXEC أو اختبار) نعامل الـ statics كفيزيائية.
    let virt_to_phys_off: u64 = if boot.kernel_virt_base != 0 && boot.kernel_phys_base != 0 {
        boot.kernel_virt_base.wrapping_sub(boot.kernel_phys_base)
    } else {
        0
    };

    // ماكرو مساعد: تحويل مؤشر static (VMA) → عنوان فيزيائي لمداخل الجداول
    // SAFETY: الإزاحة محسوبة من BootInfo — صحيحة لكل statics في هذه الوحدة
    macro_rules! phys_of {
        ($ptr:expr) => {
            ($ptr as u64).wrapping_sub(virt_to_phys_off)
        };
    }

    let pml4 = &mut *PML4.get();
    let pdpt_low = &mut *PDPT_LOW.get();
    let pd_id0 = &mut *PD_ID0.get();
    let pd_id1 = &mut *PD_ID1.get();
    let pd_user = &mut *PD_USER.get();
    let pd_mmio3g = &*PD_MMIO3G.get();
    let pd_fb = &*PD_FB.get();
    let pd_heap = &*PD_HEAP.get();
    let pdpt_kern = &mut *PDPT_KERN.get();
    let pd_kstack = &*PD_KSTACK.get();
    let pdpt_dpm = &mut *PDPT_DPM.get();
    let pd_dpm_fallback = &mut *PD_DPM_FALLBACK.get();

    // [A] PD_ID0: identity map 0x0 → 0x4000_0000 بصفحات 2MB
    pd_id0.0[0] = 0u64 | PRES | WRIT | HUGE; // 0x0–0x1FFFFF: SMP trampoline مؤقتاً ثم Null Guard
    for i in 1..512usize {
        pd_id0.0[i] = ((i as u64) << 21) | PRES | WRIT | HUGE;
    }

    // [A2] PD_ID1: identity map 0x4000_0000 → 0x8000_0000 بصفحات 2MB
    for i in 0..512usize {
        pd_id1.0[i] = (0x4000_0000u64 + ((i as u64) << 21)) | PRES | WRIT | HUGE;
    }

    // [B] PD_USER: identity map 0x8000_0000 → 0xC000_0000 أثناء الإقلاع فقط
    for i in 0..512usize {
        pd_user.0[i] = (0x8000_0000u64 + ((i as u64) << 21)) | PRES | WRIT | HUGE;
    }

    // [C] PD_MMIO3G: تُترك فارغة لتعيين LAPIC/IOAPIC في 0xFEC0_0000..0xFEE0_0000
    // [D] PD_FB و PD_HEAP: تُترك فارغة وتُربط بصفحات 4KB ضمن PDPT_KERN في النصف العلوي

    // [E] PDPT_LOW: يُشير لـ PD_ID0/PD_ID1/PD_USER/PD_MMIO3G بعناوين فيزيائية
    pdpt_low.0[0] = phys_of!(pd_id0.0.as_ptr())    | PRES | WRIT;
    pdpt_low.0[1] = phys_of!(pd_id1.0.as_ptr())    | PRES | WRIT;
    pdpt_low.0[2] = phys_of!(pd_user.0.as_ptr())   | PRES | WRIT;
    pdpt_low.0[3] = phys_of!(pd_mmio3g.0.as_ptr()) | PRES | WRIT;

    // [G] PML4: مداخل بعناوين فيزيائية (0 = Low/User, 256 = DPM, 511 = Higher-Half Kernel Window)
    pml4.0[0] = phys_of!(pdpt_low.0.as_ptr()) | PRES | WRIT;

    // [G2] PML4[256] → PDPT_DPM: خريطة فيزيائية مباشرة DPM
    let has_1gb = cpu_has_1gb_pages();
    HAS_1GB_PAGES.store(has_1gb, core::sync::atomic::Ordering::Release);
    if has_1gb {
        for i in 0usize..512 {
            pdpt_dpm.0[i] = ((i as u64) << 30) | PRES | WRIT | HUGE;
        }
    } else {
        for gb in 0usize..4 {
            for entry in 0usize..512 {
                let phys = ((gb as u64) * 0x4000_0000) + ((entry as u64) << 21);
                pd_dpm_fallback[gb].0[entry] = phys | PRES | WRIT | HUGE;
            }
            pdpt_dpm.0[gb] = phys_of!(pd_dpm_fallback[gb].0.as_ptr()) | PRES | WRIT;
        }
        for i in 4usize..512 {
            pdpt_dpm.0[i] = 0;
        }
    }
    pml4.0[256] = phys_of!(pdpt_dpm.0.as_ptr()) | PRES | WRIT;

    // [G3] PML4[511] → PDPT_KERN: نافذة النواة المشتركة
    //   PDPT_KERN[448] → PD_FB     (0xFFFF_FFF0_0000_0000)
    //   PDPT_KERN[452] → PD_HEAP   (0xFFFF_FFF1_0000_0000)
    //   PDPT_KERN[510] → PD_KSTACK (0xFFFF_FFFF_8000_0000)
    pdpt_kern.0[448] = phys_of!(pd_fb.0.as_ptr())     | PRES | WRIT;
    pdpt_kern.0[452] = phys_of!(pd_heap.0.as_ptr())   | PRES | WRIT;
    pdpt_kern.0[510] = phys_of!(pd_kstack.0.as_ptr()) | PRES | WRIT;
    pml4.0[511] = phys_of!(pdpt_kern.0.as_ptr()) | PRES | WRIT;

    // [G4] دمج PDPT_KERN من البوتلودر (خرائط 4KB W^X للكرنل)
    // [Issue-1 Fix]: boot.kernel_pml4 عنوان فيزيائي.
    // هذا الكود يُنفَّذ قبل تحميل CR3 الجديد (السطر 207)، لذا CR3 القديم من البوتلودر
    // ما زال نشطاً مع Identity Map (PML4[0]) → يمكن قراءة العنوان الفيزيائي مباشرة.
    // نستخدم phys_to_virt (DPM) للاتساق والوضوح، لكن يبقى صالحاً حتى لو كانت Identity Map.
    if boot.kernel_pml4 != 0 {
        // استخدام phys_to_virt (= KERNEL_DPM_BASE + phys) للوضوح وتجنب الاعتماد على identity
        let bl_pml4_virt = crate::mm::layout::phys_to_virt(boot.kernel_pml4) as *const u64;
        let bl_511  = *bl_pml4_virt.add(511);
        if bl_511 & PRES != 0 {
            // قناع العنوان الفيزيائي: بت NX (bit63) + أعلام PTE (bits[11:0]) محذوفة
            let bl_pdpt_phys = bl_511 & 0x000F_FFFF_FFFF_F000;
            let bl_pdpt = crate::mm::layout::phys_to_virt(bl_pdpt_phys) as *const u64;
            for idx in 0usize..510 {
                let bl_e = *bl_pdpt.add(idx);
                if bl_e & PRES != 0 {
                    pdpt_kern.0[idx] = bl_e;
                }
            }
            // نؤكد أن PML4[511] يشير لـ PDPT_KERN الفيزيائي الخاص بنا (المُدمَج)
            pml4.0[511] = phys_of!(pdpt_kern.0.as_ptr()) | PRES | WRIT;
        }
        crate::serial_log!("[boot] kernel_pml4 from BL: 4KB W^X merged into PDPT_KERN[0..510]\n");
    }

    // [H] تحميل CR3 — يجب أن يكون العنوان **فيزيائياً** خالصاً (بدون أعلام)
    core::arch::asm!(
        "mov cr3, {}",
        in(reg) phys_of!(pml4.0.as_ptr()),
        options(nostack, preserves_flags),
    );

    // [I] W^X 4KB مُطبَّقة من البوتلودر
}

/// Req #24: تفعيل EFER.NXE + CR0.WP — W^X في Ring 0
///
/// EFER.NXE (bit 11): تفعيل بت منع التنفيذ XD/NX في جداول الصفحات
/// CR0.WP  (bit 16): منع النواة من الكتابة في صفحات Read-Only عتادياً
unsafe fn enforce_kernel_wx_and_wp() {
    use core::arch::asm;
    // 1. EFER.NXE
    let mut efer_low: u32;
    let efer_high: u32;
    asm!("rdmsr", in("ecx") 0xC000_0080u32,
         out("eax") efer_low, out("edx") efer_high,
         options(nostack, preserves_flags));
    efer_low |= 1 << 11; // NXE
    asm!("wrmsr", in("ecx") 0xC000_0080u32,
         in("eax") efer_low, in("edx") efer_high,
         options(nostack, preserves_flags));
    // 2. CR0.WP
    let mut cr0: u64;
    asm!("mov {}, cr0", out(reg) cr0, options(nostack, preserves_flags));
    cr0 |= 1 << 16;
    asm!("mov cr0, {}", in(reg) cr0, options(nostack, preserves_flags));
    crate::serial_log!("[boot] EFER.NXE + CR0.WP enforced (W^X active)\n");
}

/// REQ-95: إلغاء ربط صفحة 0x0 (Null Pointer Guard) بعد اكتمال SMP Boot
///
/// يُستدعى من `kernel_main` بعد `init_smp()` حين لم تعد الـ Trampoline مطلوبة.
/// بعد هذا: أي وصول Ring 0 لعنوان NULL يُولّد #PF فوري بدلاً من تعديل BIOS IVT صامتاً.
///
/// # Safety
/// يجب استدعاؤه مرة واحدة فقط بعد إكمال إقلاع جميع الأنوية الثانوية.
pub unsafe fn null_guard_unmap_zero_page() {
    // مسح مدخل الصفحة الأولى 0x0–0x1FFFFF (كانت مُعيَّنة للـ SMP Trampoline)
    // PD_ID0.0[0] = 0 → بت PRESENT=0 → أي وصول لـ 0x0 .. 0x1FFFFF يُطلق #PF
    (*PD_ID0.get()).0[0] = 0u64;
    // إبطال TLB للعنوان 0x0 (وكل صفحة 4KB في أول 2MB عبر invlpg على أحدها)
    core::arch::asm!(
        "invlpg [0]",
        options(nostack, preserves_flags, att_syntax)
    );
    crate::serial_log!("[boot] REQ-95: Null Pointer Guard active — 0x0..0x1FFFFF unmapped\n");
}

/// نقطة الدخول من UEFI Bootloader
///
/// System V ABI: rdi = boot_ptr
#[no_mangle]
pub unsafe extern "C" fn kernel_main_uefi(boot_ptr: *const BootInfo) -> ! {    // [0] تفعيل SSE
    core::arch::asm!(
        "mov rax, cr0",
        "btr rax, 2",
        "bts rax, 1",
        "mov cr0, rax",
        "mov rax, cr4",
        "bts rax, 9",
        "bts rax, 10",
        "mov cr4, rax",
        out("rax") _,
        options(nostack, preserves_flags),
    );
    // Req #24: تفعيل EFER.NXE + CR0.WP (W^X Enforcement)
    enforce_kernel_wx_and_wp();

    if boot_ptr.is_null() {
        loop { core::arch::asm!("cli; hlt"); }
    }

    // [1] إنشاء page tables جديدة قبل kernel_main
    // vmm.rs تحتاج جداول قابلة للكتابة — UEFI tables كانت read-only
    // NQ[6]: تمرير BootInfo لـ W^X enforcement داخل setup_page_tables
    let boot = &*boot_ptr;
    setup_page_tables(boot);

    crate::kernel_main(boot)
}

