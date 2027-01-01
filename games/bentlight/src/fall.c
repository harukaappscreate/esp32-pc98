/* 4. The fall: every picture is the one before, a little larger and a little turned, with something new in
 * the middle. So what is drawn once comes nearer all by itself, and everybody trails their own light.
 * The colours 32-95, 96-159 and 160-223 are three kinds of light by age: 64 pictures until one is used again.
 * Copyright (c) 2027 haruka_apps. MIT License. */
#include "game.h"

#define LENGTH (56 * 42)
#define LEFT 64                    /* only the middle 512 dots */
#define CHUNKS 16                  /* of 32 dots */
#define TOP 14
#define BOTTOM 186
enum { WALL, DANGER, LIGHT };
static u8 age;                     /* of the next picture, 0..63 */
static u16 spin, where, hole;
static int next_shot, next_foe, safe, twist;
#define FOES 6
static struct { u16 angle; s16 far; u8 on; s8 drift; } foes[FOES];
static struct { u16 angle; s16 far; u8 on; } darts[6];

/* Two pictures of nothing but light, laid out like a page (only every second line is used), with room around. */
#define MARGIN (48 * 1280)
#define PLACE(n) (BIG + 0x1000 + MARGIN + (n) * (256000 + MARGIN))
static u8 *light, *before;

static void enter(void) {
    int i;
    screen_black();
    screen_colours(0, 0);
    fill4(BIG, 0, (0x1000 + 2 * 256000 + 3 * MARGIN) / 4);
    light = PLACE(0);
    before = PLACE(1);
    for (i = 0; i < FOES; i++) foes[i].on = 0;
    for (i = 0; i < 6; i++) darts[i].on = 0;
    age = 0;
    where = 16384;
    hole = 0;
    next_shot = 0;
    next_foe = 100;
    safe = 0;
}

static void colours_age(void) {
    int i;
    for (i = 0; i < 64; i++) {
        int a = (age - i) & 63, l = 255 - a * 4, d = 300 - a * 3;      /* how old, how bright */
        if (d > 255) d = 255;
        int w = i & 7, b = w == 0 ? 255 : w == 1 ? 150 : 40 + w * 6;     /* a ring of light every eighth time */
        b = b * (a < 8 ? 90 + a * 20 : 255) >> 8;
        outb(0xA8, (u8)(32 + i)), outb(0xAA, (u8)(b * (w < 2 ? 200 : 60) >> 8)), outb(0xAC, (u8)(b * (90 + a * 2) >> 8)), outb(0xAE, (u8)b);
        outb(0xA8, (u8)(96 + i)), outb(0xAA, (u8)(d * ((w & 3) ? 60 : 200) >> 8)), outb(0xAC, (u8)d), outb(0xAE, 20);
        outb(0xA8, (u8)(160 + i)), outb(0xAA, (u8)l), outb(0xAC, (u8)(l >> 2)), outb(0xAE, (u8)(l * 200 >> 8));
    }
}

/* The picture before, 16/15 as large, turned by twist (1024 = 1). Pieces of 32 dots move as one. */
static void larger(void) {
    static s32 across[CHUNKS];
    int i, y;
    const u8 *from = before + 100 * 1280 + 320;
    for (i = 0; i < CHUNKS; i++) {
        int x = LEFT + i * 32 + 16 - 320;
        across[i] = x * 15 / 16 - 16 + x * twist / 1024 * 1280;
    }
    for (y = TOP; y < BOTTOM; y++) {
        int v = y - 100;
        const u8 *row = from + v * 15 / 16 * 1280 - v * twist / 256;
        u8 *to = light + y * 1280 + LEFT;
        const s32 *a = across, *end = across + CHUNKS;
        for (; a < end; a++, to += 32) copy4(to, row + *a, 8);
    }
}

