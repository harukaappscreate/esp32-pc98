/* Screen: pictures as runs of dots, letters, stars, balls, polygons, colours that flow.
 * Copyright (c) 2027 haruka_apps. MIT License. */
#include "game.h"

#define PAGE(n) ((u8 *)0xF0000000 + (n) * 0x40000)
#define WIDE 800                   /* the pictures */
#define HIGH 240

extern const u8 balls[], wave[];
extern s16 sine_data[];
s16 sine[256];
volatile u16 ticks;
static volatile u8 flip_wanted;
static u8 back = 1;
volatile u32 pictures_shown;
u8 *page = PAGE(1), *page_before = PAGE(0);
static const u8 *pictures;
void (*screen_done_hook)(void);
static int many;
static const u32 *volatile ramp;
static volatile int ramp_speed;

struct view { int picture, dx, dy; };
static struct shown {
    struct view v;
    u16 n_rects, n_stars;
    struct { s16 x0, y0, x1, y1; } rect[96];
    u8 *star[200];
} shown[2];
static int want, want_x, want_y;

/* ------------------------------------------------------------ vertical blank */

struct idt_entry { u16 off_lo, sel; u8 zero, attr; u16 off_hi; } __attribute__((packed));
struct idtr { u16 limit; u32 base; } __attribute__((packed));
static struct idt_entry idt[32];
extern void irq_vsync_stub(void), irq_kbd_stub(void), irq_dummy_stub(void);

static void gate(int vec, void (*fn)(void)) {
    idt[vec].off_lo = (u16)(u32)fn;
    idt[vec].sel = 8;
    idt[vec].attr = 0x8E;
    idt[vec].off_hi = (u16)((u32)fn >> 16);
}

/* 12 steps of brightness, each with 16 colours that are one wave: it runs, and the disk flows. */
static void flow(void) {        /* every second step each time */
    static u16 at;
    static u8 odd;
    const u32 *c = ramp;
    int g, p;
    u8 w[16];
    if (!c) return;
    at += ramp_speed;
    for (p = 0; p < 16; p++) w[p] = wave[(u8)(p * 16 - at)];
    odd ^= 1;
    for (g = odd, c += g * 64; g < 12; g += 2, c += 128) {
        for (p = 0; p < 16; p++) {
            u32 v = c[w[p]];
            outb(0xA8, (u8)(32 + g * 16 + p));
            outb(0xAA, (u8)v);
            outb(0xAC, (u8)(v >> 8));
            outb(0xAE, (u8)(v >> 16));
        }
    }
}

void vsync(void) {
    ticks++;
    if (flip_wanted) {
        outb(0xA4, back);
        back ^= 1;
        flip_wanted = 0;
        pictures_shown++;
    }
    sound_tick();
#ifndef NO_FLOW
    flow();
#endif
}

void colour(int i, int r, int g, int b) {
    outb(0xA8, (u8)i);
    outb(0xAA, (u8)g);
    outb(0xAC, (u8)r);
    outb(0xAE, (u8)b);
}

void screen_colours(const u32 *from, int speed) {
    int i;
    ramp = 0;
    for (i = 32; i < 224; i++) colour(i, 0, 0, 0);
    ramp_speed = speed;
    ramp = from;
}

void screen_pack(const u8 *from, int count) {
    pictures = from;
    many = count;
    shown[0].v.picture = shown[1].v.picture = 999;
}

void screen_black(void) {
    int i;
    while (flip_wanted) hlt();
    for (i = 0; i < 2; i++) {
        fill4(PAGE(i), 0, 64000);
        shown[i].n_rects = shown[i].n_stars = 0;
        shown[i].v.picture = 999;
    }
}

