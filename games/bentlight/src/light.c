/* 5. The ring of light: at r = 3 light goes around the hole and comes back. Half of everything you see is the
 * hole, and ahead of you flies somebody who does what you did a moment ago. What misses comes back, too.
 * Copyright (c) 2027 haruka_apps. MIT License. */
#include "game.h"

extern const u32 colours_light[];
#define STRENGTH 60
#define PAST 256                   /* blanks that are remembered */
static struct { s16 x, y; s8 bank; u8 fire; } past[PAST];
static u16 now;
static int strength, next_shot, dying, seen_fire[3];
#define RETURNS 8
static struct { s16 x, y, left; } returns[RETURNS];
static const struct { s16 late, scale, up; } others[3] = {{70, 190, -22}, {130, 120, -26}, {190, 76, -28}};
#define SKY 50
static s16 sky[SKY][2];

static void enter(void) {
    int i;
    screen_black();
    screen_pack(BIG, 1);
    screen_colours(colours_light, 6);
    for (i = 0; i < PAST; i++) past[i].x = (s16)ship.x, past[i].y = (s16)ship.y, past[i].fire = 0, past[i].bank = 0;
    for (i = 0; i < RETURNS; i++) returns[i].left = 0;
    for (i = 0; i < SKY; i++) sky[i][0] = (s16)rnd(700), sky[i][1] = (s16)rnd(112);
    for (i = 0; i < 3; i++) seen_fire[i] = 0;
    strength = ship.demo ? STRENGTH / 2 : STRENGTH;
    now = 0;
    next_shot = 60;
    dying = 0;
    lance_narrow = 150;
}

/* The one who was here late blanks ago, seen the long way around: smaller, higher, the other way round. */
static void other(int i, int *x, int *y) {
    int k = (now - others[i].late) & (PAST - 1);
    *x = -past[k].x * others[i].scale >> 8;
    *y = others[i].up + (past[k].y * others[i].scale >> 10);
}

static int many(void) { return strength > STRENGTH * 2 / 3 ? 1 : strength > STRENGTH / 3 ? 2 : 3; }

static int frame(u16 t, int n) {
    u16 in = input();
    int i, k, x, y, dx, dy;
    if (ship.self) {
        other(0, &x, &y);
        in = pilot(x * 2 + (sine[(t * 2) & 255] >> 7), 40 + (sine[t & 255] >> 8), 1);
    }
    ship_steer(in, n, 270, -60, 160);
    next_shot -= n;
    if ((in & IN_FIRE) && next_shot <= 0 && !ship.over && !dying) {
        lance_fire();
        next_shot = 9;
        past[now & (PAST - 1)].fire = 1;
        k = 1;
    } else k = 0;
    for (i = 0; i < n; i++) {
        now++;
        past[now & (PAST - 1)].x = (s16)ship.x;
        past[now & (PAST - 1)].y = (s16)ship.y;
        past[now & (PAST - 1)].bank = (s8)(ship.bank >> 1);
        past[now & (PAST - 1)].fire = (u8)(k && !i);
    }
    /* They fire when you did. */
    for (i = 0; i < many() && !dying; i++)
        for (k = 0; k < n; k++)
            if (past[(now - others[i].late - k) & (PAST - 1)].fire && now > others[i].late && !(seen_fire[i]++ % (ship.demo ? 3 : 2 + i))) {
                other(i, &x, &y);
                bolt(x, y, ship.x, ship.y, 50);
            }
    for (i = 0; i < LANCES; i++)
        if (lances[i].on) {
            lances[i].z += (s16)(n * 9);
            lance_at(&lances[i], &x, &y);
            for (k = 0; k < many() && !dying; k++) {
                int ox, oy;
                other(k, &ox, &oy);
                dx = x - ox, dy = y - oy;
                if (lances[i].z > 190 && lances[i].z < 290 && dx > -44 + k * 8 && dx < 44 - k * 8 && dy > -30 && dy < 30) {
                    lances[i].on = 0;
                    strength--;
                    ship.score += 100 + k * 100;
                    sound_effect(SE_HIT);
                    burst(x, y, 2, 0);
                    if (strength <= 0) {
                        dying = 1;
                        ship.score += 5000;
                        sound_effect(SE_BIG);
                    }
                    break;
                }
            }
            if (lances[i].on && lances[i].z > 300) {    /* missed: once around, and it is back */
                lances[i].on = 0;
                for (k = 0; k < RETURNS; k++)
                    if (!returns[k].left) {
                        returns[k].x = lances[i].x;
                        returns[k].y = lances[i].y;
                        returns[k].left = 80;
                        break;
                    }
            }
        }
    for (i = 0; i < RETURNS; i++)
        if (returns[i].left) {
            returns[i].left = (s16)(returns[i].left > n ? returns[i].left - n : 0);
            if (!returns[i].left && !dying) {
                bolt(returns[i].x * 90 >> 8, -24, returns[i].x, returns[i].y, 48);
                sound_effect(SE_BACK);
            }
        }
    bolts_move(n);
    pieces_move(n);
    dx = (-ship.x >> 3) & ~3;
    dy = -(ship.y >> 5);
    screen_view(0, dx, dy);
    screen_begin();
    for (i = 0; i < SKY; i++) star((sky[i][0] + dx + (t >> 1)) % 700, sky[i][1] + dy, i % 3);
    if (!dying || (t & 4))
        for (i = many() - 1; i >= 0; i--) {
            other(i, &x, &y);
            k = (now - others[i].late) & (PAST - 1);
            craft_draw(x, y, others[i].scale, past[k].bank * 2, 120, 1, t);
        }
    if (dying) {
        dying += n;
        if ((t & 7) < n) {
            other(0, &x, &y);
            burst(x + rnd(80) - 40, y + rnd(50) - 25, 5, rnd(3));
            sound_effect(SE_BIG);
        }
    }
    lances_draw();
    bolts_draw();
    ship_draw(t);
    pieces_draw();
    hud(strength > 0 ? strength : 0, STRENGTH);
    return dying > 190 || (ship.demo && t > 56 * 30);
}

const struct scene light_scene = {"THE RING OF LIGHT", SONG_LIGHT, enter, frame};
