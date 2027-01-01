/* 3. The torn star: a small black hole pulls a star apart. Every quarter of its strength it loses a piece.
 * Copyright (c) 2027 haruka_apps. MIT License. */
#include "game.h"

extern const u32 colours_star[], colours[];
#define STRENGTH 128
static int strength, next_shot, next_bolt, dying, angle, at_x, at_y;
#define FAR_STARS 60
static s16 far[FAR_STARS][2];

static void enter(void) {
    int i;
    screen_black();
    screen_pack(BIG, 48);
    screen_colours(colours_star, 2);
    for (i = 0; i < FAR_STARS; i++) far[i][0] = (s16)rnd(700), far[i][1] = (s16)rnd(220);
    strength = ship.demo ? STRENGTH / 2 : STRENGTH;
    next_shot = 0;
    next_bolt = 90;
    dying = 0;
    lance_narrow = 90;
}

static int frame(u16 t, int n) {
    u16 in = input();
    int i, stage = strength > 0 ? (STRENGTH - strength) * 4 / STRENGTH : 3, k = (t >> 2) % 24;
    if (k > 12) k = 24 - k;
    if (k > 11) k = 11;
    if (ship.self) {
        static const s16 aim[4][2] = {{-30, 10}, {-60, 20}, {-110, 20}, {-150, 0}};
        in = pilot(aim[stage][0] + (sine[(t * 3) & 255] >> 9), aim[stage][1] + (sine[(t * 2) & 255] >> 10), 1);
    }
    ship_steer(in, n, 270, -130, 160);
    next_shot -= n;
    if ((in & IN_FIRE) && next_shot <= 0 && !dying) {
        lance_fire();
        next_shot = 7;
    }
    at_x = ((-ship.x >> 3) + (sine[(t >> 1) & 255] >> 9)) & ~3;
    at_y = -(ship.y >> 4) + (sine[(t * 3 >> 2) & 255] >> 11);
    for (i = 0; i < LANCES; i++)
        if (lances[i].on) lances[i].z += (s16)(n * 9);
    if (!dying) {
        next_bolt -= n;
        if (next_bolt <= 0) {
            int sx = at_x - 40, sy = at_y * 2;
            switch (stage) {
            case 0:
                bolt(sx, sy, ship.x, ship.y, 50);
                next_bolt = 42;
                break;
            case 1:
                for (i = -1; i <= 1; i++) bolt(sx, sy, ship.x + i * 90, ship.y - i * 20, 50);
                next_bolt = 62;
                break;
            case 2:                 /* a spiral */
                angle += 9000;
                bolt(sx, sy, cos14((u16)angle) * 230 >> 14, 20 + (sin14((u16)angle) * 130 >> 14), 56);
                next_bolt = 9;
                break;
            default:                /* a wall with one hole, and one for you */
                angle = rnd(7);
                for (i = 0; i < 8; i++)
                    if (i != angle && i != angle + 1) bolt(sx, sy, -270 + i * 78, ship.y, 60);
                bolt(at_x + 120, sy - 40, ship.x, ship.y, 84);
                next_bolt = 92;
            }
        }
    }
    bolts_move(n);
    pieces_move(n);
    screen_view(stage * 12 + k, at_x, at_y);
    screen_begin();
    for (i = 0; i < LANCES; i++)    /* What they meet is what is drawn there. */
        if (lances[i].on && lances[i].z > 200) {
            int x, y;
            lance_at(&lances[i], &x, &y);
            if (!dying && SCENE(page[(100 + (y >> 1)) * 1280 + 320 + x])) {
                lances[i].on = 0;
                strength--;
                ship.score += 20;
                sound_effect(SE_HIT);
                burst(x, y, 1, 2);
                if (strength <= 0 || (strength % (STRENGTH / 4) == 0)) {
                    burst(x, y, 9, 0);
                    sound_effect(SE_BIG);
                }
                if (strength <= 0) dying = 1, ship.score += 3000;
            } else if (lances[i].z > 330) lances[i].on = 0;
        }
    for (i = 0; i < FAR_STARS; i++) star((far[i][0] + (at_x >> 1) + 350) % 700, (far[i][1] + (at_y >> 1) + 110) % 220, i & 1);
    if (dying) {
        if (dying == 1) screen_colours(colours, 9);      /* it burns */
        dying += n;
        if ((t & 7) < n) {
            burst(at_x - 180 + rnd(300), at_y * 2 - 90 + rnd(180), 5, rnd(3));
            sound_effect(SE_BIG);
        }
    }
    lances_draw();
    bolts_draw();
    ship_draw(t);
    pieces_draw();
    hud(strength > 0 ? strength : 0, STRENGTH);
    return dying > 170 || (ship.demo && t > 56 * 32);
}

const struct scene star_scene = {"THE TORN STAR", SONG_STAR, enter, frame};
