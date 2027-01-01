/* PC-9821 PEGC 256-color hardware definitions for DEEPER.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#ifndef PC98_H
#define PC98_H

typedef unsigned char u8;
typedef signed char s8;
typedef unsigned short u16;
typedef signed short s16;
typedef unsigned long u32;
typedef signed long s32;

#define NOINLINE __attribute__((noinline))

static inline s32 muls16(s16 a, s16 b) {
    return (s32)a * (s32)b;
}

static inline void outb(u16 port, u8 val) {
    __asm__ volatile("outb %0, %1" : : "a"(val), "Nd"(port));
}

static inline u8 inb(u16 port) {
    u8 val;
    __asm__ volatile("inb %1, %0" : "=a"(val) : "Nd"(port));
    return val;
}

static inline void cli(void) {
    __asm__ volatile("cli" : : : "memory");
}

static inline void sti(void) {
    __asm__ volatile("sti" : : : "memory");
}

static inline void hlt(void) {
    __asm__ volatile("hlt" : : : "memory");
}

/* Shadow X68000-format palettes (G5R5B5I) synced to PEGC 8-bit RGB ports. */
extern u16 GR_PAL[256];
extern u16 TX_PAL[256];

/* Offscreen 8-bit packed pixel buffers for PC-9821 compositor. */
extern u16 pc98_picture[512 * 512];

void pc98_irq_init(void);
void pc98_kbd_irq(void);

#endif
