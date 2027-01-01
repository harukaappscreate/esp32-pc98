/* Reads the parts that do not fit into the memory all at once. Copyright (c) 2027 haruka_apps. MIT License. */
#include "game.h"
#include "disk.h"                  /* made by the Makefile: where they are */

static inline void words_in(void *to, u32 n) {
    __asm__ volatile("rep insw" : "+D"(to), "+c"(n) : "d"(0x640) : "memory");
}

void disk_load(int file) {
    u32 at = disk_at[file][0], left = disk_at[file][1];
    u8 *to = BIG;
    while (left) {
        u32 n = left > 128 ? 128 : left, tries = 1000000;
        outb(0x644, (u8)n);
        outb(0x646, (u8)at);
        outb(0x648, (u8)(at >> 8));
        outb(0x64A, (u8)(at >> 16));
        outb(0x64C, (u8)(at >> 24 | 0xE0));
        outb(0x64E, 0x20);
        while ((inb(0x64E) & 0x88) != 0x08 && --tries) {}
        words_in(to, n * 256);
        to += n * 512;
        at += n;
        left -= n;
    }
}
