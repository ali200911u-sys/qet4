/*
 * SPDX-License-Identifier: LicenseRef-Custom
 * Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
 * Qet4 Microkernel — View-Only Transparency License.
 */

/* boot/linker.ld — UEFI Kernel Linker Script
 *
 * النواة تُحمَّل من UEFI Bootloader عند العنوان الفيزيائي 1MB (0x100000).
 * تُجمَّع ملفان ASM إضافيان وتُربطان هنا:
 *   boot/x86_64/syscall_entry.asm   — معالج SYSCALL/SYSRET
 *   boot/x86_64/context_switch.asm  — تبديل سياق العمليات
 */


ENTRY(kernel_main_uefi)

SECTIONS {
    . = 1M;   /* 0x100000 — يجب أن يطابق AllocateType::Address في bootloader/src/elf.rs */

    .text : ALIGN(4096) {
        *(.text .text.*)
    }

    .rodata : ALIGN(4096) {
        *(.rodata .rodata.*)
    }

    .data : ALIGN(4096) {
        *(.data .data.*)
    }

    .bss : ALIGN(4096) {
        _bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(4096);
        _bss_end = .;
    }

    /DISCARD/ : {
        *(.eh_frame)
        *(.note .note.*)
    }
}
