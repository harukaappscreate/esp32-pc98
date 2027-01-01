/* The fighter, its shots, bolts that come towards it, pieces that fly, what is written over it all.
 * Copyright (c) 2027 haruka_apps. MIT License. */
#include "game.h"

struct ship ship;
static u32 seed = 12345;
int rnd(int n) {
    seed = seed * 69069 + 1;
    return (int)((seed >> 16) * n >> 16);
}

/* ------------------------------------------------------------ the fighter */

static const s8 corner[][3] = {
    {0, 0, 62}, {0, 9, 8}, {0, 8, -30}, {0, -7, -24}, {-62, -9, -30}, {62, -9, -30}, {-11, 2, 18}, {11, 2, 18},
    {-15, 4, -32}, {15, 4, -32}, {-17, 3, -14}, {-27, 27, -42}, {17, 3, -14}, {27, 27, -42}, {-15, -5, -32}, {15, -5, -32},
    {-4, 4, -32}, {4, 4, -32}, {-4, -5, -32}, {4, -5, -32},
};
static const struct face { u8 n, at[4], glow; } faces[] = {
    {3, {0, 1, 6, 0}, 0}, {3, {0, 7, 1, 0}, 0}, {4, {6, 1, 2, 8}, 0}, {4, {1, 7, 9, 2}, 0},
    {3, {6, 8, 4, 0}, 0}, {3, {7, 5, 9, 0}, 0}, {3, {0, 3, 7, 0}, 0}, {3, {0, 6, 3, 0}, 0},
    {3, {6, 4, 3, 0}, 0}, {3, {7, 3, 5, 0}, 0}, {3, {10, 8, 11, 0}, 2}, {3, {12, 13, 9, 0}, 2},
    {4, {8, 14, 18, 16}, 1}, {4, {17, 19, 15, 9}, 1},
};
#define CORNERS (sizeof(corner) / sizeof(corner[0]))
#define FACES (sizeof(faces) / sizeof(faces[0]))
static s8 normal[FACES][3];        /* 64 = 1 */

void common_init(void) {
    u32 i;
    for (i = 0; i < FACES; i++) {
        const s8 *a = corner[faces[i].at[0]], *b = corner[faces[i].at[1]], *d = corner[faces[i].at[2]];
        int ux = b[0] - a[0], uy = b[1] - a[1], uz = b[2] - a[2], vx = d[0] - a[0], vy = d[1] - a[1], vz = d[2] - a[2];
        int nx = uy * vz - uz * vy, ny = uz * vx - ux * vz, nz = ux * vy - uy * vx;
        int m = (int)root((u32)(nx * nx + ny * ny + nz * nz)) + 1;
        normal[i][0] = (s8)(nx * 64 / m);
        normal[i][1] = (s8)(ny * 64 / m);
        normal[i][2] = (s8)(nz * 64 / m);
    }
}

void craft_draw(int px, int py, int scale, int bank, int nod, int towards, u16 t) {
    static s16 at[CORNERS][2], deep[CORNERS];
    static u8 order[FACES];
    int light[3];
    s16 key[FACES], lo_x = 32767, lo_y = 32767, hi_x = -32768, hi_y = -32768;
    u32 i, j, n = 0;
    int cb = cos14((u16)(bank * 48)), sb = sin14((u16)(bank * 48)), cn = cos14((u16)(nod * 40 - 1500)), sn = sin14((u16)(nod * 40 - 1500));
    {   /* Light comes from the disk: from below and ahead, a little from the left. Turned back into the ship. */
        int y = (20 * cn - 46 * sn) >> 14, z = (46 * cn + 20 * sn) >> 14;
        light[0] = (-26 * cb + y * sb) >> 14;
        light[1] = (26 * sb + y * cb) >> 14;
        light[2] = z;
    }
    for (i = 0; i < CORNERS; i++) {
        int x = corner[i][0], y = corner[i][1], z = corner[i][2], u, v, w, d;
        if (towards) x = -x, z = -z;            /* half a turn */
        u = (x * cb - y * sb) >> 10;            /* * 16 */
        v = (x * sb + y * cb) >> 10;
        w = (z * cn - (v >> 4) * sn) >> 10;
        v = ((v >> 4) * cn + z * sn) >> 10;
        d = (scale << 8) / (256 + (w >> 4));    /* a little perspective */
        deep[i] = (s16)w;
        at[i][0] = (s16)((320 + px) * 16 + ((u * d) >> 8));
        at[i][1] = (s16)((100 * 16 + py * 8) - ((v * d) >> 9));
        if (at[i][0] < lo_x) lo_x = at[i][0];
        if (at[i][0] > hi_x) hi_x = at[i][0];
        if (at[i][1] < lo_y) lo_y = at[i][1];
        if (at[i][1] > hi_y) hi_y = at[i][1];
    }
    for (i = 0; i < FACES; i++) {
        const struct face *f = &faces[i];
        const s16 *a = at[f->at[0]], *b = at[f->at[1]], *c = at[f->at[2]];
        s16 z;
        if (!towards && f->glow < 2 && (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) >= 0) continue;
        z = (s16)((deep[f->at[0]] + deep[f->at[1]] + deep[f->at[2]]) / 3);
        for (j = n++; j && key[j - 1] < z; j--) key[j] = key[j - 1], order[j] = order[j - 1];
        key[j] = z;
        order[j] = (u8)i;
    }
    for (i = 0; i < n; i++) {
        const struct face *f = &faces[order[i]];
        s16 p[4][2];
        int c;
        for (j = 0; j < f->n; j++) p[j][0] = at[f->at[j]][0], p[j][1] = at[f->at[j]][1];
        if (f->glow == 1) c = 16 + ((t >> 1) + order[i] & 3);
        else {
            const s8 *m = normal[order[i]];
            int l = light[0] * m[0] + light[1] * m[1] + light[2] * m[2];
            if ((f->glow == 2 || towards) && l < 0) l = -l;
            c = 5 + (l >> 9);
            if (c < 1) c = 1;
            if (c > 12) c = 12;
            if (towards) c = 225 + (c >> 1);   /* the other one is made of old light */
        }
        polygon((const s16 (*)[2])p, f->n, c);
    }
    touched(lo_x >> 4, lo_y >> 4, (hi_x >> 4) + 2, (hi_y >> 4) + 2);
}

