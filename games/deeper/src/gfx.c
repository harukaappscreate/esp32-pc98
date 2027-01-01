/* DEEPER - PC-9821 PEGC 256-color screen, compositor, VSYNC IRQ2, palette sync.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"
#include "art.h"
#include "sine.h"

#define PEGC_LFB_PAGE0 ((volatile u8 *)0xF0000000)
#define PEGC_LFB_PAGE1 ((volatile u8 *)0xF0040000)

u16 GR_PAL[256];
u16 TX_PAL[256];
u16 pc98_picture[512 * 512];              /* still picture, every dot twice */

volatile u16 ticks, flip_wanted;
u16 frame_time;
void (*blank_hook)(void);

static u16 back;
static u16 last_flip;
static s16 sky_next[2], sky_now[2];
static u16 sprites[2][64][4];
static u16 count[2];
static u8 pictured;
s16 picture_x, picture_y;

/* Unpacked 8-bit background layers and direct-PEGC lookup tables. */
u8 draw_direct;
u32 row_off_lut[256];
u16 dup_b[256];
static u8 art_sky_px[256][512];
static u8 art_sky_2x[256][1024 + 512];    /* 2x horizontally doubled + mirrored for direct PEGC copy */
static u8 art_rings_px[288][320];
static u8 rings_2x[288][(320 + 256) * 2]; /* as they go to the screen, the first 256 dots once more */
static u8 ring_row_ready[288] __attribute__((aligned(4)));
static u8 city_2x[512][1024];             /* night sky of the city, made row by row */
static u8 art_row_ready[256] __attribute__((aligned(4))), city_row_ready[512] __attribute__((aligned(4)));  /* made with the colours of now */
static u8 city_star[50], city_tower[32];
static u8 rings_ready;
static u8 city_ready;
static u8 hud_bg[32][64];
static u8 hud_pal[32][64];
static u32 hud_row_mask;
static u8 tx_map[256];
static u16 tx_dup[256];
static u8 tx_slot_used[256];
static u8 tx_map_dirty = 1;
static u8 sky_remap_dirty = 1;
static u8 last_sky_tx_map[16];
static int page_ymin[2] = {0, 0}, page_ymax[2] = {256, 256};
static u8 hw_pal[256][3];
static u8 hw_pal_sent[256][3];
static u32 hw_key[256];                   /* the colour of a slot in use, else FREE */
#define FREE 0xFFFFFFFFUL
static u16 hw_sum[256];                   /* green + red + blue */
static u8 tx_fixed;                       /* not 0: colour i of the text screen has slot tx_fixed + i */
#define SPARE(i) (((i) >= 1 && (i) <= 20) || ((i) >= 226 && (i) < 232)) /* slots the metal does not use */
static u8 no_free;                        /* none of the slots 1..231 is */
static u8 hw_pal_init;
static u8 gr_used[256];
static u16 last_gr_pal[256];
static u16 last_tx_pal[256];

/* A letter in one colour table, ready to be put on the screen: only the
 * words that have dots, with what stays of the background. */
struct letter { u16 key, n; struct { u32 at, keep, dots; } word[8 * 12 / 2]; };
static struct letter letters[128];

/* 32-bit IDT (vectors 0..16) installed in PC-98 protected mode. */
struct idt_entry {
    u16 off_lo;
    u16 sel;
    u8 zero;
    u8 attr;
    u16 off_hi;
} __attribute__((packed));

struct idtr_desc {
    u16 limit;
    u32 base;
} __attribute__((packed));

static struct idt_entry idt[32];
extern void irq_vsync_stub(void);
extern void irq_kbd_stub(void);
extern void irq_dummy_stub(void);

static void set_idt_gate(int vec, void (*fn)(void)) {
    u32 addr = (u32)fn;
    idt[vec].off_lo = (u16)(addr & 0xFFFF);
    idt[vec].sel = 0x0008;
    idt[vec].zero = 0;
    idt[vec].attr = 0x8E; /* 32-bit interrupt gate, Ring 0, Present */
    idt[vec].off_hi = (u16)(addr >> 16);
}

void pc98_irq_init(void) {
    struct idtr_desc idtr;
    int i;
    for (i = 0; i < 32; i++) set_idt_gate(i, irq_dummy_stub);
    set_idt_gate(0x09, irq_kbd_stub);   /* Master IRQ1: 8251A keyboard */
    set_idt_gate(0x0A, irq_vsync_stub); /* Master IRQ2: VSYNC */

    idtr.limit = sizeof(idt) - 1;
    idtr.base = (u32)idt;
    __asm__ volatile("lidt %0" : : "m"(idtr));

    /* Reprogram Master PIC (base=0x08, cascade IRQ7) and unmask IRQ1 + IRQ2. */
    outb(0x00, 0x11);
    outb(0x02, 0x08);
    outb(0x02, 0x80);
    outb(0x02, 0x01);
    outb(0x02, 0xF9); /* 1111_1001: unmask IRQ1 (KB) and IRQ2 (VSYNC) */
    outb(0x0A, 0xFF); /* Slave PIC masked */
    outb(0x64, 0x00); /* Arm VSYNC IRQ2 */
}

