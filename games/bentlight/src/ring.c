/* 1. The ring: around the black hole, over and under its disk. What is there is seen twice, shots fall around it.
 * Copyright (c) 2027 haruka_apps. MIT License. */
#include "game.h"

extern const u32 colours[];

/* ------------------------------------------------------------ falling: lengths and speeds * 4096
 *
 * Around a hole of mass 1 a thing with the angular momentum h feels p / r^3 * (1 + 3 h^2 / r^2).
 * The second part is what Newton did not know: near the hole it wins, and nothing comes back. */
#define LEAD 20                    /* pictures (1/56 s) that the one who flies by itself aims ahead */
#define NEAR 8                     /* from here on a shot is drawn to what it is for */
#define FINE 4                     /* from ONE * 256 to 4096 */
struct body { s32 p[3], v[3]; s32 h2; /* * 16 */ };

static s32 pull3[1024], pull5[1024]; /* by r^2 * 4 (< 512), then by r^2 / 4 + 512 */

static void falls_init(void) {
    int i;
    for (i = 8; i < 1024; i++) {
        u32 r2 = i < 512 ? (u32)i * 64 : (u32)(i - 512) * 1024 + 512;  /* * 256 */
        u32 r = root(r2 << 8);                                          /* * 256 */
        u32 a = (1UL << 30) / r;                                        /* 1/r, * 2^22 */
        u32 k = (a << 8) / (r2 >> 2);                                   /* 1/r^3 * 2^24 */
        pull3[i] = (s32)(k >> 4);                                       /* * 2^20 */
        pull5[i] = (s32)((k * 3 << 2) / (r2 >> 2) << 2 >> 2);           /* 3/r^5 * 2^20 */
    }
}

static void body_start(struct body *b) {
    int x = b->p[0] >> 8, y = b->p[1] >> 8, z = b->p[2] >> 8;   /* * 16 */
    int u = b->v[0] >> 2, v = b->v[1] >> 2, w = b->v[2] >> 2;   /* * 1024 */
    int a = (y * w - z * v) >> 8, c = (z * u - x * w) >> 8, d = (x * v - y * u) >> 8; /* * 64 */
    b->h2 = (a * a + c * c + d * d) >> 8;
}

/* One step; returns r^2 * 4. */
static int body_move(struct body *b, int slow) {
    int i, x = b->p[0] >> 6, y = b->p[1] >> 6, z = b->p[2] >> 6;
    int q = (x * x + y * y + z * z) >> 10;
    int n = q < 512 ? q : 512 + (q >> 4);
    s32 k;
    if (n < 8) n = 8;
    if (n > 1023) n = 1023;
    k = pull3[n] + ((pull5[n] * b->h2) >> 4);                   /* * 2^20 */
    for (i = 0; i < 3; i++) {
        b->v[i] -= (((b->p[i] >> 4) * (k >> 4)) >> 12) >> slow;
        b->p[i] += b->v[i] >> slow;
    }
    return q;
}

/* ------------------------------------------------------------ what there is */

#define SHOTS 5
#define TRAIL 8
static struct shot { struct body b; s32 was[TRAIL][3]; u8 on, n, step; } shots[SHOTS];

/* A flock: a cube of 26 balls, a wheel of 16, or a snake of 14 that lies along its way around the hole. */
#define PARTS 26
enum { CUBE, WHEEL, SNAKE };
static const u8 size_of[3] = {26, 16, 14};
static struct flock { u8 kind, alive[PARTS], left, on; u16 turn, tilt, spin, roll; int speed, far; s32 mid[3], edge[3][3]; } flocks[2];
#define BITS 20
static struct bit { struct body b; u8 on; } bits[BITS];
static int made, wanted, next_shot, next_bolt;
static u16 since;

static void orbit(const struct flock *f, u16 turn, s32 *p) {
    int y = (f->far * sin14(turn)) >> 14;
    p[0] = (f->far * cos14(turn)) >> 14;
    p[1] = (y * cos14(f->tilt)) >> 14;
    p[2] = (y * sin14(f->tilt)) >> 14;
}

