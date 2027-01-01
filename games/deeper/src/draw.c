/* DEEPER - C port of draw.S: flat polygon and Gouraud triangle rasterizers
 * for 256x256 8-bit packed pixel polygon buffer (stride = 256 bytes).
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"

#define LINES 256

u32 draw_page;
s16 inverse[LINES + 2];
int poly_ymin = LINES, poly_ymax = 0;

/* Where the edges are in every line, 16.16 fixed point. */
static s32 edges[3 * (LINES + 2)];
#define RIGHT (LINES + 2)               /* from left_x to right_x */
#define SHADE (2 * (LINES + 2))         /* from left_x to left_s */
#define left_x edges
#define right_x (edges + RIGHT)
#define left_s (edges + SHADE)
#define DOT(table, y) ((int)((const s16 *)(table))[(y) * 2 + 1]) /* the whole part */

static inline void fill_span(u8 *row, int cnt, u8 col) {
    u32 c32 = (u32)col | ((u32)col << 8);
    c32 |= c32 << 16;
    if (cnt >= 8) {
        u32 dwords = (u32)cnt >> 2;
        __asm__ volatile("rep stosl" : "+D"(row), "+c"(dwords) : "a"(c32) : "memory");
        cnt &= 3;
    } else if (cnt >= 4) {
        *(u32 *)row = c32;
        row += 4;
        cnt -= 4;
    }
    if (cnt & 2) {
        *(u16 *)row = (u16)c32;
        row += 2;
    }
    if (cnt & 1) {
        *row = col;
    }
}

static inline void fill_span_2x(u8 *row, int w_px, u32 c32) {
    if (w_px >= 5) {
        u32 dwords = (u32)w_px >> 1;
        __asm__ volatile("rep stosl" : "+D"(row), "+c"(dwords) : "a"(c32) : "memory");
        if (w_px & 1) *(u16 *)row = (u16)c32;
    } else if (w_px == 4) {
        *(u32 *)row = c32;
        *(u32 *)(row + 4) = c32;
    } else if (w_px == 3) {
        *(u32 *)row = c32;
        *(u16 *)(row + 4) = (u16)c32;
    } else if (w_px == 2) {
        *(u32 *)row = c32;
    } else {
        *(u16 *)row = (u16)c32;
    }
}

/* table[y..y + n - 1] = f, f + step, ... as far as these lines are on the screen. */
static inline void fill_steps(s32 *table, int y, int n, s32 f, s32 step) {
    s32 *dst;
    if (y < 0) {
        f += step * -y;
        n += y;
        y = 0;
    }
    if (y + n > LINES) n = LINES - y;
    if (n <= 0) return;
    dst = table + y;
    if (n & 1) {
        *dst++ = f;
        f += step;
    }
    n >>= 1;
    while (n--) {
        dst[0] = f;
        f += step;
        dst[1] = f;
        f += step;
        dst += 2;
    }
}

static inline void step_edge_x(s32 *table, int x, int y, int dx, int dy) {
    if (dy == 1) {
        if ((u32)y < LINES) table[y] = (s32)x << 16;
        return;
    }
    fill_steps(table, y, dy, ((s32)x << 16) + 0x8000, ((s32)dx * (s32)inverse[dy]) << 1); /* 16.16 */
}