void screen_init(void) {
    static const u8 ends[4][6] = {{0, 40, 48, 150, 255, 230}, {48, 0, 60, 255, 120, 220}, {90, 50, 0, 255, 250, 190}, {70, 0, 0, 255, 120, 70}};
    struct idtr d;
    int i, k;
    outb(0x6A, 0x07);              /* 256 colours, dots in one piece at F0000000 */
    outb(0x6A, 0x21);
    outb(0x6A, 0x69);
    outb(0x6A, 0x06);
    outb(0xA2, 0x0D);
    outb(0xA4, 0x00);
    outb(0x62, 0x0C);              /* no text */
    for (i = 0; i < 256; i++) {
        sine[i] = sine_data[i];
        colour(i, 0, 0, 0);
    }
    for (i = 0; i < 12; i++) colour(1 + i, 12 + i * 22, 16 + i * 20, 34 + i * 16);  /* the ship */
    colour(13, 112, 120, 165);     /* stars, letters */
    colour(14, 180, 190, 230);
    colour(15, 255, 255, 255);
    for (i = 0; i < 4; i++) colour(16 + i, 60 + i * 60, 120 + i * 45, 255);         /* its engines */
    colour(20, 255, 60, 40);
    colour(21, 70, 255, 220);
    colour(22, 40, 44, 60);
    for (k = 0; k < 4; k++)
        for (i = 0; i < 8; i++) {
            const u8 *e = ends[k];
            colour(224 + k * 8 + i, e[0] + (e[3] - e[0]) * i / 7, e[1] + (e[4] - e[1]) * i / 7, e[2] + (e[5] - e[2]) * i / 7);
        }
    screen_black();
    for (i = 0; i < 32; i++) gate(i, irq_dummy_stub);
    gate(0x09, irq_kbd_stub);
    gate(0x0A, irq_vsync_stub);
    d.limit = sizeof(idt) - 1;
    d.base = (u32)idt;
    __asm__ volatile("lidt %0" : : "m"(d));
    outb(0x00, 0x11);
    outb(0x02, 0x08);
    outb(0x02, 0x80);
    outb(0x02, 0x01);
    outb(0x02, 0xF9);
    outb(0x0A, 0xFF);
    outb(0x64, 0x00);
    sti();
}

/* ------------------------------------------------------------ the disk */

/* One line of a picture, or 0 if there is nothing. */
static const u8 *line_of(const struct view *v, int y) {
    int row, k = v->picture;
    if (k < 0) {
        k = -1 - k;
        row = HIGH / 2 - 1 + (100 + v->dy - y);
    } else row = y - 100 - v->dy + HIGH / 2;
    if ((u32)row >= HIGH || k >= many) return 0;
    return pictures + ((const u32 *)pictures)[many + k * HIGH + row];
}

/* The dwords x0..x1 - 1 of a line as they are without anything in front. */
static void line_back(const struct shown *s, int y, int x0, int x1) {
    const u8 *l = line_of(&s->v, y);
    u32 *to = (u32 *)(page + y * 1280);
    int at = x0;
#ifndef NO_DISK
    if (l)
#else
    if (0)
#endif
    {
        int n = *l++, shift = (s->v.dx >> 2) - (WIDE - 640) / 8;
        const u8 *dots = (const u8 *)(((u32)l + n * 2 + 3) & ~3UL);
        for (; n--; l += 2) {
            int a = l[0] + shift, b = a + l[1];
            const u8 *d = dots;
            dots += l[1] * 4;
            if (b <= at) continue;
            if (a >= x1) break;
            if (a < at) {
                d += (at - a) * 4;
                a = at;
            }
            if (b > x1) b = x1;
            if (a > at) {
                fill4(to + at, 0, a - at);
                fill4(to + 160 + at, 0, a - at);
            }
            copy4(to + a, d, b - a);
            copy4(to + 160 + a, d, b - a);
            at = b;
        }
    }
#ifdef NO_DISK
    return;
#endif
    if (at < x1) {
        fill4(to + at, 0, x1 - at);
        fill4(to + 160 + at, 0, x1 - at);
    }
}

static inline void black(u32 *to, int a, int b) {
    if (a < 0) a = 0;
    if (b > 160) b = 160;
    for (; a < b; a++) to[a] = to[a + 160] = 0;
}

/* A line of the new picture over the same line of the old one. In front of it all is black already.
 * What was there and is not any more becomes black; then the new runs. */
static void line_new(u32 *to, const u8 *l, const u8 *o, int shift0, int shift) {
    const u8 *dots, *r;
    int n = l ? *l++ : 0, m = o ? *o++ : 0, k;
    if (m == 1 && n == 1) {         /* as nearly always */
        int a = o[0] + shift0, b = a + o[1], c = l[0] + shift, d = c + l[1];
        if (a < c) black(to, a, c < b ? c : b);
        if (b > d) black(to, d > a ? d : a, b);
    } else
        for (; m--; o += 2) {       /* every old run without the new ones */
            int a = o[0] + shift0, b = a + o[1];
            for (k = n, r = l; k--; r += 2) {
                int c = r[0] + shift, d = c + r[1];
                if (d <= a) continue;
                if (c >= b) break;
                if (c > a) black(to, a, c);
                a = d;
                if (a >= b) break;
            }
            if (a < b) black(to, a, b);
        }
    if (!n) return;
    dots = (const u8 *)(((u32)l + n * 2 + 3) & ~3UL);
    for (; n--; l += 2) {
        int a = l[0] + shift, c = l[1];
        const u8 *d = dots;
        dots += c * 4;
        if (a < 0) {
            d -= a * 4;
            c += a;
            a = 0;
        }
        if (a + c > 160) c = 160 - a;
        if (c <= 0) continue;
        copy4(to + a, d, c);
        copy4(to + 160 + a, d, c);
    }
}