static inline void copy_dwords(void *to, const void *from, u32 n) {
    __asm__ volatile("rep movsl" : "+S"(from), "+D"(to), "+c"(n) : : "memory");
}

static inline void x68_to_rgb8(u16 c, u8 *r, u8 *g, u8 *b) {
    u8 r5 = (u8)((c >> 6) & 31);
    u8 g5 = (u8)((c >> 11) & 31);
    u8 b5 = (u8)((c >> 1) & 31);
    *r = (u8)((r5 << 3) | (r5 >> 2));
    *g = (u8)((g5 << 3) | (g5 >> 2));
    *b = (u8)((b5 << 3) | (b5 >> 2));
}

static void make_art_row(int y) {
    const u8 *src = art_sky_px[y];
    u16 *dst2 = (u16 *)art_sky_2x[y];
    int x;
    for (x = 0; x < 512; x++) {
        dst2[x] = tx_dup[src[x]];
    }
    copy_dwords(dst2 + 512, dst2, 128);
    art_row_ready[y] = 1;
}

static u8 shades_sent;                     /* hw_pal_sent is not true any more (shades_to_hw) */

static inline void send_hw_pal_entry(u16 i) {
    if (!hw_pal_init || shades_sent ||
        hw_pal_sent[i][0] != hw_pal[i][0] ||
        hw_pal_sent[i][1] != hw_pal[i][1] ||
        hw_pal_sent[i][2] != hw_pal[i][2]) {
        hw_pal_sent[i][0] = hw_pal[i][0];
        hw_pal_sent[i][1] = hw_pal[i][1];
        hw_pal_sent[i][2] = hw_pal[i][2];
        outb(0xA8, (u8)i);
        outb(0xAA, hw_pal[i][0]);
        outb(0xAC, hw_pal[i][1]);
        outb(0xAE, hw_pal[i][2]);
    }
}

static inline int iabs(int v) {
    return v < 0 ? -v : v;
}

static inline void mark_sky_remap_if_needed(void) {
    int i;
    for (i = 0; i < 16; i++) {
        if (last_sky_tx_map[i] != tx_map[i]) {
            int j;
            for (j = 0; j < 16; j++) last_sky_tx_map[j] = tx_map[j];
            sky_remap_dirty = 1;
            return;
        }
    }
}

static inline void set_slot(int j, u8 g, u8 r, u8 b, int used) {
    hw_pal[j][0] = g;
    hw_pal[j][1] = r;
    hw_pal[j][2] = b;
    hw_key[j] = used ? (u32)g | (u32)r << 8 | (u32)b << 16 : FREE;
    hw_sum[j] = (u16)(g + r + b);
    if (!used) no_free = 0;
}

/* Slots whose colours move all the time. Letters and sprites must not share them. */
static u8 moving[256];
#define MOVING(j) moving[j]
static u8 move_first, move_last, move_ready;   /* ready: really no letter in them */
void colours_move(int first, int last) {
    int j;
    move_first = (u8)first;
    move_last = (u8)last;
    move_ready = 0;
    for (j = 0; j < 256; j++) moving[j] = 0;
    for (j = first; j <= last; j++) moving[j] = 1;
    if (last) return;
    /* The world has lights that run and glow (world_blank). */
    for (j = 0; j < RUN_COUNT; j++) moving[RUN_FIRST + j] = 1;
    for (j = 0; j < GLOW_COUNT; j++) moving[GLOW_FIRST + j] = 1;
}

/* First slot from..to-1 with this key whose colour stays. 0: none */
static inline int find_slot(u32 key, int from, int to) {
    const u32 *k = hw_key + from, *end = hw_key + to;
    for (; k != end; k++) {
        if (*k == key) {
            int j = (int)(k - hw_key);
            if (!MOVING(j)) return j;
        }
    }
    return 0;
}

/* The nearest slot, the first of several. Two colours are never nearer than
 * their sums of green, red and blue; and the slot this colour got the last
 * time gives a limit. Together that rules out most slots at once. */