void polygons_draw(const s16 *list) {
    const s16 *p = list;
    u8 *fb = (u8 *)draw_page;
    u8 direct = draw_direct;

    __asm__ volatile("cld");

    for (;;) {
        int colour_raw = *p++;
        int n, x0, y0, ymin, ymax, i, outside;
        u8 col;
        u32 c32;
        if (colour_raw == 0) break;
        col = (u8)(colour_raw & 0xFF);
        n = *p++;
        x0 = *p++;
        y0 = *p++;
        ymin = ymax = y0;
        outside = x0 | (LINES - x0);

        for (i = 0; i <= n; i++) {
            int x1 = *p++;
            int y1 = *p++;
            int dy = y1 - y0;
            outside |= x1 | (LINES - x1);
            if (dy > 0) {
                if (y1 > ymax) ymax = y1;
                step_edge_x(right_x, x0, y0, x1 - x0, dy);
            } else if (dy < 0) {
                if (y1 < ymin) ymin = y1;
                step_edge_x(left_x, x1, y1, x0 - x1, -dy);
            }
            x0 = x1;
            y0 = y1;
        }

        if (ymin < 0) ymin = 0;
        if (ymax > LINES) ymax = LINES;
        if (ymax <= ymin) continue;
        if (ymin < poly_ymin) poly_ymin = ymin;
        if (ymax > poly_ymax) poly_ymax = ymax;

        if (direct) {
            u8 *row_ptr = fb + row_off_lut[ymin];
            const s16 *lp = (const s16 *)(left_x + ymin) + 1;
            const s16 *rp = (const s16 *)(right_x + ymin) + 1;
            const s16 *end = lp + (ymax - ymin) * 2;
            int lx, w;
            c32 = (u32)col | ((u32)col << 8);
            c32 |= c32 << 16;
            if (outside < 0) {
                for (i = ymin; i < ymax; i++) {
                    if (left_x[i] < 0) left_x[i] = 0;
                    if (right_x[i] > LINES << 16) right_x[i] = LINES << 16;
                }
            }
            if (ymin & 1) goto odd;
            for (;;) {
                lx = *lp;
                w = *rp - lx;
                if (w > 0) {
                    u8 *r0 = row_ptr + (lx << 1);
                    fill_span_2x(r0, w, c32);
                    fill_span_2x(r0 + 640, w, c32);
                }
                row_ptr += 1280;
                lp += 2;
                rp += 2;
                if (lp == end) break;
            odd:
                lx = *lp;
                w = *rp - lx;
                if (w > 0) fill_span_2x(row_ptr + (lx << 1), w, c32);
                row_ptr += 640;
                lp += 2;
                rp += 2;
                if (lp == end) break;
            }
        } else {
            for (i = ymin; i < ymax; i++) {
                int lx = DOT(left_x, i);
                int rx = DOT(right_x, i);
                if (lx < 0) lx = 0;
                if (rx > LINES) rx = LINES;
                if (rx > lx) {
                    fill_span(fb + ((u32)i << 8) + lx, rx - lx, col);
                }
            }
        }
    }
}

static u32 shade_4[256];                  /* a shade as two dots: four times the same byte */

/* cnt dots from r0 on whose shades are all within 1..231, in one line or in
 * two. Two dots at a time get the shade between them. */
static inline void shade_row(u16 *r0, int cnt, s32 fs, s32 ds, int both) {
    u32 *to = (u32 *)r0, *end = to + (cnt >> 1);
    u32 f = (u32)(fs + (ds >> 1)) >> 8, step = (u32)ds >> 7;     /* 8 bits of fraction will do */
    if ((cnt >> 1) & 1) {
        u32 two = shade_4[(u8)(f >> 8)];
        f += step;
        to[0] = two;
        if (both) to[160] = two;
        to++;
    }
    while (to != end) {
        u32 two = shade_4[(u8)(f >> 8)];
        f += step;
        to[0] = two;
        if (both) to[160] = two;
        two = shade_4[(u8)(f >> 8)];
        f += step;
        to[1] = two;
        if (both) to[161] = two;
        to += 2;
    }
    if (cnt & 1) {
        u16 one = (u16)shade_4[(u8)(f >> 8)];
        *(u16 *)to = one;
        if (both) *(u16 *)(to + 160) = one;
    }
}

/* One side of a triangle from point a to b, all of it on the screen: down is
 * the right end of the lines, up is the left end with its shade. */