void ship_draw(u16 t) {
    if (ship.over) return;
    if (ship.blink && (t >> 2 & 1)) return;
    craft_draw(ship.x, ship.y, 256, ship.bank, ship.nod, 0, t);
}

void ship_steer(u16 in, int n, int width, int high, int low) {
    if (ship.over) in = 0;
    if (in & IN_LEFT) ship.x -= 4 * n, ship.bank += 9 * n;
    if (in & IN_RIGHT) ship.x += 4 * n, ship.bank -= 9 * n;
    if (in & IN_UP) ship.y -= 3 * n, ship.nod += 7 * n;
    if (in & IN_DOWN) ship.y += 3 * n, ship.nod -= 7 * n;
    ship.bank -= ship.bank * n >> 4;
    ship.nod -= ship.nod * n >> 4;
    if (ship.x < -width) ship.x = -width;
    if (ship.x > width) ship.x = width;
    if (ship.y < high) ship.y = high;
    if (ship.y > low) ship.y = low;
    if (ship.blink > n) ship.blink -= n;
    else ship.blink = 0;
}

void ship_hurt(void) {
    if (ship.blink || ship.over) return;
    ship.shield--;
    ship.blink = 70;
    sound_effect(SE_HURT);
    burst(ship.x, ship.y, 4, 2);
    if (ship.shield > 0) return;
    if (ship.demo) {                /* the one who flies by itself gets another shield */
        ship.shield = FULL;
        return;
    }
    ship.over = 1;
    sound_effect(SE_BIG);
    burst(ship.x, ship.y, 14, 2);
}

/* ------------------------------------------------------------ bolts: from there to here, in so many pictures */

#define BOLTS 20
static struct bolt { s16 x0, y0, x1, y1, t, time; } bolts[BOLTS];

void bolt(int x0, int y0, int x1, int y1, int time) {
    int i;
    for (i = 0; i < BOLTS; i++)
        if (!bolts[i].time) {
            struct bolt b = {(s16)x0, (s16)y0, (s16)x1, (s16)y1, 0, (s16)time};
            bolts[i] = b;
            return;
        }
}

int bolts_near(int *x, int *y) {
    int i, best = 34, found = 0;
    for (i = 0; i < BOLTS; i++) {
        int dx = bolts[i].x1 - ship.x, dy = bolts[i].y1 - ship.y;
        if (!bolts[i].time || bolts[i].time - bolts[i].t > best || bolts[i].t >= bolts[i].time) continue;
        if (dx < -60 || dx > 60 || dy < -44 || dy > 44) continue;
        best = bolts[i].time - bolts[i].t;
        *x = bolts[i].x1;
        *y = bolts[i].y1;
        found = 1;
    }
    return found;
}

void bolts_move(int n) {
    int i;
    for (i = 0; i < BOLTS; i++) {
        struct bolt *b = &bolts[i];
        int was = b->t;
        if (!b->time) continue;
        b->t += n;
        if (was < b->time && b->t >= b->time) {
            int dx = b->x1 - ship.x, dy = b->y1 - ship.y;
            if (dx > -34 && dx < 34 && dy > -20 && dy < 20) {
                ship_hurt();
                b->time = 0;
                continue;
            }
        }
        if (b->t > b->time + 10) b->time = 0;
    }
}