static int nearest_slot(int tg, int tr, int tb, u16 tc) {
    static u8 hint[64];
    u8 *h = &hint[(tc ^ tc >> 6) & 63];
    int match = *h && !MOVING(*h) ? *h : 255, sum = tg + tr + tb, best, d, j;
    const u8 *p = hw_pal[match];
    const u16 *s, *end = hw_sum + 256;
    u32 low, wide;                      /* sums that may do: low..low + wide */
    best = iabs((int)p[1] - tr) + iabs((int)p[0] - tg) + iabs((int)p[2] - tb) + 1;
    low = (u32)(sum - best + 1);
    wide = (u32)(2 * best - 2);
    for (s = hw_sum + 1; s != end; s += 5) {
        const u16 *at;
#define TRY(k) if ((u32)s[k] - low <= wide) { at = s + k; goto maybe_##k; } after_##k:
#define MAYBE(k) maybe_##k: \
        j = (int)(at - hw_sum); \
        p = hw_pal[j]; \
        d = iabs((int)p[0] - tg) + iabs((int)p[1] - tr) + iabs((int)p[2] - tb); \
        if (d < best && !MOVING(j)) { \
            match = j; \
            best = d; \
            if (d == 0) break; \
            low = (u32)(sum - best + 1); \
            wide = (u32)(2 * best - 2); \
        } \
        goto after_##k;
        TRY(0) TRY(1) TRY(2) TRY(3) TRY(4)
        continue;
        MAYBE(0) MAYBE(1) MAYBE(2) MAYBE(3) MAYBE(4)
    }
    *h = (u8)match;
    return match;
}

static int match_tx_color(u16 tc) {
    u8 tr, tg, tb;
    int j;
    if (tc == 0) return 0;
    x68_to_rgb8(tc, &tr, &tg, &tb);
    if (no_free) {
        /* All slots in use: the nearest one is the same one if there is any. */
        j = nearest_slot(tg, tr, tb, tc);
        if (j < 232 || hw_pal[j][0] != tg || hw_pal[j][1] != tr || hw_pal[j][2] != tb) return j;
    }
    j = find_slot((u32)tg | (u32)tr << 8 | (u32)tb << 16, 1, 256);
    if (j) return j;
    j = find_slot(FREE, 128, 232);
    if (!j) j = find_slot(FREE, 1, 232);
    if (j) {
        tx_slot_used[j] = 1;
        set_slot(j, tg, tr, tb, 1);
        return j;
    }
    no_free = 1;
    return nearest_slot(tg, tr, tb, tc);
}

/* Colour i of the text screen in its own slot. */
static int fix_slot(int i) {
    u8 r, g, b;
    int j = tx_fixed + i;
    x68_to_rgb8(TX_PAL[i], &r, &g, &b);
    gr_used[j] = 0;
    tx_slot_used[j] = 1;
    moving[j] = 1;
    set_slot(j, g, r, b, 1);
    return j;
}

/* From now on colours 1-15 of the text screen have the slots first..first + 14
 * for themselves (0: they get what fits, as usual). Then the sky can stay as it
 * is while its colours move. Only for the scene with the metal: what the graphic
 * screen has in SPARE slots is not shown, and letters and sprites get the rest. */
void sky_slots(int first) {
    tx_fixed = first ? (u8)(first - 1) : 0;
    tx_map_dirty = 1;
}

/* A new scene is on the screen: some blanks from now, when all of its colours
 * are there, find the slots for letters and sprites once more. */
static u16 settle_from;
static u8 settling;
void colours_settle(void) {
    settle_from = ticks;
    settling = 1;
}

/* The colours that move all the time, all at once. Nothing else has to know:
 * they are in no letter and no sprite. hw_pal is made again with the next scene. */
static void shades_to_hw(void) {
    static u8 eight[32];                /* 5 bits to 8 */
    const u16 *v = GR_PAL + move_first, *end = GR_PAL + move_last + 1;
    u16 *last = last_gr_pal + move_first;
    u8 slot = move_first;
    if (!eight[1]) {
        u32 k;
        for (k = 0; k < 32; k++) eight[k] = (u8)(k << 3 | k >> 2);
    }
    for (; v != end; v++, last++, slot++) {
        u32 c = *v;
        if (c == *last) continue;
        *last = (u16)c;
        outb(0xA8, slot);
        outb(0xAA, eight[c >> 11]);
        outb(0xAC, eight[(c >> 6) & 31]);
        outb(0xAE, eight[(c >> 1) & 31]);
    }
    shades_sent = 1;
}

