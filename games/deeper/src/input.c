/* DEEPER - PC-98 8251A keyboard IRQ1 input handler.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"

static volatile u8 key_down[128];
static volatile u8 tap[7];

static void press(int bit) {
    tap[bit] = 6;
}

void pc98_kbd_irq(void) {
    u8 raw = inb(0x41);
    u8 down = (u8)((raw & 0x80) == 0);
    u8 code = (u8)(raw & 0x7F);
    key_down[code] = down;

    if (!down) return;
    switch (code) {
    case 0x3A: case 0x11: press(0); break; /* Up, W */
    case 0x3D: case 0x1E: press(1); break; /* Down, S */
    case 0x3B: case 0x1D: press(2); break; /* Left, A */
    case 0x3C: case 0x1F: press(3); break; /* Right, D */
    case 0x29: case 0x2A: press(4); break; /* Z, X */
    case 0x34: case 0x1C: press(4); press(5); break; /* Space, Enter */
    case 0x20: tap[6] = 1; break;          /* F */
    }
}

u16 input(void) {
    u16 b = 0;
    int i;
    if (key_down[0x3A] || key_down[0x11]) b |= IN_UP;
    if (key_down[0x3D] || key_down[0x1E]) b |= IN_DOWN;
    if (key_down[0x3B] || key_down[0x1D]) b |= IN_LEFT;
    if (key_down[0x3C] || key_down[0x1F]) b |= IN_RIGHT;
    if (key_down[0x29] || key_down[0x2A] || key_down[0x34]) b |= IN_FIRE;
    if (key_down[0x34] || key_down[0x1C]) b |= IN_START;
    for (i = 0; i < 7; i++) {
        if (tap[i]) {
            tap[i]--;
            b |= (u16)(1 << i);
        }
    }
    return b;
}