static void flock_new(struct flock *f, int kind, u16 turn, u16 tilt, int speed, int far) {
    int i;
    f->kind = (u8)kind;
    for (i = 0; i < size_of[kind]; i++) f->alive[i] = 1;
    f->left = size_of[kind];
    f->turn = turn;
    f->tilt = tilt;
    f->speed = speed;
    f->far = far;
    f->on = 1;
}

static void flock_move(struct flock *f, int n) {
    int ca, sa, cb, sb, k = f->kind == WHEEL ? 110 : 75;
    f->turn += f->speed * n;
    f->spin += 330 * n;
    f->roll += 210 * n;
    orbit(f, f->turn, f->mid);
    ca = cos14(f->spin) * k >> 12, sa = sin14(f->spin) * k >> 12, cb = cos14(f->roll), sb = sin14(f->roll);
    f->edge[0][0] = ca, f->edge[0][1] = sa * cb >> 14, f->edge[0][2] = sa * sb >> 14;
    f->edge[1][0] = -sa, f->edge[1][1] = ca * cb >> 14, f->edge[1][2] = ca * sb >> 14;
    f->edge[2][0] = 0, f->edge[2][1] = -sb * k >> 12, f->edge[2][2] = cb * k >> 12;
}

static const s8 wheel[16][2] = {{64, 0}, {59, 24}, {45, 45}, {24, 59}, {0, 64}, {-24, 59}, {-45, 45}, {-59, 24},
                                {-64, 0}, {-59, -24}, {-45, -45}, {-24, -59}, {0, -64}, {24, -59}, {45, -45}, {59, -24}};

/* Ball i, from its middle m and edges e; both in the world or both in the axes of the camera. */
static void part_from(const struct flock *f, int i, const s32 *m, s32 (*e)[3], s32 *q) {
    int k;
    if (f->kind == WHEEL)
        for (k = 0; k < 3; k++) q[k] = m[k] + ((e[0][k] * wheel[i][0] + e[1][k] * wheel[i][1]) >> 6);
    else {
        int c = i < 13 ? i : i + 1, x = c % 3 - 1, y = c / 3 % 3 - 1, z = c / 9 - 1;
        for (k = 0; k < 3; k++) {
            s32 v = m[k];
            if (x) v += x < 0 ? -e[0][k] : e[0][k];
            if (y) v += y < 0 ? -e[1][k] : e[1][k];
            if (z) v += z < 0 ? -e[2][k] : e[2][k];
            q[k] = v;
        }
    }
}

static void part(struct flock *f, int i, s32 *q) {
    if (f->kind == SNAKE) orbit(f, (u16)(f->turn - i * 1500), q);
    else part_from(f, i, f->mid, f->edge, q);
}

static void part_off(struct flock *f, int i, const s32 *p, const s32 *v) {
    int k, n;
    f->alive[i] = 0;
    if (!--f->left) {
        f->on = 0;
        ship.score += 500;
        sound_effect(SE_BIG);
    }
    ship.score += 50;
    for (n = 0; n < BITS; n++)
        if (!bits[n].on) break;
    if (n == BITS) return;
    bits[n].on = 1;
    for (k = 0; k < 3; k++) {
        bits[n].b.p[k] = p[k] << FINE;
        bits[n].b.v[k] = (v[k] >> 2) + rnd(900) - 450;
    }
    body_start(&bits[n].b);
}

static void fire(void) {
    int i, k, dx = ship.x, dy = -ship.y;
    struct shot *s;
    if (ship.over) return;
    for (i = 0; i < SHOTS; i++)
        if (!shots[i].on) break;
    if (i == SHOTS) return;
    s = &shots[i];
    for (k = 0; k < 3; k++) {
        /* 3 in front of the camera; the way it looks there */
        s->b.p[k] = ((cam_out[k] * 17 >> 2) + ((cam_right[k] * dx + cam_up[k] * dy) / 430 * 3 >> 2));
        s->b.v[k] = -(cam_out[k] * 9 >> 6) + ((cam_right[k] * dx + cam_up[k] * dy) / 430 * 9 >> 6);
    }
    body_start(&s->b);
    s->on = 1;
    s->n = s->step = 0;
    sound_effect(SE_SHOT);
}

