/* Flat 32-bit binary linker script for DEEPER on PC-9821 (linked at 0x0010_0000). */
ENTRY(_start)

SECTIONS {
    . = 0x00100000;

    .text : {
        *(.text.start)
        *(.text*)
    }

    .rodata : ALIGN(16) {
        *(.rodata*)
    }

    .later : ALIGN(16) {
        __later_start = .;
        *(.later*)
        __later_end = .;
    }

    .data : ALIGN(16) {
        *(.data*)
    }

    .bss : ALIGN(16) {
        __bss_start = .;
        *(.bss*)
        *(COMMON)
        . = ALIGN(16);
        __bss_end = .;
    }

    /DISCARD/ : {
        *(.comment)
        *(.eh_frame*)
        *(.note*)
    }
}
