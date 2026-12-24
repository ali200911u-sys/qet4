/*
 * SPDX-License-Identifier: LicenseRef-Custom
 * Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
 * Qet4 Microkernel — View-Only Transparency License.
 */

/* boot/linker.ld — UEFI Kernel Linker Script (Higher-Half + PIE)
 *
 * النواة تُبنى كـ PIE (Position-Independent Executable / ET_DYN).
 * "relocation-model": "pic" في x86_64-qet4.json.
 *
 * عنوان الربط الافتراضي (VMA) = KERNEL_VIRT_BASE = 0xFFFF_FF80_0000_0000:
 *   - يقع في PML4[511] → PDPT_KERN[0] → النصف العلوي الكانوني.
 *   - رموز الكود كـ rip-relative → لا مطلق.
 *   - جداول Global تُولّد relocations (R_X86_64_RELATIVE في .rela.dyn).
 *   - البوتلودر يحمّل الكرنل في موقع فيزيائي = KASLR_BASE + slide
 *     ثم يُطبّق R_X86_64_RELATIVE:
 *       *ptr = (virt_base - vaddr_min) + r_addend
 *       حيث virt_base = KERNEL_VIRT_BASE + kaslr_slide
 *
 * الرموز المُصدَّرة للبوتلودر:
 *   _kernel_start  : أول بايت (= KERNEL_VIRT_BASE في الملف)
 *   _kernel_end    : آخر بايت + 1 (نهاية BSS)
 *   _rela_start    : بداية .rela.dyn
 *   _rela_end      : نهاية .rela.dyn
 *
 * ملاحظة: KERNEL_VIRT_BASE = 0xFFFF_FF80_0000_0000 ثابت في abi/src/layout.rs
 * البوتلودر يُضيف slide عشوائي ≥ 0 (على العنوان الفيزيائي فقط).
 * التعديل هنا لا يُكسر PIE — المترجم ينتج كود rip-relative بمعزل عن VMA.
 */

ENTRY(kernel_main_uefi)

/* عنوان الربط الافتراضي = KERNEL_VIRT_BASE (PML4[511]) */
KERNEL_VIRT_BASE = 0xFFFFFF8000000000;

SECTIONS {
    /* Higher-Half: نبدأ من KERNEL_VIRT_BASE — البوتلودر يحدد موقع التحميل الفيزيائي */
    . = KERNEL_VIRT_BASE;

    _kernel_start = .;

    .text : ALIGN(4096) {
        *(.text .text.*)
    }

    .rodata : ALIGN(4096) {
        *(.rodata .rodata.*)
    }

    /*
     * .rela.dyn — جدول R_X86_64_RELATIVE relocations
     * البوتلودر يمشي على هذا القسم بعد التحميل ليُصحّح المؤشرات الثابتة.
     * كل مدخل = Elf64Rela: { r_offset: u64, r_info: u64, r_addend: i64 } = 24 bytes
     */
    .rela.dyn : ALIGN(8) {
        _rela_start = .;
        *(.rela .rela.*)
        _rela_end = .;
    }

    .data : ALIGN(4096) {
        *(.data .data.*)
    }

    /*
     * .got + .got.plt — Global Offset Table
     * في PIE، .got يُولّد R_X86_64_RELATIVE entries في .rela.dyn
     */
    .got : ALIGN(8) {
        *(.got .got.*)
    }

    .got.plt : ALIGN(8) {
        *(.got.plt)
    }

    /*
     * .dynamic — PT_DYNAMIC segment يُبنى منه البوتلودر مؤشر .rela.dyn.
     * [Issue-1 Fix]: يُدرَج قبل .bss (NOBITS) لأن NOBITS يجب أن يكون آخر
     * قسم في PT_LOAD — أي قسم PROGBITS بعد NOBITS يُجبر الرابط على فتح
     * PT_LOAD جديد أو توسيع حجم الملف بشكل غير صحيح.
     * البوتلودر يقرأ PT_DYNAMIC من الملف مباشرة (p_offset) لاستخراج DT_RELA.
     */
    .dynamic : ALIGN(8) {
        *(.dynamic)
    }

    .bss : ALIGN(4096) {
        _bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(4096);
        _bss_end = .;
    }

    _kernel_end = .;

    /*
     * .dynstr و .dynsym — جداول الرموز الديناميكية.
     * في bare-metal نُهمل هذه لأن البوتلودر يعتمد على .rela.dyn + PT_DYNAMIC فقط.
     */
    /DISCARD/ : {
        *(.eh_frame)
        *(.note .note.*)
        /* *(.dynamic) — تُبقى في .dynamic section أعلاه */
        *(.dynsym)
        *(.dynstr)
        *(.hash)
        *(.gnu.hash)
        *(.interp)         /* لا dynamic linker في bare-metal */
    }
}