static void sync_palette(void) {
    u16 i;
    u8 gr_changed = 0;
    u8 tx_lo_changed = 0;
    u8 tx_hi_changed = 0;
    static const u8 important[] = {0x9F, 0x1F, 0x8F, 0x7F, 0x25, 0x18, 0x17, 0x23, 0x26, 0x28, 0x13};

    if (settling && (u16)(ticks - settle_from) >= 6) {
        settling = 0;
        tx_map_dirty = 1;
    }
    if (!hw_pal_init || tx_map_dirty) {
        tx_lo_changed = 1;
        tx_hi_changed = 1;
        gr_changed = 1;
    } else {
        const u32 *g0 = (const u32 *)GR_PAL, *g1 = (const u32 *)last_gr_pal;
        const u32 *t0 = (const u32 *)TX_PAL, *t1 = (const u32 *)last_tx_pal;
        for (i = 0; i < 128; i++) {
            if (g0[i] != g1[i]) { gr_changed = 1; break; }
        }
        for (i = 0; i < 8; i++) {
            if (t0[i] != t1[i]) { tx_lo_changed = 1; break; }
        }
        if (!gr_changed && !tx_lo_changed) return;
    }

    /* Fast incremental path: single pass over GR_PAL and TX_PAL[0..15]. */
    if (hw_pal_init && !tx_hi_changed && !tx_map_dirty) {
        u8 need_remap = 0;
        if (gr_changed && move_last && move_ready) shades_to_hw();
        if (gr_changed) {
            const u32 *g0 = (const u32 *)GR_PAL, *g1 = (const u32 *)last_gr_pal;
            u16 k;
            for (k = 0; k < 128; k++) {
                if (g0[k] != g1[k]) {
                    for (i = k * 2; i < k * 2 + 2; i++) {
                        u16 v = GR_PAL[i];
                        if (v != last_gr_pal[i] && !(tx_fixed && SPARE(i))) {
                            u8 now_used = (v != 0 || i == 0) ? 1 : 0;
                            if (now_used && !gr_used[i] && tx_slot_used[i]) {
                                need_remap = 1;
                                break;
                            }
                            last_gr_pal[i] = v;
                            gr_used[i] = now_used;
                            if (!tx_slot_used[i]) {
                                u8 r, g, b;
                                x68_to_rgb8(v, &r, &g, &b);
                                set_slot(i, g, r, b, now_used);
                                send_hw_pal_entry(i);
                            }
                        }
                    }
                    if (need_remap) break;
                }
            }
        }
        if (!need_remap) {
            if (tx_lo_changed) {
                for (i = 0; i < 16; i++) {
                    u16 tc = TX_PAL[i];
                    if (tc != last_tx_pal[i]) {
                        last_tx_pal[i] = tc;
                        if (i == 0) {
                            tx_map[0] = 0;
                            tx_dup[0] = 0;
                        } else {
                            int slot = tx_fixed ? fix_slot(i) : match_tx_color(tc);
                            tx_map[i] = (u8)slot;
                            tx_dup[i] = dup_b[slot];
                            send_hw_pal_entry((u16)slot);
                        }
                    }
                }
                mark_sky_remap_if_needed();
            }
            return;
        }
        tx_map_dirty = 1;
    }

    /* Full remap path (only at boot, scene change, or Game Over dim). */
    for (i = 0; i < 256; i++) {
        u8 r, g, b;
        last_gr_pal[i] = GR_PAL[i];
        last_tx_pal[i] = TX_PAL[i];
        x68_to_rgb8(GR_PAL[i], &r, &g, &b);
        gr_used[i] = (GR_PAL[i] != 0 || i == 0) && !(tx_fixed && SPARE(i)) ? 1 : 0;
        set_slot(i, g, r, b, gr_used[i]);
        tx_slot_used[i] = 0;
    }

    for (i = 0; i < 128; i++) letters[i].key = 0;
    tx_map[0] = 0;
    tx_dup[0] = 0;
    if (tx_fixed)
        for (i = 1; i < 16; i++) fix_slot(i);
    /* If there is not enough for all: what letters are made of comes first. */
    for (i = 0; i < sizeof important; i++) match_tx_color(TX_PAL[important[i]]);
    for (i = 1; i < 256; i++) {
        u8 slot = (u8)(tx_fixed && i < 16 ? tx_fixed + i : match_tx_color(TX_PAL[i]));
        tx_map[i] = slot;
        tx_dup[i] = dup_b[slot];
    }

    for (i = 0; i < 256; i++) {
        send_hw_pal_entry(i);
    }
    shades_sent = 0;
    mark_sky_remap_if_needed();
    tx_map_dirty = 0;
    hw_pal_init = 1;
    move_ready = 1;
}

static void draw_tile_8x8_direct(u8 *dst_page, int x0, int y0, const u16 *tile, u8 pal_base, u8 hflip, u8 vflip) {
    const u16 *p = &tx_dup[pal_base];
    int y, x;
    for (y = 0; y < 8; y++) {
        int dy = y0 + y;
        int sy;
        const u16 *w;
        u16 *r0;
        if ((u32)dy >= 256) continue;
        sy = vflip ? (7 - y) : y;
        w = tile + sy * 2;
        r0 = (u16 *)(dst_page + row_off_lut[dy]);
        if ((dy & 1) == 0) {
            for (x = 0; x < 8; x++) {
                int dx = x0 + x;
                int sx, nibble;
                u16 cc;
                if ((u32)dx >= 256) continue;
                sx = hflip ? (7 - x) : x;
                nibble = (w[sx >> 2] >> ((3 - (sx & 3)) * 4)) & 15;
                if (!nibble) continue;
                cc = p[nibble];
                r0[dx] = cc;
                r0[dx + 320] = cc;
            }
        } else {
            for (x = 0; x < 8; x++) {
                int dx = x0 + x;
                int sx, nibble;
                if ((u32)dx >= 256) continue;
                sx = hflip ? (7 - x) : x;
                nibble = (w[sx >> 2] >> ((3 - (sx & 3)) * 4)) & 15;
                if (!nibble) continue;
                r0[dx] = p[nibble];
            }
        }
    }
}