/* ------------------------------------------------------------ drawing */

static struct seen_ball { s16 x, y, near; u8 colour, size; } list[128];
static u8 order[128];
static int listed;

/* q: in the axes of the camera; same: on the same side of the disk as the camera */
static void show(const s32 *q, int across, int c0, int ways, int same) {
    struct seen s[2];
    int way, near = q[2];
    if (!see(q, ways, s)) return;
    for (way = 0; way < ways; way++) {
        int i, x = s[way].x, y = s[way].y, d;
        if (!s[way].scale || listed >= 128 || (u32)(x - 24) > 592 || (u32)y >= 200) continue;
        d = (s[way].scale >> 8) * across >> 8;
        if (way) d >>= 1;
        if (d < 2) d = 2;
        if (d > 40) d = 40;
        /* Behind the disk, when it is on the other side of it. */
        if ((way || !same) && SCENE(page[y * 1280 + x])) continue;
        for (i = listed; i && list[order[i - 1]].near > near; i--) order[i] = order[i - 1];
        order[i] = (u8)listed;
        list[listed].x = (s16)x;
        list[listed].y = (s16)y;
        list[listed].near = (s16)near;
        list[listed].colour = (u8)c0;
        list[listed].size = (u8)d;
        listed++;
    }
}

static void show_at(const s32 *p, int across, int c, int ways) {
    s32 q[3];
    to_camera(p, q);
    show(q, across, c, ways, (p[2] ^ cam_out[2]) >= 0);
}

static void things(void) {
    int i, k, j;
    s32 q[3], m[3], e[3][3];
    listed = 0;
    for (j = 0; j < 2; j++) {
        struct flock *f = &flocks[j];
        if (!f->on) continue;
        if (f->kind == SNAKE) {
            for (i = 0; i < 14; i++)
                if (f->alive[i]) {
                    part(f, i, q);
                    show_at(q, i ? 210 : 280, 0, 2);
                }
            continue;
        }
        to_camera(f->mid, m);
        for (i = 0; i < 3; i++) to_camera(f->edge[i], e[i]);
        for (i = 0; i < size_of[f->kind]; i++)
            if (f->alive[i]) {
                part_from(f, i, m, e, q);
                show(q, 200, 0, 2, (f->mid[2] ^ cam_out[2]) >= 0);
            }
    }
    for (i = 0; i < BITS; i++)
        if (bits[i].on) {
            const s32 *p = bits[i].b.p, *v = bits[i].b.v;
            int far = (int)(root((u32)((p[0] >> 6) * (p[0] >> 6)) + (u32)((p[1] >> 6) * (p[1] >> 6)) + (u32)((p[2] >> 6) * (p[2] >> 6))) >> 3); /* * 8 */
            for (k = 0; k < 3; k++) q[k] = p[k] >> FINE;
            show_at(q, 150, 1, 1);
            if (far < 64) {         /* Close to the hole the near side falls faster than the far side: it gets long. */
                s32 o[3];
                for (k = 0; k < 3; k++) o[k] = (v[k] * (64 - far)) >> (FINE + 5);
                for (k = 0; k < 3; k++) q[k] += o[k];
                show_at(q, 110, 1, 1);
                for (k = 0; k < 3; k++) q[k] -= 2 * o[k];
                show_at(q, 110, 1, 1);
            }
        }
    for (i = 0; i < SHOTS; i++)
        if (shots[i].on) {
            int n = shots[i].n;
            for (k = 0; k < 3; k++) q[k] = shots[i].b.p[k] >> FINE;
            show_at(q, 170, 2, 2);
            for (k = 0; k < n; k++) show_at(shots[i].was[k], 130 - k * 14, 2, 1);
        }
    for (i = 0; i < listed; i++) {
        const struct seen_ball *b = &list[order[i]];
        ball(b->x, b->y, b->size, b->colour);
    }
}

