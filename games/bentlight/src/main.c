/* BENT LIGHT - the order of things: title, five scenes, the end.
 * Copyright (c) 2027 haruka_apps. MIT License. */
#include "game.h"

extern const u32 colours[];
extern const u8 logo[];
static u32 best = 10000;
static int loaded = -1;

static void need(int file) {
    if (loaded != file) disk_load(file);
    loaded = file;
}

/* Letters in the middle, an old one is gone with the next picture of its page. */
static void middle(int line, const char *s, int c) {
    int n = 0;
    while (s[n]) n++;
    big(322 - n * 8, line + 1, s, 0);
    big(320 - n * 8, line, s, c);
}

static void logo_draw(int x, int line) {
    const u8 *p = logo + 4;
    int rows = *(const u16 *)logo, wide = *(const u16 *)(logo + 2), y;
    for (y = 0; y < rows; y++) {
        u8 *to = page + (line + y) * 1280 + x;
        int n = *(const u16 *)p;
        p += 2;
        for (; n--; p += 4) {
            u8 *q = to + *(const u16 *)p;
            int k = p[2];
            u32 v = p[3] * 0x01010101;
            for (; k && ((u32)q & 3); k--, q++) *q = q[640] = (u8)v;
            for (; k >= 4; k -= 4, q += 4) *(u32 *)q = *(u32 *)(q + 640) = v;
            for (; k; k--, q++) *q = q[640] = (u8)v;
        }
    }
    touched(x, line, x + wide, line + rows);
}

static int step(u16 *last) {       /* blanks since the last time */
    int n = (u16)(ticks - *last);
    *last = ticks;
    return n < 1 ? 1 : n > 6 ? 6 : n;
}

/* 1: play, 0: show how it is done */
static int title(void) {
    u16 last, t = 0, held = 1;
    screen_black();
    need(FILE_RING);
    screen_pack(BIG, PICTURES);
    screen_colours(colours, 3);
    sound_play(SONG_TITLE);
    last = ticks;
    for (;;) {
        u16 in = input();
        int n = step(&last);
        t += n;
        ring_around += n * 40;
        ring_background(1700 + (sine[(t >> 3) & 255] >> 4), 0, 22);
        logo_draw(17, 8);
        middle(146, "B E N T   L I G H T", 14);
        if (t >> 5 & 1) middle(168, "PRESS  Z", 15);
        big(16, 188, "BEST", 13);
        big_number(88, 188, best, 6, 13);
        big(304, 188, "(C) HARUKA_APPS 2027", 13);
        screen_end();
        if (in & (IN_START | IN_FIRE)) {
            if (!held) {
                sound_play(0);
                sound_effect(SE_START);
                last = ticks;
                while ((u16)(ticks - last) < 40) hlt();
                return 1;
            }
        } else held = 0;
#ifdef BOT
        if (t > 100) return 0;
#endif
        if (t > 56 * 20) return 0;
    }
}

static const struct { const struct scene *scene; u8 file; } order[] = {
    {&ring_scene, FILE_RING}, {&jet_scene, FILE_JET}, {&star_scene, FILE_STAR}, {&fall_scene, 255}, {&light_scene, FILE_LIGHT},
};
#define SCENES ((int)(sizeof(order) / sizeof(order[0])))
volatile u8 scene_now;              /* for measuring */