static inline void draw_hud_8x8_direct(u8 *dst_page, int x0, int y0, const u16 *tile, u8 pal_base) {
    const u16 *p = &tx_dup[pal_base];
    int y;
    for (y = 0; y < 8; y++) {
        u16 w0 = tile[y * 2];
        u16 w1 = tile[y * 2 + 1];
        int dy;
        u16 *r0;
        u32 n;
        if (!(w0 | w1)) continue;
        dy = y0 + y;
        r0 = (u16 *)(dst_page + row_off_lut[dy] + (x0 << 1));
        if ((dy & 1) == 0) {
            if (w0) {
                if ((n = (w0 >> 12) & 15) != 0) { u16 c = p[n]; r0[0] = c; r0[320] = c; }
                if ((n = (w0 >> 8) & 15) != 0)  { u16 c = p[n]; r0[1] = c; r0[321] = c; }
                if ((n = (w0 >> 4) & 15) != 0)  { u16 c = p[n]; r0[2] = c; r0[322] = c; }
                if ((n = w0 & 15) != 0)         { u16 c = p[n]; r0[3] = c; r0[323] = c; }
            }
            if (w1) {
                if ((n = (w1 >> 12) & 15) != 0) { u16 c = p[n]; r0[4] = c; r0[324] = c; }
                if ((n = (w1 >> 8) & 15) != 0)  { u16 c = p[n]; r0[5] = c; r0[325] = c; }
                if ((n = (w1 >> 4) & 15) != 0)  { u16 c = p[n]; r0[6] = c; r0[326] = c; }
                if ((n = w1 & 15) != 0)         { u16 c = p[n]; r0[7] = c; r0[327] = c; }
            }
        } else {
            if (w0) {
                if ((n = (w0 >> 12) & 15) != 0) r0[0] = p[n];
                if ((n = (w0 >> 8) & 15) != 0)  r0[1] = p[n];
                if ((n = (w0 >> 4) & 15) != 0)  r0[2] = p[n];
                if ((n = w0 & 15) != 0)         r0[3] = p[n];
            }
            if (w1) {
                if ((n = (w1 >> 12) & 15) != 0) r0[4] = p[n];
                if ((n = (w1 >> 8) & 15) != 0)  r0[5] = p[n];
                if ((n = (w1 >> 4) & 15) != 0)  r0[6] = p[n];
                if ((n = w1 & 15) != 0)         r0[7] = p[n];
            }
        }
    }
}

static void make_letter(struct letter *l, u8 ch, u8 pal_base) {
    const u16 *tile = art_patterns + (u32)ch * 16, *p = &tx_dup[pal_base];
    int y, x, k;
    l->key = (u16)(ch << 8 | pal_base | 1);
    l->n = 0;
    for (y = 0; y < 8; y++) {
        for (x = 0; x < 4; x++) {
            u32 two = tile[y * 2 + (x >> 1)] >> (x & 1 ? 0 : 8), a = (two >> 4) & 15, b = two & 15, keep = 0, dots = 0;
            if (a) dots = p[a]; else keep = 0xFFFF;
            if (b) dots |= (u32)p[b] << 16; else keep |= 0xFFFF0000UL;
            if (!a && !b) continue;
            for (k = 0; k < (y & 1 ? 1 : 2); k++) {
                l->word[l->n].at = row_off_lut[y] - row_off_lut[0] + k * 640 + x * 4;
                l->word[l->n].keep = keep;
                l->word[l->n++].dots = dots;
            }
        }
    }
}

static inline void draw_letter(u8 *at, u8 ch, u8 pal_base) {
    struct letter *l = &letters[(ch ^ pal_base >> 1) & 127];
    u32 i;
    if (l->key != (u16)(ch << 8 | pal_base | 1)) make_letter(l, ch, pal_base);
    for (i = 0; i < l->n; i++) {
        u32 *d = (u32 *)(at + l->word[i].at);
        *d = (*d & l->word[i].keep) | l->word[i].dots;
    }
}

