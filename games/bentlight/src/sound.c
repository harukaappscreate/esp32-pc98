/* Music and effects for the three square waves of the YM2203. One step per vertical blank.
 * Copyright (c) 2027 haruka_apps. MIT License. */
#include "game.h"
#include "music.h"

static struct line { const u8 *at, *from; u8 wait, note, instrument, steps, on; u16 age; } lines[3];
static u8 tempo, beat;
static volatile u8 playing, wanted;
static u8 effect, age;

static void reg(u8 r, u8 v) {
    outb(0x188, r);
    outb(0x18A, v);
}

/* The counter of a note: 124800 Hz / frequency. Octave 9 (C9 = 120), halved for each octave below. */
static u16 period(int note) {
    static const u16 top[12] = {239, 225, 213, 201, 189, 179, 169, 159, 150, 142, 134, 127}; /* C4.. would be / 1 */
    int o = 0;
    u32 p;
    if (note < 12) note = 12;
    while (note >= 12) note -= 12, o++;
    p = (u32)top[note] << 6 >> o;                /* octave 6 as it is */
    return (u16)(p > 4095 ? 4095 : p);
}

static void tone(int ch, u16 p, u8 v) {
    if (v) {
        reg((u8)(ch * 2), (u8)p);
        reg((u8)(ch * 2 + 1), (u8)(p >> 8));
    }
    reg((u8)(8 + ch), v);
}

void sound_init(void) {
    u8 r;
    for (r = 0; r < 14; r++) reg(r, 0);
    reg(7, 0x38);
}

void sound_play(int song) {
    int i;
    playing = 0;
    for (i = 0; i < 3; i++) {
        reg((u8)(8 + i), 0);
        lines[i].at = lines[i].from = song ? songs[song - 1].line[i] : 0;
        lines[i].wait = 1;
        lines[i].on = 0;
    }
    if (!song) return;
    tempo = songs[song - 1].tempo;
    beat = 1;
    playing = 1;
}

void sound_effect(int e) { wanted = (u8)e; }

static void next(struct line *l) {
    for (;;) {
        u8 c = *l->at++;
        if (c == 255) l->at = l->from;
        else if (c == 254) {
            l->at--;
            l->on = 0;
            l->wait = 255;
            return;
        } else if (c > 128) l->instrument = c - 129;
        else {
            l->wait = *l->at++;
            l->on = c < 128;
            l->note = c;
            l->age = 0;
            return;
        }
    }
}

void sound_tick(void) {
    int i;
    if (wanted) {
        effect = wanted;
        wanted = 0;
        age = 0;
    }
    if (playing) {
        if (!--beat) {
            beat = tempo;
            for (i = 0; i < 3; i++)
                if (!--lines[i].wait) next(&lines[i]);
        }
        for (i = 0; i < 3; i++) {
            struct line *l = &lines[i];
            const struct instrument *n = &instruments[l->instrument];
            u16 p;
            if (i == 2 && effect) break;
            if (!l->on) {
                reg((u8)(8 + i), 0);
                continue;
            }
            p = period(l->note + n->steps[l->age % n->many]);
            if (n->trembles && l->age > 14) p = (u16)(p + ((sine[(l->age * 38) & 255] * n->trembles) >> 14));
            if (n->falls) p = (u16)(p + l->age * l->age * n->falls);
            tone(i, p, n->volume[l->age < n->volumes ? l->age : n->volumes - 1]);
            if (l->age < 1000) l->age++;
        }
    }
    if (effect) {
        int t = age++, n = 0, v = 13;
        switch (effect) {
        case SE_SHOT: if (t < 5) n = 88 - t * 7, v = 9; break;
        case SE_HIT: if (t < 7) n = 72 + (t & 1) * 7 - t, v = 12 - t; break;
        case SE_BURST: if (t < 14) n = 50 - t * 2 + (t * 7 & 9), v = 14 - t; break;
        case SE_BIG: if (t < 40) n = 44 - (t >> 1) + (t * 5 & 7), v = 15 - (t >> 2); break;
        case SE_HURT: if (t < 18) n = 66 - t * 2 + (t & 2) * 3, v = 14; break;
        case SE_START: if (t < 30) n = 60 + (t / 5) * 4 + (t & 1) * 12, v = 12; break;
        case SE_BACK: if (t < 16) n = 60 + t * 2, v = 4 + (t >> 1); break;
        }
        if (n) tone(2, period(n), (u8)v);
        else {
            effect = 0;
            reg(10, 0);
        }
    }
}
