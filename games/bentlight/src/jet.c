/* 2. The jet: a beam that blows out of the hole, twisted like a rope. What lives there winds around it.
 * Every line of it is one of 64 x 49 lines made before, so the whole beam is only copied.
 * Copyright (c) 2027 haruka_apps. MIT License. */
#include "game.h"

#define jet_lines BIG
#define WIDTHS 49
extern const u32 colours_jet[];

#define BEADS 18                   /* two strands of 9 */
static struct { u8 alive[BEADS], left, on, kind; u16 turn; int y, want, reach, step, speed; } coil;
static struct { s16 x[BEADS], y[BEADS], deep[BEADS]; } at;
static struct { s16 from[200], to[200]; } beam[2];      /* what it covers, in dots */
#define DUST 44
static struct { s16 x, y; u8 speed; } dust[DUST];
static u16 turn, sway;
static int made, next_shot, next_bolt, next_ring, rest, shift;

static void coil_new(int kind) {
    int i;
    for (i = 0; i < BEADS; i++) coil.alive[i] = 1;
    coil.left = BEADS;
    coil.on = 1;
    coil.kind = (u8)kind;
    coil.y = -130;
    coil.want = 96;
    coil.reach = kind == 1 ? 150 : 205;
    coil.step = kind == 2 ? 11000 : 6400;
    coil.speed = kind == 1 ? -420 : 300 + kind * 60;
}

static void enter(void) {
    int i, k;
    screen_black();
    screen_colours(colours_jet, 5);
    for (k = 0; k < 2; k++)
        for (i = 0; i < 200; i++) beam[k].from[i] = beam[k].to[i] = 320;
    for (i = 0; i < DUST; i++) {
        dust[i].x = (s16)rnd(640);
        dust[i].y = (s16)(rnd(200) << 4);
        dust[i].speed = (u8)(12 + rnd(60));
    }
    coil.on = 0;
    made = 0;
    rest = 60;
    next_shot = 0;
    next_bolt = 150;
    next_ring = 300;
    lance_narrow = 64;
    shift = 0;
}

static inline void black(u8 *p, int a, int b) {
    for (; a < b && (a & 3); a++) p[a] = p[a + 640] = 0;
    for (; a + 4 <= b; a += 4) *(u32 *)(p + a) = *(u32 *)(p + a + 640) = 0;
    for (; a < b; a++) p[a] = p[a + 640] = 0;
}

static void beam_draw(u16 t) {
    int k = (page == (u8 *)0xF0000000) ? 0 : 1, y;
    const u32 *from = (const u32 *)jet_lines, *wide = from + WIDTHS;
    u16 a = turn, b = (u16)(t * 420), b2 = (u16)(t * 210), c = sway;
    u8 *to = page;
    for (y = 0; y < 200; y++, to += 1280) {
        int w = (sine[(b >> 8) & 255] * 13 >> 14) + (sine[(b2 >> 8) + 40 & 255] * 10 >> 14) + 24, x0, x1, dw, o0 = beam[k].from[y], o1 = beam[k].to[y];
        const u8 *src;
        if (w < 0) w = 0;
        if (w > WIDTHS - 1) w = WIDTHS - 1;
        dw = (int)wide[w];
        src = jet_lines + from[w] + ((a >> 10) & 63) * dw;
        x0 = 320 + shift + (sine[c >> 8] >> 10) - (dw >> 1);
        x1 = x0 + dw;
        if (o0 < x0) black(to, o0, o1 < x0 ? o1 : x0);
        if (o1 > x1) black(to, o0 > x1 ? o0 : x1, o1);
        copy4(to + x0, src, dw >> 2);
        copy4(to + x0 + 640, src, dw >> 2);
        beam[k].from[y] = (s16)x0;
        beam[k].to[y] = (s16)x1;
        a += 390 + (sine[b2 >> 8] >> 6);
        b += 560;
        b2 += 280;
        c += 210;
    }
}

static int hit(int x, int y, int z) {
    int i;
    if (!coil.on) return z > 300;
    for (i = 0; i < BEADS; i++)
        if (coil.alive[i] && at.deep[i] > -4000) {
            int dx = at.x[i] - x, dy = at.y[i] - y, dz = 210 - (at.deep[i] * 100 >> 14) - z;
            if (dx > -36 && dx < 36 && dy > -28 && dy < 28 && dz > -60 && dz < 60) {
                coil.alive[i] = 0;
                ship.score += 50;
                burst(at.x[i], at.y[i], 3, 1);
                sound_effect(SE_BURST);
                if (!--coil.left) {
                    coil.on = 0;
                    rest = 70;
                    ship.score += 500;
                    sound_effect(SE_BIG);
                }
                return 1;
            }
        }
    return z > 300;
}