static void draw_sprite_16x16_direct(u8 *dst_page, int x0, int y0, u16 pat, u16 attr) {
    u8 pal_base = (u8)(((attr >> 8) & 15) << 4);
    u8 hflip = (u8)((attr >> 14) & 1);
    u8 vflip = (u8)((attr >> 15) & 1);
    const u16 *base;
    int tx, ty;
    if (pat >= ART_PATTERNS) return;
    base = art_patterns + (u32)pat * 64;
    if (!hflip && !vflip && x0 >= 0 && x0 <= 240 && y0 >= 0 && y0 <= 240) {
        draw_hud_8x8_direct(dst_page, x0,     y0,     base,      pal_base);
        draw_hud_8x8_direct(dst_page, x0,     y0 + 8, base + 16, pal_base);
        draw_hud_8x8_direct(dst_page, x0 + 8, y0,     base + 32, pal_base);
        draw_hud_8x8_direct(dst_page, x0 + 8, y0 + 8, base + 48, pal_base);
        return;
    }
    for (ty = 0; ty < 2; ty++) {
        for (tx = 0; tx < 2; tx++) {
            int stx = hflip ? (1 - tx) : tx;
            int sty = vflip ? (1 - ty) : ty;
            /* Tile order in art_patterns: TL(0), BL(16), TR(32), BR(48). */
            const u16 *tile = base + (stx * 2 + sty) * 16;
            draw_tile_8x8_direct(dst_page, x0 + tx * 8, y0 + ty * 8, tile, pal_base, hflip, vflip);
        }
    }
}

static void unpack_planes(const u8 *src, int w, int h, int stride, u8 *dst);
static void make_ring_row(int y);
static void plan_city_sky(void);
static void make_city_row(int y);

/* Everything that was made with the old colours of the sky is worthless. */
static void remap_sky(void) {
    int i;
    for (i = 0; i < 256; i += 4) *(u32 *)(art_row_ready + i) = 0;
    for (i = 0; i < 512; i += 4) *(u32 *)(city_row_ready + i) = 0;
    for (i = 0; i < 288; i += 4) *(u32 *)(ring_row_ready + i) = 0;
}

static void fill_sky_direct(u8 *dst_page, int sx0, int sy0) {
    int y;
    __asm__ volatile("cld");
    for (y = 0; y < 256; y++) {
        int sy = (sy0 + y) & 1023;
        u8 *d = dst_page + row_off_lut[y];
        const u8 *from;
        if (sy < 512) {
            if (!art_row_ready[sy & 255]) make_art_row(sy & 255);
            from = &art_sky_2x[sy & 255][(sx0 & 511) << 1];
        } else if (sx0 >= 512 && sx0 <= 768) {
            if (!city_ready) { plan_city_sky(); city_ready = 1; }
            if (!city_row_ready[sy - 512]) make_city_row(sy - 512);
            from = &city_2x[sy - 512][(sx0 - 512) << 1];
        } else {
            int row = (sy - 512) % 288;
            if (!ring_row_ready[row]) make_ring_row(row);
            from = &rings_2x[row][(sx0 % 320) << 1];
        }
        copy_dwords(d, from, 128);
        if (!(y & 1)) copy_dwords(d + 640, from, 128);
    }
}

static void draw_overlays_direct(u8 *dst_page) {
    int i, y, x;
    for (i = (int)count[0] - 1; i >= 0; i--) {
        int sx = (int)sprites[0][i][0] - 16;
        int sy = (int)sprites[0][i][1] - 16;
        u16 attr_pat = sprites[0][i][2];
        draw_sprite_16x16_direct(dst_page, sx, sy, attr_pat & 0xFF, attr_pat);
    }
    for (y = 0; y < 32; y++) {
        if (!(hud_row_mask & (1u << y))) continue;
        for (x = 0; x < 32; x++) {
            u8 ch = hud_bg[y][x];
            if (ch == 0) continue;
            if (hud_pal[y][x]) draw_letter(dst_page + row_off_lut[y * 8] + x * 16, ch, hud_pal[y][x]);
            else draw_hud_8x8_direct(dst_page, x * 8, y * 8, art_patterns + (u32)ch * 16, 0);
        }
    }
}

/* The part of the still picture that shows, behind everything else. */
static void fill_picture_direct(u8 *dst_page) {
    int y, px = picture_x & 511, py = picture_y & 511;
    __asm__ volatile("cld");
    for (y = 0; y < 256; y++) {
        const u16 *row = pc98_picture + (u32)((py + y) & 511) * 512;
        u8 *d = dst_page + row_off_lut[y];
        if (px <= 256) {
            copy_dwords(d, row + px, 128);
            if (!(y & 1)) copy_dwords(d + 640, row + px, 128);
        } else {
            int x;
            for (x = 0; x < 256; x++) ((u16 *)d)[x] = row[(px + x) & 511];
            if (!(y & 1)) copy_dwords(d + 640, d, 128);
        }
    }
}

void vsync(void) {
    ticks++;
    if (flip_wanted) {
        outb(0xA4, (u8)back);
        back ^= 1;
        frame_time = (u16)(ticks - last_flip);
        last_flip = ticks;
        flip_wanted = 0;
    }
    if (blank_hook) blank_hook();
    sound_tick();
}