/* 0: done, 1: game over, 2: the demo was interrupted */
static int play(int k) {
    const struct scene *s = order[k].scene;
    u16 last, t = 0;
    char head[8] = "SCENE 1";
    int over = 0, held = 1;
    head[6] = (char)('1' + k);
    screen_black();
    screen_colours(0, 0);
    screen_open();
    middle(84, head, 13);
    middle(98, s->name, 15);
    screen_end();
    sound_play(0);
    last = ticks;
    if (order[k].file != 255) need(order[k].file);
    while ((u16)(ticks - last) < 80) hlt();
    common_clear();
    if (ship.demo) ship.shield = FULL;
    else if (k && ship.shield < FULL) ship.shield += ship.shield < FULL - 2 ? 3 : FULL - ship.shield;
    ship.bank = ship.nod = ship.blink = 0;
    screen_black();
    if (s == &fall_scene) loaded = -1;      /* it uses the room for the pictures itself */
    s->enter();
    sound_play(s->song);
    scene_now = (u8)(k + 1);
    last = ticks;
    for (;;) {
        int n = step(&last), done;
        t += n;
        done = s->frame(t, n);
        if (ship.over && over > 50) {   /* Everything goes on around it. Z: back, right here. */
            int left = 9 - (over - 50) / 56;
            u16 in = input() & (IN_START | IN_FIRE);
            middle(76, "CONTINUE ?", 15);
            big_number(312, 92, left < 0 ? 0 : left, 1, 20);
            if (t >> 4 & 1) middle(108, "PRESS  Z", 14);
#ifdef BOT
            if (left < 8) held = 0, in = 1;
#endif
            if (!in) held = 0;
            else if (!held) {
                common_back();
                over = 0;
                held = 1;
            }
            if (left < 0) return 1;
        }
        if (ship.demo && (t >> 5 & 1)) middle(188, "DEMO", 13);
        screen_end();
        if (screen_done_hook) {
            void (*f)(void) = screen_done_hook;
            screen_done_hook = 0;
            f();
        }
        if (ship.demo && (input() & (IN_START | IN_FIRE))) return 2;
        if (ship.over) over += n;
        if (done && !ship.over) return 0;
    }
}

static void game_over(void) {
    u16 last;
    int t = 0;
    if (ship.score > best) best = ship.score;
    sound_play(SONG_OVER);
    screen_black();
    screen_colours(0, 0);
    last = ticks;
    while (t < 56 * 5) {
        t += step(&last);
        screen_open();
        middle(80, "GAME  OVER", 20);
        middle(102, "SCORE", 13);
        big_number(272, 116, ship.score, 6, 15);
        screen_end();
        if (t > 90 && (input() & (IN_START | IN_FIRE))) break;
    }
}

static void the_end(void) {
    static const char *const lines[] = {"THE LIGHT YOU SENT", "WENT ONCE AROUND", "AND CAME BACK", "", "THANK YOU FOR PLAYING"};
    u16 last, t = 0;
    screen_black();
    need(FILE_RING);
    screen_pack(BIG, PICTURES);
    screen_colours(colours, 2);
    sound_play(SONG_END);
    if (ship.score > best) best = ship.score;
    common_clear();
    ship.blink = ship.over = 0;
    last = ticks;
    while (t < 56 * 36) {
        int n = step(&last), i;
        t += n;
        ring_around -= n * 60;
        ring_background(40 * 256 - t * 5, 0, 10);
        ship.x = sine[(t >> 1) & 255] >> 7;
        ship.y = 110 + (sine[t & 255] >> 10);
        ship.bank = -(sine[((t >> 1) + 64) & 255] >> 8);
        craft_draw(ship.x, ship.y - (t > 1500 ? (t - 1500) / 4 : 0), t > 1500 ? 256 - (t - 1500) / 3 : 256, ship.bank, 0, 0, t);
        for (i = 0; i < 5; i++)
            if (t > 150 + i * 130 && t < 1400) middle(20 + i * 14, lines[i], i == 4 ? 15 : 14);
        if (t > 1000) {
            middle(150, "SCORE", 13);
            big_number(272, 164, ship.score, 6, 15);
        }
        screen_end();
        if (t > 1100 && (input() & (IN_START | IN_FIRE))) break;
    }
}

int main(void) {
    sound_init();
    common_init();
    screen_init();
    for (;;) {
        int k = 0, r;
        scene_now = 0;
        ship.demo = (u8)!title();
        ship.self = ship.demo;
#ifdef BOT                          /* plays by the rules, for testing */
        ship.demo = 0;
        ship.self = 1;
#endif
        ship.score = 0;
        ship.shield = FULL;
        ship.x = 0;
        ship.y = -50;
        ship.over = 0;
        while (k < SCENES) {
            r = play(k);
            if (!r) k++;
            else {
                if (r == 1) game_over();
                break;
            }
        }
        if (k == SCENES) scene_now = 6, the_end();
    }
}