void bolts_draw(void) {
    int i;
    for (i = 0; i < BOLTS; i++) {
        const struct bolt *b = &bolts[i];
        int f;
        if (!b->time) continue;
        f = (b->t << 8) / b->time;
        f = f * f >> 8;             /* faster when near */
        ball(320 + b->x0 + ((b->x1 - b->x0) * f >> 8), 100 + ((b->y0 + ((b->y1 - b->y0) * f >> 8)) >> 1), 5 + (f * 16 >> 8), 3);
    }
}

/* ------------------------------------------------------------ pieces */

#define PIECES 28
static struct piece { s16 x, y, vx, vy; u8 left, colour; } pieces[PIECES];

void burst(int x, int y, int many, int c) {
    int i;
    for (i = 0; i < PIECES && many; i++) {
        struct piece *p = &pieces[i];
        if (p->left) continue;
        p->x = (s16)(x << 4);
        p->y = (s16)(y << 4);
        p->vx = (s16)(rnd(110) - 55);
        p->vy = (s16)(rnd(90) - 45);
        p->left = (u8)(16 + rnd(22));
        p->colour = (u8)c;
        many--;
    }
}

void pieces_move(int n) {
    int i;
    for (i = 0; i < PIECES; i++) {
        struct piece *p = &pieces[i];
        if (!p->left) continue;
        p->x += (s16)(p->vx * n);
        p->y += (s16)(p->vy * n);
        p->left = (u8)(p->left > n ? p->left - n : 0);
    }
}

void pieces_draw(void) {
    int i;
    for (i = 0; i < PIECES; i++)
        if (pieces[i].left) ball(320 + (pieces[i].x >> 4), 100 + (pieces[i].y >> 5), 2 + (pieces[i].left >> 1), pieces[i].colour);
}

/* ------------------------------------------------------------ shots that fly straight, into the screen */

struct lance lances[LANCES];
int lance_narrow;
static int again;

void lance_fire(void) {
    int i;
    if (ship.over) return;
    for (i = 0; i < LANCES; i++)
        if (!lances[i].on) {
            lances[i].x = (s16)ship.x;
            lances[i].y = (s16)(ship.y - 6);
            lances[i].z = 0;
            lances[i].on = 1;
            sound_effect(SE_SHOT);
            return;
        }
}

void lance_at(const struct lance *l, int *x, int *y) {
    int k = 256 - (lance_narrow * l->z >> 8);
    *x = l->x * k >> 8;
    *y = l->y * k >> 8;
}

void lances_draw(void) {
    int i, x, y;
    for (i = 0; i < LANCES; i++)
        if (lances[i].on) {
            lance_at(&lances[i], &x, &y);
            ball(320 + x, 100 + (y >> 1), 16 - (lances[i].z >> 5), 2);
        }
}

/* Hit too often, but not at the end: a new ship in the same place. The last digit of the score tells how often. */
void common_back(void) {
    int i;
    for (i = 0; i < BOLTS; i++) bolts[i].time = 0;
    ship.over = 0;
    ship.shield = FULL;
    ship.blink = 200;
    if (ship.score % 10 < 9) ship.score++;
    sound_effect(SE_START);
}

void common_clear(void) {
    int i;
    for (i = 0; i < BOLTS; i++) bolts[i].time = 0;
    for (i = 0; i < PIECES; i++) pieces[i].left = 0;
    for (i = 0; i < LANCES; i++) lances[i].on = 0;
    again = 0;
}

/* ------------------------------------------------------------ flying by itself */

u16 pilot(int want_x, int want_y, int fire) {
    int x, y;
    u16 in = fire ? IN_FIRE : 0;
    if (bolts_near(&x, &y)) {       /* out of the way first */
        want_x = ship.x + (x > ship.x ? -80 : 80);
        want_y = ship.y + (y > ship.y ? -50 : 50);
        if (want_x > 240) want_x = ship.x - 90;
        if (want_x < -240) want_x = ship.x + 90;
    }
    if (ship.x < want_x - 14) in |= IN_RIGHT;
    if (ship.x > want_x + 14) in |= IN_LEFT;
    if (ship.y < want_y - 10) in |= IN_DOWN;
    if (ship.y > want_y + 10) in |= IN_UP;
    return in;
}

/* ------------------------------------------------------------ over it all */

static u16 second, drawn, fps;
static u8 fps_on = 1;
void hud(int boss, int of) {
    big(16, 3, "SCORE", 14);
    big_number(104, 3, ship.score, 6, 15);
    bar(232, 5, ship.shield > 0 ? ship.shield * 5 : 0, FULL * 5, ship.shield > 2 ? 21 : 20);
    if (of) bar(416, 5, boss * 40 / of, 40, 20);
    drawn++;
    if ((u16)(ticks - second) >= 56) {
        fps = drawn;
        drawn = 0;
        second = ticks;
    }
    if (fps_on) big_number(592, 3, fps, 2, 13);
}