static void on_screen(void) {
    int y;
    for (y = TOP; y < BOTTOM; y++) {
        const u8 *from = light + y * 1280 + LEFT;
        u8 *to = page + y * 1280 + LEFT;
        copy4(to, from, CHUNKS * 8);
        copy4(to + 640, from, CHUNKS * 8);
    }
}

static void polar(u16 a, int far, s16 *p) {
    p[0] = (s16)((320 << 4) + (cos14(a) * far >> 10));
    p[1] = (s16)((100 << 4) + (sin14(a) * far >> 11));
}

/* A part of a ring around the middle. */
static void arc(u16 from, u16 to, int inner, int outer, int c) {
    s16 p[4][2];
    polar(from, inner, p[0]);
    polar(from, outer, p[1]);
    polar(to, outer, p[2]);
    polar(to, inner, p[3]);
    polygon((const s16 (*)[2])p, 4, c);
}

static void diamond(u16 a, int far, int size, int c) {
    s16 p[4][2];
    polar(a, far + size, p[0]);
    polar((u16)(a + size * 9000 / (far + 8)), far, p[1]);
    polar(a, far - size, p[2]);
    polar((u16)(a - size * 9000 / (far + 8)), far, p[3]);
    polygon((const s16 (*)[2])p, 4, c);
}