void frame_begin(void) {
    u8 *dst_page;
    while (flip_wanted) {
        hlt();
    }
    poly_ymin = 256;
    poly_ymax = 0;
    dst_page = (u8 *)(back ? PEGC_LFB_PAGE1 : PEGC_LFB_PAGE0);
    if (!pictured) {
        sky_now[0] = sky_next[0];
        sky_now[1] = sky_next[1];
        sync_palette();
        if (sky_remap_dirty) {
            remap_sky();
            sky_remap_dirty = 0;
        }
        fill_sky_direct(dst_page, sky_now[0] & 1023, sky_now[1] & 1023);
    } else {
        fill_picture_direct(dst_page);
    }
    draw_direct = 1;
    draw_page = (u32)dst_page;
}

void screen_pages(void) {
    while (flip_wanted) { hlt(); }
    if (tx_fixed) sky_slots(0);
    outb(0xA4, 0x00);
    pictured = 0;
    back = 1;
    page_ymin[0] = page_ymin[1] = 0;
    page_ymax[0] = page_ymax[1] = 256;
}

void screen_picture(void) {
    while (flip_wanted) { hlt(); }
    if (tx_fixed) sky_slots(0);
    outb(0xA4, 0x00);
    pictured = 1;
    back = 1;
    picture_x = picture_y = 128;
    page_ymin[0] = page_ymin[1] = 0;
    page_ymax[0] = page_ymax[1] = 256;
}

u8 screen_hidden(void) {
    return (u8)back;
}

void frame_end(void) {
    page_ymin[back] = poly_ymin;
    page_ymax[back] = poly_ymax;
    if (pictured) {
        sync_palette();
        draw_overlays_direct((u8 *)draw_page);
    } else {
        draw_overlays_direct((u8 *)draw_page);
        sync_palette();
    }
    __asm__ volatile("" ::: "memory");
    count[0] = 0;
    flip_wanted = 1;
}

void sky(s16 x, s16 y) {
    sky_next[0] = x & 1023;
    sky_next[1] = y & 1023;
}

s16 sin14(u16 a) {
    u16 i = a >> 8;
    s16 s = sine[i], n = sine[(i + 1) & 255];
    return (s16)((s << 7) + ((s16)(n - s) * (s16)((a & 255) >> 1)));
}

s16 cos14(u16 a) {
    return sin14((u16)(a + 16384));
}

void sprite(s16 x, s16 y, u16 pattern, u16 attr) {
    u16 *s;
    if (count[0] >= 64 || x <= -16 || y <= -16 || x >= 256 || y >= 256) return;
    s = sprites[0][count[0]++];
    s[0] = (u16)(x + 16);
    s[1] = (u16)(y + 16);
    s[2] = attr | pattern;
    s[3] = 3;
}

void hud(int col, int row, const char *s, int palette) {
    u8 p = (u8)((palette & 15) << 4);
    if ((u32)row >= 32) return;
    while (*s && (u32)col < 64) {
        u8 ch = (u8)(*s++ - 32);
        hud_bg[row][col] = ch;
        hud_pal[row][col] = p;
        if (ch && col < 32) hud_row_mask |= (1u << row);
        col++;
    }
}

void hud_number(int col, int row, u32 v, int digits, int palette) {
    static const u32 ten[] = {1, 10, 100, 1000, 10000, 100000};
    u8 p = (u8)((palette & 15) << 4);
    if ((u32)row >= 32) return;
    while (digits-- && (u32)col < 64) {
        u8 n = 16;
        while (v >= ten[digits]) {
            v -= ten[digits];
            n++;
        }
        hud_bg[row][col] = n;
        hud_pal[row][col] = p;
        if (col < 32) hud_row_mask |= (1u << row);
        col++;
    }
}

void hud_clear(void) {
    int y, x;
    for (y = 0; y < 32; y++) {
        for (x = 0; x < 64; x++) {
            hud_bg[y][x] = 0;
            hud_pal[y][x] = 0;
        }
    }
    hud_row_mask = 0;
}

static void unpack_planes(const u8 *src, int w, int h, int stride, u8 *dst) {
    /* Expand 4 planar bits -> 4 packed pixels in one u32 using a 16-entry LUT. */
    static const u32 expand4[16] = {
        0x00000000, 0x01000000, 0x00010000, 0x01010000,
        0x00000100, 0x01000100, 0x00010100, 0x01010100,
        0x00000001, 0x01000001, 0x00010001, 0x01010001,
        0x00000101, 0x01000101, 0x00010101, 0x01010101,
    };
    int row_bytes = w >> 3;
    int plane_size = row_bytes * h;
    const u8 *p0 = src;
    const u8 *p1 = src + plane_size;
    const u8 *p2 = src + plane_size * 2;
    const u8 *p3 = src + plane_size * 3;
    int i, y;
    for (y = 0; y < h; y++, dst += stride, p0 += row_bytes, p1 += row_bytes, p2 += row_bytes, p3 += row_bytes) {
    u32 *out = (u32 *)dst;
    for (i = 0; i < row_bytes; i++) {
        u8 b0 = p0[i], b1 = p1[i], b2 = p2[i], b3 = p3[i];
        u32 hi = expand4[b0 >> 4]
               | (expand4[b1 >> 4] << 1)
               | (expand4[b2 >> 4] << 2)
               | (expand4[b3 >> 4] << 3);
        u32 lo = expand4[b0 & 15]
               | (expand4[b1 & 15] << 1)
               | (expand4[b2 & 15] << 2)
               | (expand4[b3 & 15] << 3);
        out[i * 2] = hi;
        out[i * 2 + 1] = lo;
    }
    }
}

