/* 32-bit startup & interrupt stubs for a game on PC-9821 (from DEEPER).
 * Copyright (c) 2026 haruka_apps. MIT License. */
.intel_syntax noprefix
.section .text.start,"ax"
.code32
.global _start
.global irq_vsync_stub
.global irq_kbd_stub
.global irq_dummy_stub

.extern __bss_start
.extern __bss_end
.extern main
.extern vsync
.extern pc98_kbd_irq

_start:
    cli
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov fs, ax
    mov gs, ax
    mov ss, ax
    mov esp, 0x00580000

    /* Zero .bss section. */
    lea edi, [__bss_start]
    lea ecx, [__bss_end]
    sub ecx, edi
    shr ecx, 2
    xor eax, eax
    cld
    rep stosd

    call main
1:
    hlt
    jmp 1b

.section .text
irq_vsync_stub:
    pushad
    push ds
    push es
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    call vsync
    /* Re-arm PC-98 VSYNC IRQ2 and send Master PIC non-specific EOI. */
    xor al, al
    out 0x64, al
    mov al, 0x20
    out 0x00, al
    pop es
    pop ds
    popad
    iretd

irq_kbd_stub:
    pushad
    push ds
    push es
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    call pc98_kbd_irq
    mov al, 0x20
    out 0x00, al
    pop es
    pop ds
    popad
    iretd

irq_dummy_stub:
    push eax
    mov al, 0x20
    out 0x00, al
    pop eax
    iretd
