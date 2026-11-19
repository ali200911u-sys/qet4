// SPDX-License-Identifier: LicenseRef-Custom
// Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
// Qet4 Microkernel — View-Only Transparency License.

#![allow(dead_code, unused_imports, unused_variables, unused_mut, unused_unsafe, static_mut_refs)]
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

static mut PML4:      PageTable = PageTable::zero();
static mut PDPT_LOW:  PageTable = PageTable::zero(); // أول 512GB
static mut PD_ID0:    PageTable = PageTable::zero(); // 0x0000_0000 - 0x4000_0000
static mut PD_ID1:    PageTable = PageTable::zero(); // 0x4000_0000 - 0x8000_0000  ← P9
static mut PD_USER:   PageTable = PageTable::zero(); // 0x8000_0000 - 0xC000_0000
static mut PD_FB:     PageTable = PageTable::zero(); // 0xE000_0000 - 0xF000_0000
static mut PDPT_HEAP: PageTable = PageTable::zero(); // للـ heap
static mut PD_HEAP:   PageTable = PageTable::zero(); // 0x4444_4444_0000

const PRES: u64 = 1 << 0;
const WRIT: u64 = 1 << 1;
const HUGE: u64 = 1 << 7; // 2MB pages
const PWT:  u64 = 1 << 3;
const PCD:  u64 = 1 << 4;

/// إنشاء page tables جديدة (writable) بديلاً عن UEFI read-only tables
unsafe fn setup_page_tables() {
    // [A] PD_ID0: identity map 0x0 → 0x4000_0000 بصفحات 2MB
    // P101-fix: إضافة بت WRIT لصفحة 0x0–0x1FFFFF أثناء مرحلة الإقلاع
    // السبب: دالة init_smp() تكتب كود الـ Trampoline في 0x8000 و CR3/GDT في 0x9000-0x9028.
    // جميع هذه العناوين داخل أول 2MB → يجب أن تكون قابلة للكتابة وقت نسخ الـ Trampoline.
    // CR0.WP=1 (Write Protect في Long Mode) يُطلق #PF(Write) على أي كتابة في صفحة بدون WRIT.
    // ملاحظة P33: الحماية من Null Pointer تُطبَّق لاحقاً بعد إكمال SMP boot، أو بالفحص البرمجي.
    PD_ID0.0[0] = 0u64 | PRES | WRIT | HUGE; // 0x0–0x1FFFFF: موجودة + قابلة للكتابة (SMP trampoline)
    for i in 1..512usize {
        PD_ID0.0[i] = ((i as u64) << 21) | PRES | WRIT | HUGE;
    }

    // [A2] PD_ID1: identity map 0x4000_0000 → 0x8000_0000 بصفحات 2MB (إصلاح P9)
    // يُغطي RAM فوق 1GB — بدونه phys as *mut يكسر لأي إطار فوق 0x4000_0000
    for i in 0..512usize {
        PD_ID1.0[i] = (0x4000_0000u64 + ((i as u64) << 21)) | PRES | WRIT | HUGE;
    }

    // [B] PD_USER: identity map 0x8000_0000 → 0xC000_0000
    for i in 0..512usize {
        PD_USER.0[i] = (0x8000_0000u64 + ((i as u64) << 21)) | PRES | WRIT | HUGE;
    }

    // [C] PD_FB: تُترك فارغة — يتم تعيينها ديناميكياً بواسطة apply_framebuffer_map
    // P160-fix: الملء المسبق بصفحات 2MB ضخمة (HUGE) يتعارض مع map_page_in التي
    // تكتب PTEs داخل mmap_page_in التي تكتب PTEs داخل ذاكرة الشاشة الفيزيائية مباشرة
    // (ensure_table تعيد عنوان VRAM بدلاً من جدول صفحات حقيقي).
    // الحل: نترك PD_FB فارغاً — apply_framebuffer_map تُنشئ جداول 4KB صحيحة.
    // PD_FB مُصفَّر إلى صفر بحكم أنه static في BSS.

    // [D] PD_HEAP: entry أولى للـ kernel heap
    PD_HEAP.0[0] = 0x5000_0000u64 | PRES | WRIT | HUGE;

    // [E] PDPT_LOW: يُشير لـ PD_ID0 (entry 0) و PD_ID1 (entry 1) و PD_USER (entry 2) و PD_FB (entry 3)
    PDPT_LOW.0[0] = (PD_ID0.0.as_ptr()  as u64) | PRES | WRIT;
    PDPT_LOW.0[1] = (PD_ID1.0.as_ptr()  as u64) | PRES | WRIT; // P9: 1-2GB
    PDPT_LOW.0[2] = (PD_USER.0.as_ptr() as u64) | PRES | WRIT;
    PDPT_LOW.0[3] = (PD_FB.0.as_ptr()   as u64) | PRES | WRIT;

    // [F] PDPT_HEAP: 0x4444_4444_0000 → bits[38:30] = 273
    PDPT_HEAP.0[273] = (PD_HEAP.0.as_ptr() as u64) | PRES | WRIT;

    // [G] PML4: [0]=PDPT_LOW, [0x88]=PDPT_HEAP
    PML4.0[0]    = (PDPT_LOW.0.as_ptr()  as u64) | PRES | WRIT;
    PML4.0[0x88] = (PDPT_HEAP.0.as_ptr() as u64) | PRES | WRIT;

    // [H] تحميل CR3
    core::arch::asm!(
        "mov cr3, {}",
        in(reg) PML4.0.as_ptr() as u64,
        options(nostack, preserves_flags),
    );
}

/// نقطة الدخول من UEFI Bootloader
///
/// System V ABI: rdi = boot_ptr
#[no_mangle]
pub unsafe extern "C" fn kernel_main_uefi(boot_ptr: *const BootInfo) -> ! {
    // [0] تفعيل SSE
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

    if boot_ptr.is_null() {
        loop { core::arch::asm!("cli; hlt"); }
    }

    // [1] إنشاء page tables جديدة قبل kernel_main
    // vmm.rs تحتاج جداول قابلة للكتابة — UEFI tables كانت read-only
    setup_page_tables();

    let boot = &*boot_ptr;
    crate::kernel_main(boot)
}