static void beads(int front) {
    int i;
    if (!coil.on) return;
    for (i = 0; i < BEADS; i++)
        if (coil.alive[i] && (at.deep[i] >= 0) == front)
            ball(320 + at.x[i], 100 + (at.y[i] >> 1), 20 + (at.deep[i] * 9 >> 14), (i & 1) && coil.kind ? 1 : 0);
}

static int frame(u16 t, int n) {
    u16 in = input();
    int i;
    if (!coil.on) {
        rest -= n;
        if (rest <= 0 && made < (ship.demo ? 2 : 3)) coil_new(made++);
    }
    if (ship.self) {
        int best = -1;
        for (i = 0; coil.on && i < BEADS; i++)
            if (coil.alive[i] && at.deep[i] > 3000 && (best < 0 || at.deep[i] > at.deep[best])) best = i;
        in = best >= 0 ? pilot(at.x[best] * 5 / 4, at.y[best] * 5 / 4 + 10, 1) : pilot(sine[(t >> 1) & 255] >> 7, 60, 0);
    }
    ship_steer(in, n, 270, -150, 160);
    next_shot -= n;
    if ((in & IN_FIRE) && next_shot <= 0) {
        lance_fire();
        next_shot = 8;
    }
    turn += (u16)(n * 260 + ship.x * n);         /* to fly to the side is to fly around it */
    sway += (u16)(n * 300);
    shift += ((-ship.x >> 2) - shift) * n >> 4;
    if (coil.on) {
        coil.turn += (u16)(coil.speed * n + ship.x * n);
        coil.y += (coil.want - coil.y) * n >> 6;
        if (coil.y > coil.want - 8) coil.want = -coil.want;
        if (coil.want < 0 && coil.y < coil.want + 8) coil.want = -coil.want;
        for (i = 0; i < BEADS; i++) {
            u16 a = (u16)(coil.turn + (i >> 1) * coil.step + (i & 1) * 32768);
            at.x[i] = (s16)(shift + (coil.reach * sin14(a) >> 14));
            at.deep[i] = (s16)cos14(a);
            at.y[i] = (s16)((coil.y >> 1) + ((i >> 1) - 4) * 30);
        }
    }
    for (i = 0; i < LANCES; i++)
        if (lances[i].on) {
            int x, y;
            lances[i].z += (s16)(n * 9);
            lance_at(&lances[i], &x, &y);
            if (hit(x, y, lances[i].z)) lances[i].on = 0;
        }
    next_bolt -= n;
    if (next_bolt <= 0 && coil.on) {
        next_bolt = 44 - made * 4 + rnd(20);
        for (i = rnd(BEADS); i < BEADS && !(coil.alive[i] && at.deep[i] > 0); i++) {}
        if (i < BEADS) bolt(at.x[i], at.y[i], ship.x, ship.y, 44);
    }
    next_ring -= n;
    if (next_ring <= 0) {           /* the beam spits: a row of bolts with holes to slip through */
        int y = ship.y, o = rnd(80);
        next_ring = 230 - made * 20;
        for (i = -3; i <= 3; i++) bolt(shift, y >> 1, i * 92 + o - 40, y, 62);
        sound_effect(SE_BACK);
    }
    bolts_move(n);
    pieces_move(n);
    screen_open();
    beads(0);
    beam_draw(t);
    for (i = 0; i < DUST; i++) {    /* on the way up, everything else falls */
        dust[i].y += (s16)(dust[i].speed * n);
        if (dust[i].y >= 3200) {
            dust[i].y -= 3200;
            dust[i].x = (s16)rnd(640);
        }
        star((dust[i].x + (shift * dust[i].speed >> 5)) & 639, dust[i].y >> 4, dust[i].speed >> 5);
    }
    beads(1);
    lances_draw();
    bolts_draw();
    ship_draw(t);
    pieces_draw();
    hud(0, 0);
    return (made >= (ship.demo ? 2 : 3) && !coil.on && rest < -60) || t > (ship.demo ? 56 * 30 : 56 * 80);
}

const struct scene jet_scene = {"THE JET", SONG_JET, enter, frame};