/* Where the offsets of the lines are: the one of line 0, and the way to the next. */
static const u32 *offsets(const struct view *v, int *row, int *step) {
    int k = v->picture < 0 ? -1 - v->picture : v->picture;
    *step = v->picture < 0 ? -1 : 1;
    *row = v->picture < 0 ? HIGH / 2 - 1 + 100 + v->dy : HIGH / 2 - 100 - v->dy;
    return (const u32 *)pictures + many + k * HIGH;
}

void screen_view(int picture, int dx, int dy) {
    want = picture;
    want_x = dx & ~3;
    want_y = dy;
}

static struct shown *hidden(void) {
    struct shown *s;
    int i;
    while (flip_wanted) hlt();
    page = PAGE(back);
    page_before = PAGE(back ^ 1);
    s = &shown[back];
    for (i = 0; i < s->n_stars; i++) {
        *(u16 *)s->star[i] = 0;
        *(u16 *)(s->star[i] + 640) = 0;
    }
    return s;
}

static void rects_black(const struct shown *s) {
    int i, y;
    for (i = 0; i < s->n_rects; i++) {
        int x0 = s->rect[i].x0, n = s->rect[i].x1 - x0;
        u32 *to = (u32 *)(page + s->rect[i].y0 * 1280) + x0;
        for (y = s->rect[i].y1 - s->rect[i].y0; y--; to += 320) {
            fill4(to, 0, n);
            fill4(to + 160, 0, n);
        }
    }
}

void screen_open(void) {
    struct shown *s = hidden();
    rects_black(s);
    s->n_rects = s->n_stars = 0;
}

void screen_begin(void) {
    struct shown *s = hidden();
    int i, y;
    if (s->v.picture == want && s->v.dx == want_x && s->v.dy == want_y) {
        for (i = 0; i < s->n_rects; i++)
            for (y = s->rect[i].y0; y < s->rect[i].y1; y++) line_back(s, y, s->rect[i].x0, s->rect[i].x1);
    } else {
        struct view old = s->v;
        int shift, shift0 = (old.dx >> 2) - (WIDE - 640) / 8, row, step, row0, step0, had = old.picture != 999;
        const u32 *at, *at0;
        rects_black(s);
        s->v.picture = want;
        s->v.dx = want_x;
        s->v.dy = want_y;
        shift = (want_x >> 2) - (WIDE - 640) / 8;
        at = offsets(&s->v, &row, &step);
        at0 = offsets(&old, &row0, &step0);
        for (y = 0; y < 200; y++, row += step, row0 += step0)
            line_new((u32 *)(page + y * 1280), (u32)row < HIGH ? pictures + at[row] : 0,
                     had && (u32)row0 < HIGH ? pictures + at0[row0] : 0, shift0, shift);
    }
    s->n_rects = s->n_stars = 0;
}

void screen_end(void) {
    __asm__ volatile("" ::: "memory");
    flip_wanted = 1;
}

void touched(int x0, int y0, int x1, int y1) {
    struct shown *s = &shown[back];
    int n = s->n_rects;
    x0 >>= 2;
    x1 = (x1 + 3) >> 2;
    if (x0 < 0) x0 = 0;
    if (y0 < 0) y0 = 0;
    if (x1 > 160) x1 = 160;
    if (y1 > 200) y1 = 200;
    if (x0 >= x1 || y0 >= y1 || n >= 96) return;
    s->rect[n].x0 = (s16)x0;
    s->rect[n].y0 = (s16)y0;
    s->rect[n].x1 = (s16)x1;
    s->rect[n].y1 = (s16)y1;
    s->n_rects++;
}

/* ------------------------------------------------------------ small things */

/* 8 x 8 letters, every dot twice as wide and two lines high: readable on a small display, too. */
void big(int x, int line, const char *s, int c) {
    int x0 = x;
    u32 v = (u32)c * 0x0101;
    for (; *s; s++, x += 16) {
        const u8 *f = font[(u8)*s - 32];
        u16 *to = (u16 *)(page + line * 1280 + x);
        int y, i;
        if (*s == ' ' || (u32)x > 624) continue;
        for (y = 0; y < 8; y++, to += 640) {
            int bits = f[y];
            for (i = 0; bits; i++, bits = (bits << 1) & 255)
                if (bits & 128) to[i] = to[i + 320] = (u16)v;
        }
    }
    touched(x0, line, x, line + 8);
}