static inline void side(const s16 *a, const s16 *b) {
    int dy = b[1] - a[1];
    if (dy > 0) {
        s32 *to = edges + a[1], *end = to + dy;
        s32 x = ((s32)a[0] << 16) + 0x8000, dx = ((b[0] - a[0]) * (s32)inverse[dy]) << 1;
        do {
            to[RIGHT] = x;
            x += dx;
        } while (++to != end);
    } else if (dy < 0) {
        s32 *to = edges + b[1], *end = edges + a[1];
        s32 inv = inverse[-dy];
        s32 x = ((s32)b[0] << 16) + 0x8000, dx = ((a[0] - b[0]) * inv) << 1;
        s32 s = ((s32)b[2] << 16) + 0x8000, ds = ((a[2] - b[2]) * inv) << 1;
        do {
            to[0] = x;
            x += dx;
            to[SHADE] = s;
            s += ds;
        } while (++to != end);
    }
}

void mesh_draw(const s16 *faces, const s16 (*points)[4]) {
    const s16 *f = faces;
    u8 *fb = (u8 *)draw_page;
    u8 direct = draw_direct;
    const u8 *base = (const u8 *)points;

    if (!shade_4[1]) {
        u32 k;
        for (k = 0; k < 256; k++) shade_4[k] = k * 0x01010101UL;
    }

    for (;;) {
        s16 o0, o1, o2;
        const s16 *p0, *p1, *p2;
        s16 x0, y0, s0, x1, y1, s1, x2, y2, s2;
        s16 dx1, dy1, dx2, dy2;
        s32 area, num, ds_dx;
        s16 vx[4], vy[4], vs[4];
        int ymin, ymax, i;

        o0 = *f++;
        if (o0 < 0) break;
        o1 = *f++;
        o2 = *f++;
        p0 = (const s16 *)(base + o0);
        p1 = (const s16 *)(base + o1);
        p2 = (const s16 *)(base + o2);

        x0 = p0[0]; y0 = p0[1]; s0 = p0[2];
        x1 = p1[0]; y1 = p1[1]; s1 = p1[2];
        x2 = p2[0]; y2 = p2[1]; s2 = p2[2];

        dx1 = x1 - x0; dy1 = y1 - y0;
        dx2 = x2 - x0; dy2 = y2 - y0;
        area = (s32)dx1 * dy2 - (s32)dy1 * dx2;
        if (area <= 0) continue;

        /* Horizontal shade gradient (16.16 fixed point per pixel). */
        num = (s32)(s1 - s0) * dy2 - (s32)(s2 - s0) * dy1;
        ds_dx = (num << 16) / area;

        /* At the ends of a line the shade can be this far outside of the three. */
        i = ((ds_dx < 0 ? -ds_dx : ds_dx) >> 15) + 2;
        if (direct && ((s0 - i) | (231 - i - s0) | (s1 - i) | (231 - i - s1) | (s2 - i) | (231 - i - s2) |
                       x0 | (LINES - x0) | x1 | (LINES - x1) | x2 | (LINES - x2) |
                       y0 | (LINES - y0) | y1 | (LINES - y1) | y2 | (LINES - y2)) >= 0) {
            /* No dot can be outside of the screen or of the shades. */
            const s32 *at, *end;
            u8 *row;
            side(p0, p1);
            side(p1, p2);
            side(p2, p0);
            ymin = ymax = y0;
            if (y1 < ymin) ymin = y1; else ymax = y1;
            if (y2 < ymin) ymin = y2;
            if (y2 > ymax) ymax = y2;
            if (ymin < poly_ymin) poly_ymin = ymin;
            if (ymax > poly_ymax) poly_ymax = ymax;
            at = edges + ymin;
            end = edges + ymax;
            row = fb + row_off_lut[ymin];
            if (ymin & 1) goto odd;
            for (;;) {
                int lx = ((const s16 *)at)[1], cnt = ((const s16 *)(at + RIGHT))[1] - lx;
                if (cnt > 0) shade_row((u16 *)row + lx, cnt, at[SHADE], ds_dx, 1);
                row += 1280;
                if (++at == end) break;
            odd:
                lx = ((const s16 *)at)[1];
                cnt = ((const s16 *)(at + RIGHT))[1] - lx;
                if (cnt > 0) shade_row((u16 *)row + lx, cnt, at[SHADE], ds_dx, 0);
                row += 640;
                if (++at == end) break;
            }
            continue;
        }

        vx[0] = x0; vy[0] = y0; vs[0] = s0;
        vx[1] = x1; vy[1] = y1; vs[1] = s1;
        vx[2] = x2; vy[2] = y2; vs[2] = s2;
        vx[3] = x0; vy[3] = y0; vs[3] = s0;

        ymin = ymax = y0;
        for (i = 0; i < 3; i++) {
            s16 ax = vx[i], ay = vy[i], as_ = vs[i];
            s16 bx = vx[i + 1], by = vy[i + 1], bs = vs[i + 1];
            s16 dy = by - ay;
            if (dy > 0) {
                if (by > ymax) ymax = by;
                step_edge_x(right_x, ax, ay, bx - ax, dy);
            } else if (dy < 0) {
                s16 udy = -dy;
                s32 fs = ((s32)bs << 16) + 0x8000;
                s32 fds = ((s32)(as_ - bs) * (s32)inverse[udy]) << 1;
                if (by < ymin) ymin = by;
                step_edge_x(left_x, bx, by, ax - bx, udy);
                fill_steps(left_s, by, udy, fs, fds);
            }
        }

        if (ymin < 0) ymin = 0;
        if (ymax > LINES) ymax = LINES;
        if (ymax <= ymin) continue;
        if (ymin < poly_ymin) poly_ymin = ymin;
        if (ymax > poly_ymax) poly_ymax = ymax;

        if (direct) {
            for (i = ymin; i < ymax; i++) {
                int lx = DOT(left_x, i);
                int rx = DOT(right_x, i);
                s32 fs = left_s[i];
                if (lx < 0) {
                    fs += ds_dx * (-lx);
                    lx = 0;
                }
                if (rx > LINES) rx = LINES;
                if (rx > lx) {
                    u16 *r0 = (u16 *)(fb + row_off_lut[i] + (lx << 1));
                    int cnt = rx - lx;
                    s32 last = fs + ds_dx * (cnt - 1);
                    if (ds_dx < (1 << 22) && ds_dx > -(1 << 22) && fs >= 1 << 16 && fs < 232 << 16 &&
                        last >= 1 << 16 && last < 232 << 16) {
                        /* Both ends are inside, so all of it is. */
                        shade_row(r0, cnt, fs, ds_dx, !(i & 1));
                    } else if ((i & 1) == 0) {
                        u16 *r1 = r0 + 320;
                        while (cnt--) {
                            s32 sv = fs >> 16;
                            u16 p;
                            if (sv < 1) sv = 1;
                            else if (sv > 231) sv = 231;
                            p = dup_b[(u8)sv];
                            *r0++ = p;
                            *r1++ = p;
                            fs += ds_dx;
                        }
                    } else {
                        while (cnt--) {
                            s32 sv = fs >> 16;
                            if (sv < 1) sv = 1;
                            else if (sv > 231) sv = 231;
                            *r0++ = dup_b[(u8)sv];
                            fs += ds_dx;
                        }
                    }
                }
            }
        } else {
            for (i = ymin; i < ymax; i++) {
                int lx = DOT(left_x, i);
                int rx = DOT(right_x, i);
                s32 fs = left_s[i];
                if (lx < 0) {
                    fs += ds_dx * (-lx);
                    lx = 0;
                }
                if (rx > LINES) rx = LINES;
                if (rx > lx) {
                    u8 *row = fb + ((u32)i << 8) + lx;
                    int cnt = rx - lx;
                    while (cnt--) {
                        s32 sv = fs >> 16;
                        if (sv < 1) sv = 1;
                        else if (sv > 231) sv = 231;
                        *row++ = (u8)sv;
                        fs += ds_dx;
                    }
                }
            }
        }
    }
}