/* ------------------------------------------------------------ moving */

static int hits(struct shot *s, struct flock *f) {
    s32 a[3], q[3];
    int k, i, best = 0x7FFFFFFF, hit = -1, reach = f->kind == SNAKE ? 99999 : 750;
    for (k = 0; k < 3; k++) {
        a[k] = s->b.p[k] >> FINE;
        if (a[k] - f->mid[k] > reach || f->mid[k] - a[k] > reach) return 0;
    }
    for (i = 0; i < size_of[f->kind]; i++) {
        int x, y, z, d;
        if (!f->alive[i]) continue;
        part(f, i, q);
        x = a[0] - q[0], y = a[1] - q[1], z = a[2] - q[2];
        d = x * x + y * y + z * z;
        if (d < best) best = d, hit = i;
    }
    if (hit < 0 || best > 480 * 480) return 0;
    part(f, hit, a);
    for (i = 0; i < size_of[f->kind]; i++)      /* it and what is next to it */
        if (f->alive[i]) {
            int x, y, z;
            part(f, i, q);
            x = a[0] - q[0], y = a[1] - q[1], z = a[2] - q[2];
            if (i == hit || x * x + y * y + z * z < 430 * 430) part_off(f, i, q, s->b.v);
        }
    sound_effect(f->on ? SE_BURST : SE_BIG);
    return 1;
}

static void move(int n) {
    int i, k, j, step;
    for (j = 0; j < 2; j++)
        if (flocks[j].on) flock_move(&flocks[j], n);
    for (i = 0; i < SHOTS; i++) {
        struct shot *s = &shots[i];
        if (!s->on) continue;
        for (step = 0; step < n && s->on; step++) {
            int q;
            if (++s->step & 1) {         /* where it was, every second time */
                for (k = TRAIL - 1; k; k--) {
                    s->was[k][0] = s->was[k - 1][0];
                    s->was[k][1] = s->was[k - 1][1];
                    s->was[k][2] = s->was[k - 1][2];
                }
                for (k = 0; k < 3; k++) s->was[0][k] = s->b.p[k] >> FINE;
                if (s->n < TRAIL) s->n++;
            }
            for (j = 0; j < 2; j++) {    /* They are drawn to it a little. */
                const struct flock *f = &flocks[j];
                int x = f->mid[0] - (s->b.p[0] >> FINE), y = f->mid[1] - (s->b.p[1] >> FINE), z = f->mid[2] - (s->b.p[2] >> FINE);
                if (f->on && x * x + y * y + z * z < NEAR * NEAR * ONE * ONE) s->b.v[0] += x >> 3, s->b.v[1] += y >> 3, s->b.v[2] += z >> 3;
            }
            body_move(&s->b, 1);
            q = body_move(&s->b, 1);
            if (q < 20 || q > 4 * 900) s->on = 0;      /* fell in, or gone */
        }
        for (j = 0; j < 2 && s->on; j++)
            if (flocks[j].on && hits(s, &flocks[j])) s->on = 0;
    }
    for (i = 0; i < BITS; i++)
        for (step = 0; step < n && bits[i].on; step++) {
            int q = body_move(&bits[i].b, 0);
            if (q < 24 || q > 4 * 900) bits[i].on = 0;
        }
}

/* ------------------------------------------------------------ the scene */

static int around_v, height;       /* of the camera: number of the picture * 256 */
u16 ring_around;

void ring_background(int h, int dx, int dy) {
    int picture = h >= 0 ? h >> 8 : -1 - (-h >> 8);
    camera(ring_around, picture);
    mid_x = 320 + dx;
    mid_y = 100 + dy;
    screen_view(picture, dx, dy);
    screen_begin();
    stars();
}