void big_number(int x, int line, u32 v, int digits, int c) {
    char s[12];
    s[digits] = 0;
    while (digits--) {
        s[digits] = (char)('0' + v % 10);
        v /= 10;
    }
    big(x, line, s, c);
}

void bar(int x, int line, int n, int of, int c) {
    int y;
    for (y = line; y < line + 4; y++) {
        u32 *to = (u32 *)(page + y * 1280) + (x >> 2);
        fill4(to, (u32)c * 0x01010101, n);
        fill4(to + 160, (u32)c * 0x01010101, n);
        fill4(to + n, 22 * 0x01010101, of - n);
        fill4(to + 160 + n, 22 * 0x01010101, of - n);
    }
    touched(x, line, x + of * 4, line + 4);
}

void star(int x, int y, int brightness) {
    struct shown *s = &shown[back];
    u8 *p;
    if ((u32)x >= 638 || (u32)y >= 200) return;
    p = page + y * 1280 + x;
    if (*(u16 *)p || s->n_stars >= 200) return;
    *(u16 *)p = *(u16 *)(p + 640) = (u16)((13 + brightness) * 0x101);
    s->star[s->n_stars++] = p;
}

void ball(int x, int y, int size, int c) {
    const u8 *b;
    int rows, k, y0;
    k = size < 20 ? (size >> 1) - 1 : size < 24 ? 9 : 10 + ((size - 24) >> 2);
    if (k < 0) k = 0;
    if (k > 14) k = 14;
    b = balls + ((const u16 *)balls)[c * 15 + k];
    rows = *b++;
    y0 = y -= rows >> 1;
    if (x < 24 || x > 616) return;
    for (k = rows; k--; y++) {
        int a = x + (s8)b[0], n = b[1];
        b += 2;
        if ((u32)y < 200) {
            u8 *to = page + y * 1280 + a;
            const u8 *from = b;
            int i = n;
            for (; i >= 4; i -= 4, to += 4, from += 4) *(u32 *)to = *(u32 *)(to + 640) = *(const u32 *)from;
            if (i & 2) {
                *(u16 *)to = *(u16 *)(to + 640) = *(const u16 *)from;
                to += 2;
                from += 2;
            }
            if (i & 1) *to = to[640] = *from;
        }
        b += n;
    }
    size = rows + 1;
    touched(x - size, y0, x + size, y0 + rows);
}

/* Convex, in dots and lines * 16 each. */
void polygon(const s16 (*at)[2], int n, int c) {
    static s16 left[200], right[200];
    int i, lo = 32767, hi = -32768, y;
    u32 v = (u32)c * 0x01010101;
    for (i = 0; i < n; i++) {
        if (at[i][1] < lo) lo = at[i][1];
        if (at[i][1] > hi) hi = at[i][1];
    }
    lo = (lo + 15) >> 4;
    hi = (hi + 15) >> 4;
    if (lo < 0) lo = 0;
    if (hi > 200) hi = 200;
    if (lo >= hi) return;
    for (y = lo; y < hi; y++) left[y] = 640, right[y] = 0;
    for (i = 0; i < n; i++) {
        const s16 *a = at[i], *b = at[i + 1 == n ? 0 : i + 1];
        int y0, y1, x, step;
        if (a[1] > b[1]) {
            const s16 *t = a;
            a = b;
            b = t;
        }
        y0 = (a[1] + 15) >> 4;
        y1 = (b[1] + 15) >> 4;
        if (y0 >= y1) continue;
        step = ((b[0] - a[0]) << 12) / (b[1] - a[1]);      /* dots * 65536 / 16 per 1/16 line */
        x = (a[0] << 12) + ((step * ((y0 << 4) - a[1])) );
        step <<= 4;
        if (y1 > 200) y1 = 200;
        for (; y0 < y1; y0++, x += step) {
            int d = x >> 16;
            if (y0 < 0) continue;
            if (d < left[y0]) left[y0] = (s16)(d < 0 ? 0 : d);
            if (d > right[y0]) right[y0] = (s16)(d > 639 ? 639 : d);
        }
    }
    for (y = lo; y < hi; y++) {
        int x = left[y], e = right[y];
        u8 *p = page + y * 1280 + x;
        if (x >= e) continue;
        e -= x;
        while (((u32)p & 3) && e) *p = p[640] = (u8)v, p++, e--;
        if (e >= 4) {
            fill4(p, v, e >> 2);
            fill4(p + 640, v, e >> 2);
            p += e & ~3;
        }
        for (e &= 3; e--; p++) *p = p[640] = (u8)v;
    }
}