static int frame(u16 t, int n) {
    u16 in = input();
    int i, k, x, y, c;
    u8 *shown_page;
    const int reach = 150;          /* the ship goes around the middle at this distance */
    safe -= n;
    if (ship.self) {                /* looks where there is no fire on the way to it */
        static s8 way = 1;
        int ahead = 0, best = 99;
        for (i = -3; i <= 3; i++) {
            int bad = i < 0 ? -i : i;
            u16 a = (u16)(where + i * 4200);
            for (k = 50; k <= 170; k += 20) {
                u8 v = light[(100 + (sin14(a) * k >> 15)) * 1280 + 320 + (cos14(a) * k >> 14)];
                if ((u8)(v - 96) < 64) bad += 8;
            }
            if (bad < best || (bad == best && i * way > 0)) best = bad, ahead = i;
        }
        if (ahead) way = ahead > 0 ? 1 : -1;
        in = (ahead > 0 ? IN_RIGHT : ahead < 0 ? IN_LEFT : 0) | IN_FIRE;
    }
    if (!ship.over) {
        int v = 0;
        /* left and right go around; up and down do the same where that is the way */
        if (in & IN_LEFT) v = ship.self ? -1 : sin14(where) > -3000 ? 1 : -1;
        if (in & IN_RIGHT) v = ship.self ? 1 : sin14(where) > -3000 ? -1 : 1;
        if (!v && (in & IN_UP)) v = cos14(where) > 0 ? -1 : 1;
        if (!v && (in & IN_DOWN)) v = cos14(where) > 0 ? 1 : -1;
        where += (u16)(v * 560 * n);
        ship.bank += -v * 6 * n;
    }
    ship.bank -= ship.bank * n >> 4;
    ship.nod = 0;
    ship.x = cos14(where) * reach * 5 / 4 >> 14;
    ship.y = sin14(where) * reach >> 14;
    if (ship.blink > n) ship.blink -= n;
    else ship.blink = 0;

    screen_open();
    c = light[(100 + (ship.y >> 1)) * 1280 + 320 + ship.x];
    age = (age + 1) & 63;
    twist = sine[(t >> 2) & 255] >> 10;
    {
        u8 *p = light;
        light = before;
        before = p;
    }
    larger();
    shown_page = page;
    page = light;

    /* What is new in the middle: the wall, and the fire that will be here in about 35 pictures. */
    spin += (u16)(900 * n);
    hole += (u16)((sine[(t >> 3) & 255] >> 4) * n + 260 * n);
    {   /* black: there is nothing behind it */
        s16 p[8][2];
        for (i = 0; i < 8; i++) polar((u16)(i * 8192), 15, p[i]);
        polygon((const s16 (*)[2])p, 8, 0);
    }
    for (i = 0; i < 6; i++) arc((u16)(spin + i * 10923), (u16)(spin + i * 10923 + 7600), 9, 20, 32 + WALL * 64 + age);
    if (t > 120 && t < LENGTH - 240) {
        int arms = t < LENGTH * 5 / 8 ? 1 : 2, wide = (t & 127) < 64;
        for (i = 0; i < arms && wide; i++)
            for (k = 0; k < 2; k++) arc((u16)(hole + i * 32768 + k * 4600), (u16)(hole + i * 32768 + k * 4600 + 4800), 10, 22, 32 + DANGER * 64 + age);
    }
    for (i = 0; i < FOES; i++)
        if (foes[i].on) {
            foes[i].far += (s16)((1 + (foes[i].far >> 5)) * n);
            foes[i].angle += (u16)(foes[i].drift * 30 * n);
            diamond(foes[i].angle, foes[i].far, 5 + (foes[i].far >> 3), 32 + DANGER * 64 + age);
            if (foes[i].far > 220) foes[i].on = 0;
            if (foes[i].far > 130 && foes[i].far < 176 && (u16)(foes[i].angle - where + 3200) < 6400) {
                ship_hurt();
                foes[i].on = 0;
            }
        }
    next_foe -= n;
    if (next_foe <= 0 && t < LENGTH - 200) {
        next_foe = 46 + rnd(30);
        for (i = 0; i < FOES; i++)
            if (!foes[i].on) {
                foes[i].on = 1;
                foes[i].far = 14;
                foes[i].angle = (u16)(where + rnd(24000) - 12000);
                foes[i].drift = (s8)(rnd(9) - 4);
                break;
            }
    }
    next_shot -= n;
    if ((in & IN_FIRE) && next_shot <= 0 && !ship.over) {
        for (i = 0; i < 6; i++)
            if (!darts[i].on) {
                darts[i].on = 1;
                darts[i].angle = where;
                darts[i].far = 128;
                sound_effect(SE_SHOT);
                next_shot = 9;
                break;
            }
    }
    for (i = 0; i < 6; i++)
        if (darts[i].on) {
            darts[i].far -= (s16)((2 + (darts[i].far >> 5)) * n);
            for (k = 0; k < FOES; k++)
                if (foes[k].on && foes[k].far + 12 > darts[i].far && (u16)(foes[k].angle - darts[i].angle + 3600) < 7200) {
                    foes[k].on = 0;
                    darts[i].on = 0;
                    ship.score += 150;
                    sound_effect(SE_BURST);
                    for (x = 0; x < 5; x++) diamond((u16)(foes[k].angle + x * 2200 - 4400), foes[k].far + (x & 1) * 14, 6, 32 + LIGHT * 64 + age);
                    break;
                }
            if (darts[i].far < 14) darts[i].on = 0;
            if (darts[i].on) diamond(darts[i].angle, darts[i].far, 3 + (darts[i].far >> 5), 32 + LIGHT * 64 + age);
        }
    /* The light of the ship: it stays behind and is torn outwards. */
    x = 320 + ship.x, y = 100 + (ship.y >> 1);
    if (!ship.over) {
        s16 p[3][2] = {{(s16)((x - 22) * 16), (s16)(y * 16)}, {(s16)((x + 22) * 16), (s16)(y * 16)}, {(s16)(x * 16), (s16)((y + 5) * 16)}};
        if (p[0][1] < p[2][1]) polygon((const s16 (*)[2])p, 3, 32 + LIGHT * 64 + age);
    }
    if ((u8)(c - 96) < 64 && safe <= 0 && t > 60) {
        ship_hurt();
        safe = 110;
    }
    page = shown_page;
    on_screen();
    pieces_move(n);
    ship_draw(t);
    pieces_draw();
    hud(0, 0);
    screen_done_hook = colours_age;
    return t > (ship.demo ? LENGTH * 3 / 4 : LENGTH);
}

const struct scene fall_scene = {"THE FALL", SONG_FALL, enter, frame};
