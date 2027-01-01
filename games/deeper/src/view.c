/* DEEPER - C port of view.S: cached 3D transform, projection, backface cull,
 * distance darkening, and clipping dispatch.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"

s16 view_matrix[3][3];
s16 view_offset[3];
u16 view_stamp;

_Static_assert(sizeof(struct point) == 16, "struct point size");
_Static_assert(__builtin_offsetof(struct point, x) == 8 && __builtin_offsetof(struct point, y) == 10, "point x,y layout");

static inline void turn_coord(struct coordinate *c, int col, u16 stamp) {
    s32 val = c->value;
    const s16 *m = view_matrix[col];
    c->stamp = stamp;
    if (col == 2) {
        c->turned[0] = (s16)(((val * (s32)m[0]) >> 15) + view_offset[0]);
        c->turned[1] = (s16)(((val * (s32)m[1]) >> 15) + view_offset[1]);
        c->turned[2] = (s16)(((val * (s32)m[2]) >> 15) + view_offset[2]);
    } else {
        c->turned[0] = (s16)((val * (s32)m[0]) >> 15);
        c->turned[1] = (s16)((val * (s32)m[1]) >> 15);
        c->turned[2] = (s16)((val * (s32)m[2]) >> 15);
    }
}

__attribute__((noinline))
static void transform_point(u8 *cbase, struct point *p, u16 stamp) {
    struct coordinate *cx = (struct coordinate *)(cbase + p->at[0]);
    struct coordinate *cy = (struct coordinate *)(cbase + p->at[1]);
    struct coordinate *cz = (struct coordinate *)(cbase + p->at[2]);
    int x, y, z;
    u32 code = 0;

    p->stamp = stamp;
    if (cx->stamp != stamp) turn_coord(cx, 0, stamp);
    if (cy->stamp != stamp) turn_coord(cy, 1, stamp);
    if (cz->stamp != stamp) turn_coord(cz, 2, stamp);

    x = (s16)(cx->turned[0] + cy->turned[0] + cz->turned[0]);
    y = (s16)(cx->turned[1] + cy->turned[1] + cz->turned[1]);
    z = (s16)(cx->turned[2] + cy->turned[2] + cz->turned[2]);
    p->z = (s16)z;

    if (z < 256) {
        p->x = 0;
        p->y = 0;
        p->code = 16;
        return;
    }
    if (z > 32766) z = 32766;
    {
        s32 recip = view_reciprocal[(u32)z >> 1];
        int sx = (s16)(((x * recip) >> 15) + 128);
        int sy = (s16)(((y * recip) >> 15) + 128);
        if (sx < 0) code |= 1;
        else if (sx > 256) code |= 2;
        if (sy < 0) code |= 4;
        else if (sy > 256) code |= 8;
        p->x = (s16)sx;
        p->y = (s16)sy;
        p->code = (u16)code;
    }
}

s16 *collect(const struct view *v, const void *polygons, const u16 *list, s16 *out) {
    u32 count = *list++;
    const u8 *pbase = (const u8 *)polygons;
    u8 *ptbase = (u8 *)v->points;
    u8 *cbase = (u8 *)v->coordinates;
    const u16 stamp = view_stamp;
    s16 *o = out;
    u32 i;

    for (i = 0; i < count; i++) {
        u32 poff = *list++;
        const u16 *poly = (const u16 *)(pbase + poff);
        u32 n_minus_1 = poly[0];
        u32 flags = poly[3];
        u32 and_code = 0xFFFF;
        u32 or_code = 0;
        s16 *start = o;
        const u16 *vp = poly + 4;
        u32 k;

        o++; /* reserve color slot */
        *o++ = (s16)n_minus_1;

        for (k = 0; k <= n_minus_1; k++) {
            struct point *pt = (struct point *)(ptbase + *vp++);
            u32 c;
            if (pt->stamp != stamp) transform_point(cbase, pt, stamp);
            *(u32 *)o = *(const u32 *)&pt->x;
            o += 2;
            c = pt->code;
            or_code |= c;
            and_code &= c;
        }

        if (and_code != 0) {
            o = start;
            continue;
        }
        /* Duplicate first point to close loop */
        *(u32 *)o = *(const u32 *)(start + 2);
        o += 2;

        if (or_code != 0) {
            int kept;
            if (!(or_code & 16) && (flags & 2)) {
                s32 x0 = start[2], y0 = start[3];
                s32 x1 = start[4], y1 = start[5];
                s32 x2 = start[6], y2 = start[7];
                if ((x1 - x0) * (y2 - y0) - (y1 - y0) * (x2 - x0) <= 0) {
                    o = start;
                    continue;
                }
            }
            kept = clip(v, poly, start + 1);
            if (kept == 0) {
                o = start;
                continue;
            }
            o = start + 4 + kept * 2;
        } else if (flags & 2) {
            s32 x0 = start[2], y0 = start[3];
            s32 x1 = start[4], y1 = start[5];
            s32 x2 = start[6], y2 = start[7];
            if ((x1 - x0) * (y2 - y0) - (y1 - y0) * (x2 - x0) <= 0) {
                o = start;
                continue;
            }
        }

        {
            s16 col = (s16)poly[2];
            if (flags & 1) {
                const struct point *pt0 = (const struct point *)(ptbase + poly[4]);
                /* Matches 68k big-endian `move.b P_Z(pt)` reading the signed MSB (z >> 8). */
                s16 d = pt0->z >> 8;
                if (d >= 0) {
                    d >>= (flags & 4) ? 1 : 2;
                    col -= d;
                    if (col < (s16)poly[1]) col = (s16)poly[1];
                }
            }
            start[0] = col;
        }
    }
    *o = 0;
    return o;
}
