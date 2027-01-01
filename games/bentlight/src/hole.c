/* The bent way of light: from a point in space to the screen. The tables come from tools/mkhole.py.
 * Copyright (c) 2027 haruka_apps. MIT License. */
#include "game.h"

extern const s32 stars_at[2][2048], things_at[2][48][512];
#define STARS 420
extern const s16 star_list[STARS][4], fine_sine[1024];
extern const u16 row_of[8192], far_of[8192], first_star[64];
static u16 facing;
extern const s32 elevations[PICTURES];
int cam_out[3], cam_right[3], cam_up[3], mid_x = 320, mid_y = 100;

/* Square root of a whole number. */
u32 root(u32 v) {
    u32 r = 0, b = 1UL << 30;
    while (b > v) b >>= 2;
    for (; b; b >>= 2) {
        if (v >= r + b) {
            v -= r + b;
            r = (r >> 1) + b;
        } else r >>= 1;
    }
    return r;
}

void camera(u16 around, int picture) {
    static s16 cosines[PICTURES];
    int sa = sin14(around), ca = cos14(around), se, ce, k = picture < 0 ? -1 - picture : picture;
    facing = around;
    se = elevations[k];
    if (!cosines[k]) cosines[k] = (s16)root(16384UL * 16384 - se * se);
    ce = cosines[k];
    if (picture < 0) se = -se;
    cam_out[0] = (ce * ca) >> 14;
    cam_out[1] = (ce * sa) >> 14;
    cam_out[2] = se;
    cam_right[0] = -sa;
    cam_right[1] = ca;
    cam_right[2] = 0;
    cam_up[0] = -(se * ca) >> 14;
    cam_up[1] = -(se * sa) >> 14;
    cam_up[2] = ce;
}

/* Stars are so far away that only their direction counts. Every one is seen twice: once on its own
 * side of the hole, once more, close to the edge, on the other side. They are sorted by their
 * direction around the axis of the disk, so only those ahead are looked at. */
void stars(void) {
    u16 behind = (u16)(facing + 32768), from = (u16)(behind - 12288);
    int i = first_star[from >> 10], se = cam_out[2], ce = cam_up[2], n;
    for (n = STARS; n--; i++) {
        const s16 *s;
        u16 d;
        int c, x, y, g, k;
        if (i == STARS) i = 0;
        s = star_list[i];
        d = (u16)((u16)s[0] - behind);
        if ((u16)(d + 12288) > 24576) {
            if (n < STARS - 20) break;
            continue;
        }
        k = -((s[1] * fine_sine[((d >> 6) + 256) & 1023]) >> 14);   /* towards the camera */
        c = 16384 + ((k * ce + s[2] * se) >> 14);
        if (c >= 8192) continue;
        if (c < 0) c = 0;
        x = -((s[1] * fine_sine[d >> 6]) >> 14);
        y = (s[2] * ce - k * se) >> 14;
        k = c < 1024 ? c : 1024 + (c >> 5);
        g = stars_at[0][k];
        if (g) star(mid_x + ((x * g) >> 20), mid_y - ((y * g) >> 21), s[3]);
        if (c < 2600 && (g = stars_at[1][k])) star(mid_x - ((x * g) >> 20), mid_y + ((y * g) >> 21), 0);
    }
}

/* From the axes of the world to those of the camera: right, up, towards it. */
void to_camera(const s32 *p, s32 *q) {
    q[0] = (p[0] * cam_right[0] + p[1] * cam_right[1]) >> 14;
    q[1] = (p[0] * cam_up[0] + p[1] * cam_up[1] + p[2] * cam_up[2]) >> 14;
    q[2] = (p[0] * cam_out[0] + p[1] * cam_out[1] + p[2] * cam_out[2]) >> 14;
}

int see(const s32 *q, int ways, struct seen *s) {
    int x = q[0], y = q[1], a = q[2], row, part, c, k, f, way;
    u32 r2 = ((u32)(x * x) + (u32)(y * y) + (u32)(a * a)) >> 8;
    if (r2 >= 262144) return 0;
    r2 = r2 < 65536 ? r2 >> 4 : 4096 + (r2 >> 6);
    row = row_of[r2];
    part = row & 255;
    c = 16384 + (a << 14) / (int)far_of[r2];
    if (c < 0) c = 0;
    if (c < 512) k = c >> 1, f = 0;
    else {
        k = 256 + ((c - 512) >> 7);
        f = (c - 512) & 127;
        if (k > 507) return 0;
    }
    k += (row >> 8) * 512;
    for (way = 0; way < ways; way++, s++) {
        const s32 *t = things_at[way][0] + k;
        s32 h = t[0], h1 = t[512];
        s->scale = 0;
        if (!h || !h1) continue;
        if (f && t[1] && t[513]) {
            h += ((t[1] - h) * f) >> 7;
            h1 += ((t[513] - h1) * f) >> 7;
        }
        h += (((h1 - h) >> 4) * part) >> 4;
        if (way) x = -x, y = -y;
        s->x = (s16)(mid_x + (x * h >> 16));
        s->y = (s16)(mid_y - (y * h >> 17));
        s->scale = h;
    }
    return 1;
}
