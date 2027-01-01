/* BENT LIGHT - shared declarations. Copyright (c) 2027 haruka_apps. MIT License. */
#ifndef GAME_H
#define GAME_H
#include "pc98.h"
#include "songs.h"

#define IN_UP 1
#define IN_DOWN 2
#define IN_LEFT 4
#define IN_RIGHT 8
#define IN_FIRE 16
#define IN_START 32
#define IN_FPS 64
u16 input(void);
int rnd(int n);

/* ---- sound.c */
enum { SE_NONE, SE_SHOT, SE_HIT, SE_BURST, SE_BIG, SE_HURT, SE_START, SE_BACK };
void sound_init(void);
void sound_play(int song);
void sound_effect(int e);
void sound_tick(void);

/* ---- disk.c: what a scene needs comes from the disk when it begins */
#define BIG ((u8 *)0x00190000)     /* room for it, up to the stack */
enum { FILE_RING, FILE_STAR, FILE_LIGHT, FILE_JET };
void disk_load(int file);

/* ---- screen.c: two pages of 640 x 200 double lines. Colours: 1-12 the ship, 13-15 stars and letters,
 * 16-19 engines, 32-223 the scene, 224-255 balls in four colours */
extern volatile u16 ticks;
extern volatile u32 pictures_shown;
extern u8 *page, *page_before;     /* the hidden one, and the one that is shown */
extern s16 sine[256];
extern const u8 font[96][8];
void screen_init(void);
void screen_black(void);
void screen_colours(const u32 *ramp, int speed);      /* 0: the scene sets its colours itself */
void colour(int i, int r, int g, int b);
void screen_pack(const u8 *from, int count);          /* pictures as runs of dots */
void screen_view(int picture, int dx, int dy);        /* < 0: upside down; moved by dots, lines */
void screen_begin(void);           /* the hidden page with nothing but that picture */
void screen_open(void);            /* the hidden page; what was drawn on it is black again, nothing else done */
void screen_end(void);
void touched(int x0, int y0, int x1, int y1);         /* something was drawn there, in dots and lines */
void big(int x, int line, const char *s, int colour); /* letters of 16 dots */
void big_number(int x, int line, u32 v, int digits, int colour);
void bar(int x, int line, int n, int of, int colour);
void star(int x, int y, int brightness);
void ball(int x, int y, int size, int colour);        /* size: across, in dots */
void polygon(const s16 (*at)[2], int n, int colour);
#define SCENE(c) ((u8)((c) - 32) < 192)
static inline int sin14(u16 a) { return sine[a >> 8] + (((sine[((a >> 8) + 1) & 255] - sine[a >> 8]) * (a & 255)) >> 8); }
static inline int cos14(u16 a) { return sin14((u16)(a + 16384)); }
static inline void copy4(void *to, const void *from, u32 n) {
    __asm__ volatile("rep movsl" : "+S"(from), "+D"(to), "+c"(n) : : "memory");
}
static inline void fill4(void *to, u32 v, u32 n) {
    __asm__ volatile("rep stosl" : "+D"(to), "+c"(n) : "a"(v) : "memory");
}

/* ---- hole.c: where light from a point arrives */
#define ONE 256                    /* the mass of the hole as a length; its edge is at 2 * ONE */
#define PICTURES 44
extern int cam_out[3], cam_right[3], cam_up[3]; /* from the hole to the camera, 16384 = 1 */
extern int mid_x, mid_y;           /* where the hole is on the screen */
void camera(u16 around, int picture);
void stars(void);
struct seen { s16 x, y; s32 scale; }; /* scale: dots per ONE * 256; 0: not seen */
void to_camera(const s32 *p, s32 *q);
int see(const s32 *q, int ways, struct seen *s); /* s[0]: the short way; s[1]: around the other side */
u32 root(u32 v);

/* ---- common.c: what every scene has. x, y: dots from the middle of the screen, y downwards */
#define FULL 8
struct ship { int x, y, bank, nod, shield, blink, over; u32 score; u8 demo, self; }; /* self: nobody is at the keys */
extern struct ship ship;
void common_init(void);
void common_back(void);            /* after a continue */
void common_clear(void);           /* no shots, no bolts, no pieces */
void ship_steer(u16 in, int n, int width, int high, int low);
void ship_draw(u16 t);
void craft_draw(int x, int y, int scale, int bank, int nod, int towards, u16 t); /* scale 256: as the ship; towards us: the other one */
void ship_hurt(void);
void bolt(int x0, int y0, int x1, int y1, int time);
int bolts_near(int *x, int *y);    /* one that arrives soon, for the one who flies by itself */
void bolts_move(int n);
void bolts_draw(void);
void burst(int x, int y, int many, int colour);
void pieces_move(int n);
void pieces_draw(void);
struct lance { s16 x, y, z; u8 on; };
#define LANCES 7
extern struct lance lances[LANCES];
extern int lance_narrow;           /* how much nearer to the middle at z = 256, / 256 */
void lance_fire(void);
void lance_at(const struct lance *l, int *x, int *y);
void lances_draw(void);
u16 pilot(int want_x, int want_y, int fire);
void hud(int boss, int of);

/* ---- the scenes. enter: everything at its start. frame: one picture, n blanks after the last one; 1: done */
struct scene { const char *name; u8 song; void (*enter)(void); int (*frame)(u16 t, int n); };
extern void (*screen_done_hook)(void);   /* once, after screen_end() */
extern const struct scene ring_scene, jet_scene, star_scene, fall_scene, light_scene;
void ring_background(int height, int dx, int dy); /* the disk and the stars, for the title and the end, too */
extern u16 ring_around;
#endif
