/*
 * SPDX-License-Identifier: LicenseRef-Custom
 * Copyright (c) 2026 Qtoom (شركة كتوم) & Ameen (المهندس أمين). All rights reserved.
 * Qet4 Microkernel — View-Only Transparency License.
 */

/* Qet4 User Space Linker Script */
/* برامج المستخدم تبدأ من 0x80010000 (slot 1 default) */
/* محمل ELF يقرأ العناوين من program headers فالعنوان هنا هو الافتراضي */

ENTRY(_start)

SECTIONS
{
    . = 0x80010000;

    .text : ALIGN(4096)
    {
        *(.text._start)
        *(.text .text.*)
        *(.ltext .ltext.*)
        . = ALIGN(4096);
    }

    .rodata : ALIGN(4096)
    {
        *(.rodata .rodata.*)
        *(.lrodata .lrodata.*)
        *(.eh_frame_hdr)
        . = ALIGN(4096);
    }

    .data : ALIGN(4096)
    {
        *(.data .data.*)
        *(.ldata .ldata.*)
        . = ALIGN(4096);
    }

    .bss : ALIGN(4096)
    {
        *(.bss .bss.*)
        *(.lbss .lbss.*)
        *(COMMON)
        . = ALIGN(4096);
    }

    /DISCARD/ :
    {
        *(.comment)
        *(.eh_frame)
        *(.note.*)
    }
}
