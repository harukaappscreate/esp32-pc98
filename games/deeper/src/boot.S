/* PC-9821 IDE boot sector for DEEPER (loaded at 1FE0:0000 by HLE BIOS).
 * Switches directly to 32-bit flat protected mode, reads game.bin from
 * LBA 1..N via PC-98 IDE PIO (0x640..0x64E) to 0x0010_0000, and jumps there.
 * Copyright (c) 2026 haruka_apps. MIT License. */
.intel_syntax noprefix
.text
.code16
.global _boot_start

_boot_start:
    jmp short start_real
    nop
    nop
    .ascii "IPL1"           /* PC-98 IPL1 signature at bytes 4..8 */

    .org 0x0010
sector_count:
    .long 0                 /* Patched by tools/mkdisk98.py (number of 512B sectors) */

    .org 0x0018
gdt_table:
    .quad 0x0000000000000000  /* 0x00: Null */
    .quad 0x00CF9A000000FFFF  /* 0x08: Ring 0 32-bit flat code */
    .quad 0x00CF92000000FFFF  /* 0x10: Ring 0 32-bit flat data */

gdtr_desc:
    .word 23
    .long 0x0001FE18        /* 0x1FE00 + 0x18 */

start_real:
    cli
    xor ax, ax
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov sp, 0x7C00

    /* Enable A20 line (PC-98 port 0xF2 write). */
    out 0xF2, al

    /* Disable interrupts on PIC while loading kernel/game. */
    mov al, 0xFF
    out 0x02, al
    out 0x0A, al

    /* Load flat 32-bit GDT at 0x1FE18 and enter protected mode. */
    push 0x1FE0
    pop ds
    lgdt [0x0028 - 0x0010 + 0x0018]  /* offset of gdtr_desc = 0x0030 */

    mov eax, cr0
    or eax, 1
    mov cr0, eax

    /* Far jump to 32-bit loader stub inside this boot sector (0x1FE00 + pm_entry). */
    .byte 0x66, 0xEA
    .long 0x0001FE00 + (pm_entry - _boot_start)
    .word 0x0008

.code32
pm_entry:
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov esp, 0x00090000

    /* Disable IDE IRQ (DevCtrl.nIEN = 1). */
    mov dx, 0x074C
    mov al, 0x02
    out dx, al

    /* Read sector_count sectors starting at LBA 1 into 0x0010_0000. */
    mov esi, DWORD PTR [0x0001FE10]
    mov ebx, 1              /* current LBA */
    mov edi, 0x00100000     /* destination in extended RAM */
    cld

read_loop:
    test esi, esi
    jz load_done

    /* Pick chunk size: min(esi, 128) sectors per command. */
    mov ecx, esi
    cmp ecx, 128
    jbe 1f
    mov ecx, 128
1:
    push ecx                /* save chunk sectors */

    /* Program LBA28 task file. */
    mov dx, 0x0644
    mov al, cl
    out dx, al              /* sector count */

    mov dx, 0x0646
    mov eax, ebx
    out dx, al              /* LBA0 */

    mov dx, 0x0648
    mov eax, ebx
    shr eax, 8
    out dx, al              /* LBA1 */

    mov dx, 0x064A
    mov eax, ebx
    shr eax, 16
    out dx, al              /* LBA2 */

    mov dx, 0x064C
    mov eax, ebx
    shr eax, 24
    and al, 0x0F
    or al, 0xE0             /* LBA mode, drive 0 */
    out dx, al

    mov dx, 0x064E
    mov al, 0x20            /* READ SECTORS */
    out dx, al

    /* Read chunk * 256 16-bit words from port 0x640 into EDI. */
    mov eax, ecx
    shl eax, 8
    mov ecx, eax
    mov dx, 0x0640
    rep insw

    pop ecx
    add ebx, ecx
    sub esi, ecx
    jmp read_loop

load_done:
    mov eax, 0x00100000
    jmp eax

    .org 510
    .word 0xAA55