static void make_ring_row(int y) {
    u16 *to = (u16 *)rings_2x[y];
    const u8 *px = art_rings_px[y];
    int x;
    if (!rings_ready) {
        unpack_planes(art_rings, 320, 288, 320, &art_rings_px[0][0]);
        rings_ready = 1;
    }
    for (x = 0; x < 320; x += 4) {
        to[x] = tx_dup[px[x]];
        to[x + 1] = tx_dup[px[x + 1]];
        to[x + 2] = tx_dup[px[x + 2]];
        to[x + 3] = tx_dup[px[x + 3]];
    }
    copy_dwords(to + 320, to, 128);
    ring_row_ready[y] = 1;
}

/* The city: where the stars are, how high the towers. */
static void plan_city_sky(void) {
    int i;
    u32 r = 99;
    for (i = 0; i < 50; i++) {
        r = r * 69069 + 1;
        city_star[i] = (u8)(r >> 16);
    }
    for (i = 0; i < 32; i++) {
        r = r * 69069 + 1;
        city_tower[i] = (u8)(3 + ((r >> 20) & 15) + ((r >> 25) & 3) * ((r >> 28) & 3));
    }
}

/* Towers, stars, and a sky whose mixed colours repeat every 8 dots. */
static void make_city_row(int y) {
    static const u8 mix[8] = {0x00, 0x22, 0x55, 0x77, 0x00, 0x88, 0x55, 0xDD};
    int v = y < 256 ? 4 + ((y * y) >> 11) : y < 320 ? 40 + ((y - 256) >> 2) : 56, c = v >> 2, i;
    u8 m = mix[(y & 1) << 2 | (v & 3)];
    u32 dots[4], tower = tx_dup[10] | (u32)tx_dup[10] << 16, *d = (u32 *)city_2x[y];
    for (i = 0; i < 4; i++)
        dots[i] = tx_dup[c + ((m >> (7 - i * 2)) & 1)] | (u32)tx_dup[c + ((m >> (6 - i * 2)) & 1)] << 16;
    for (i = 0; i < 32; i++, d += 4) {
        if (y < 256 && y >= 256 - city_tower[i]) d[0] = d[1] = d[2] = d[3] = tower;
        else {
            d[0] = dots[0];
            d[1] = dots[1];
            d[2] = dots[2];
            d[3] = dots[3];
        }
    }
    if (y < 200 && !(y & 3)) ((u16 *)city_2x[y])[city_star[y >> 2]] = tx_dup[15];
    copy_dwords(city_2x[y] + 512, city_2x[y], 128);
    city_row_ready[y] = 1;
}

void video_init(void) {
    u32 i;

    /* Disable text display, enable PC-9821 PEGC 256-color + linear framebuffer.
     * PEGC VRAM is zero-initialized on enable; rings/city layers build lazily. */
    outb(0x62, 0x0C);
    outb(0x6A, 0x07); /* Mode FF2 unlock */
    outb(0x6A, 0x21); /* PEGC 256-color ON */
    outb(0x6A, 0x69); /* LFB @ 0xF000_0000 ON */
    outb(0x6A, 0x06); /* Mode FF2 lock */
    outb(0xA2, 0x0D); /* Graphics ON */
    outb(0xA4, 0x00); /* Display page 0 */

    for (i = 0; i < 256; i++) {
        u32 y = i >> 1;
        dup_b[i] = (u16)i | ((u16)i << 8);
        row_off_lut[i] = (u32)(8 + y * 3 + ((i & 1) ? 2 : 0)) * 640 + 64;
        GR_PAL[i] = 0;
        TX_PAL[i] = i < 16 ? 0 : art_palette[i];
    }

    for (i = 0; i < 16; i++) last_sky_tx_map[i] = 0xFF;

    unpack_planes(art_sky, 512, 256, 512, &art_sky_px[0][0]);
    rings_ready = 0;
    city_ready = 0;
    tx_map_dirty = 1;
    sky_remap_dirty = 1;
    page_ymin[0] = page_ymin[1] = 0;
    page_ymax[0] = page_ymax[1] = 256;
    hw_pal_init = 0;
    hud_clear();
    for (i = 0; i < 256; i++) hw_key[i] = FREE;

    inverse[1] = 32767;
    for (i = 2; i < 258; i++) inverse[i] = (s16)((32768 + (i >> 1)) / i);
    back = 1;
    count[0] = count[1] = 0;
}