static void enter(void) {
    int i;
    static u8 once;
    if (!once) falls_init(), once = 1;
    screen_pack(BIG, PICTURES);
    screen_colours(colours, 3);
    for (i = 0; i < SHOTS; i++) shots[i].on = 0;
    for (i = 0; i < BITS; i++) bits[i].on = 0;
    flocks[0].on = flocks[1].on = 0;
    made = 0;
    wanted = ship.demo ? 3 : 5;
    since = 0;
    next_shot = 0;
    next_bolt = 120;
    height = 18 << 8;
    around_v = 0;
}

static const struct { u8 kind; u16 tilt; s16 speed; u8 far; } plan[] = {
    {CUBE, 4600, 120, 12}, {WHEEL, 62000, 140, 11}, {SNAKE, 9000, 170, 11}, {CUBE, 60000, -130, 11},
    {SNAKE, 58000, -190, 12}, {WHEEL, 12000, 180, 10}, {CUBE, 3000, 200, 13}, {SNAKE, 5000, 220, 10},
};

static int frame(u16 t, int n) {
    u16 in = input();
    int i;
    since += n;
    for (i = 0; i < 2; i++)         /* the first ones alone, then two at a time */
        if (!flocks[i].on && made < wanted && since > (made ? 50 : 60) && (made > 2 || !flocks[i ^ 1].on)) {
            int k = made % 8;
            flock_new(&flocks[i], plan[k].kind, (u16)(ring_around + 32768 + (i ? 9000 : -9000)), plan[k].tilt, plan[k].speed, plan[k].far * ONE);
            made++;
            since = 0;
        }
    if (ship.self) {                /* it flies by itself */
        int want_x = sine[(t >> 1) & 255] >> 6, want_y = 40 + (sine[(t >> 2) * 3 & 255] >> 7), h = 13 + (sine[((t * 3 >> 4) + 70) & 255] * 26 >> 14);
        for (i = 0; i < 2; i++) {
            s32 p[3], q[3];
            struct seen s;
            if (!flocks[i].on) continue;
            orbit(&flocks[i], (u16)(flocks[i].turn + flocks[i].speed * LEAD), p);   /* where it will be when a shot gets there */
            to_camera(p, q);
            if (q[2] < 6 * ONE && see(q, 1, &s) && s.scale && (u32)(s.x - 70) < 500 && (u32)(s.y - 30) < 145) {
                want_x = s.x - 320;
                want_y = (s.y - 100) * 2;
                break;
            }
        }
        in = pilot(want_x, want_y, t % 170 < 110);
        height += ((h << 8) - height) * n >> 8;
    }
    ship_steer(in, n, 250, -130, 150);
    around_v += ((ship.x * 3 >> 1) - around_v) * n >> 5;
    ring_around += around_v * n >> 1;
    if (!ship.demo) height += (-ship.y * 64 - height) * n >> 7;
    if (height > (PICTURES - 1) << 8) height = (PICTURES - 1) << 8;
    if (height < -(PICTURES - 1) * 256) height = -(PICTURES - 1) * 256;
    next_shot -= n;
    if ((in & IN_FIRE) && next_shot <= 0) {
        fire();
        next_shot = 11;
    }
    move(n);
    ring_background(height, (-ship.x >> 3) & ~3, -(ship.y >> 4));
    next_bolt -= n;
    if (next_bolt <= 0) {
        next_bolt = 50 + rnd(40) - made * 4;
        i = rnd(2);
        if (!flocks[i].on) i ^= 1;
        if (flocks[i].on) {
            s32 q[3];
            struct seen s;
            to_camera(flocks[i].mid, q);
            if (see(q, 1, &s) && s.scale && (u32)s.x < 640 && (u32)s.y < 200) bolt(s.x - 320, (s.y - 100) * 2, ship.x, ship.y, 46);
        }
    }
    bolts_move(n);
    pieces_move(n);
    things();
    bolts_draw();
    ship_draw(t);
    pieces_draw();
    hud(0, 0);
    return (made >= wanted && !flocks[0].on && !flocks[1].on && since > 120) || t > (ship.demo ? 56 * 28 : 56 * 85);
}

const struct scene ring_scene = {"THE RING", SONG_RING, enter, frame};
