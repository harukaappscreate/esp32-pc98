/* DEEPER - PC-98 YM2203 (OPN) SSG 3-channel + noise sound driver.
 * Driven from VSYNC IRQ2 so music & beat sync stay independent of draw FPS.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"
#include "music.h"

volatile u8 drum_kick, drum_snare, snares;

static inline void opn_write(u8 reg, u8 val) {
    outb(0x188, reg);
    outb(0x18A, val);
}

/* Exact 12-bit YM2203 SSG tone period table for MIDI notes 0..127.
 * Clock = 3.9936 MHz / 32 = 124800 Hz; P = round(124800 / (440 * 2^((n-69)/12))).
 * Verified: MIDI 69 (A4) -> P=284 (~439.4 Hz), MIDI 38 (D2) -> P=1700 (~73.4 Hz). */
static const u16 ssg_period[128] = {
       0, 4095, 4095, 4095, 4095, 4095, 4095, 4095, 4095, 4095, 4095, 4095,
    4095, 4095, 4095, 4095, 4095, 4095, 4095, 4095, 4095, 4095, 4095, 4043,
    3816, 3602, 3400, 3209, 3029, 2859, 2698, 2547, 2404, 2269, 2142, 2022,
    1908, 1801, 1700, 1604, 1514, 1429, 1349, 1273, 1202, 1135, 1071, 1011,
     954,  900,  850,  802,  757,  715,  675,  637,  601,  567,  535,  505,
     477,  450,  425,  401,  379,  357,  337,  318,  301,  284,  268,  253,
     239,  225,  212,  201,  189,  179,  169,  159,  150,  142,  134,  126,
     119,  113,  106,  100,   95,   89,   84,   80,   75,   71,   67,   63,
      60,   56,   53,   50,   47,   45,   42,   40,   38,   35,   33,   32,
      30,   28,   27,   25,   24,   22,   21,   20,   19,   18,   17,   16,
      15,   14,   13,   13,   12,   11,   11,   10
};

static const u8 *ptr[8], *start[8];
static u8 wait[8], gate[8];

/* Track states mapped onto YM2203's 3 SSG channels:
 *   SSG ch 0: Track 0 (Lead), with Track 3 (Pad) filling in softly when Lead rests.
 *   SSG ch 1: Track 2 (Arp) with gentle pluck decay.
 *   SSG ch 2: Track 5 (Bass), briefly overridden by SE or Track 4 (Kick sweep). */
static u8 lead_note, lead_vol;
static u8 pad_note, pad_vol;
static u8 arp_note, arp_vol;
static u8 bass_note, bass_vol;
static u8 kick_t;
static u8 env_tick;

static u8 mixer = 0x38; /* tones A/B/C enabled, noise off */
static volatile u8 playing, ready;
static volatile u8 effect_wanted;
static u8 effect, effect_t;

#define KICK 4
#define DRUMS 7

static void set_ssg_tone(int ch, u8 note, u8 vol) {
    u16 p;
    if (vol == 0 || note == 0) {
        opn_write((u8)(8 + ch), 0);
        return;
    }
    p = ssg_period[note & 127];
    if (p == 0) {
        opn_write((u8)(8 + ch), 0);
        return;
    }
    opn_write((u8)(ch * 2), (u8)(p & 0xFF));
    opn_write((u8)(ch * 2 + 1), (u8)((p >> 8) & 0x0F));
    opn_write((u8)(8 + ch), (u8)(vol & 0x0F));
}

void sound_effect(int se) {
    if (se != SE_NONE) effect_wanted = (u8)se;
}

void sound_play(int s) {
    u8 ch;
    ready = 0;
    playing = 0;
    effect = 0;
    effect_t = 0;
    kick_t = 0;
    env_tick = 0;
    lead_note = lead_vol = 0;
    pad_note = pad_vol = 0;
    arp_note = arp_vol = 0;
    bass_note = bass_vol = 0;
    for (ch = 0; ch < 3; ch++) {
        opn_write((u8)(8 + ch), 0);
    }
    if (s == SONG_NONE) {
        ready = 1;
        return;
    }
    for (ch = 0; ch < 8; ch++) {
        ptr[ch] = start[ch] = songs[s - 1][ch];
        wait[ch] = 1;
        gate[ch] = 0;
    }
    playing = 1;
    ready = 1;
}

void sound_tick(void) {
    static const u8 kick_note[4] = {52, 44, 37, 31};
    static const u8 kick_vol[4]  = {14, 12, 10,  8};
    u8 ch;

    if (drum_kick) drum_kick--;
    if (drum_snare) drum_snare--;
    if (!ready) return;

    if (effect_wanted) {
        effect = effect_wanted;
        effect_wanted = 0;
        effect_t = 0;
    }

    if (playing) {
        env_tick++;
        /* Gentle envelopes for square-wave balance across lead, arp, and bass. */
        if ((env_tick & 7) == 0 && lead_vol > 10) lead_vol--;
        if ((env_tick & 1) == 0 && arp_vol > 4) arp_vol--;
        if ((env_tick & 3) == 0 && bass_vol > 9) bass_vol--;

        for (ch = 0; ch < 8; ch++) {
            u8 n;
            if (gate[ch] && --gate[ch] == 0) {
                if (ch == 0) { lead_vol = 0; lead_note = 0; }
                else if (ch == 3) { pad_vol = 0; pad_note = 0; }
                else if (ch == 2) { arp_vol = 0; arp_note = 0; }
                else if (ch == 5) { bass_vol = 0; bass_note = 0; }
            }
            if (--wait[ch]) continue;
            n = ptr[ch][0];
            if (n == 0xFF) {
                ptr[ch] = start[ch];
                n = ptr[ch][0];
            }
            wait[ch] = ptr[ch][1];
            ptr[ch] += 2;
            if (!n) {
                if (ch == 0) { lead_vol = 0; lead_note = 0; }
                else if (ch == 3) { pad_vol = 0; pad_note = 0; }
                else if (ch == 2) { arp_vol = 0; arp_note = 0; }
                else if (ch == 5) { bass_vol = 0; bass_note = 0; }
                continue;
            }
            gate[ch] = wait[ch] > 2 ? wait[ch] - 1 : 0;
            if (ch == DRUMS) {
                if (n == 2) {
                    drum_snare = 12;
                    snares++;
                }
            } else if (ch == KICK) {
                drum_kick = 12;
                kick_t = 4;
            } else if (ch == 0) {
                lead_note = n;
                lead_vol = 13;
            } else if (ch == 3) {
                pad_note = n;
                pad_vol = 8;
            } else if (ch == 2) {
                arp_note = n;
                arp_vol = 8;
            } else if (ch == 5) {
                bass_note = n;
                bass_vol = 13;
            }
        }

        /* SSG ch 0: Lead, falling back softly to Pad when Lead is resting. */
        if (lead_vol > 0) set_ssg_tone(0, lead_note, lead_vol);
        else set_ssg_tone(0, pad_note, pad_vol);

        /* SSG ch 1: Arp (softer plucked level). */
        set_ssg_tone(1, arp_note, arp_vol);
    }

    /* SSG ch 2 priority: sound effect > short kick sweep > bassline. */
    if (effect) {
        u8 t = effect_t++;
        u8 n = 0;
        u8 v = 13;
        switch (effect) {
        case SE_SHOT: if (t < 5) n = 84 - t * 6; break;
        case SE_HIT: if (t < 4) n = 60 - t * 2; break;
        case SE_EXPLODE: if (t < 10) { n = 30 - t; v = 13 - t; } break;
        case SE_BIG: if (t < 24) { n = 28 - (t >> 1); v = 15 - (t >> 1); } break;
        case SE_HURT: if (t < 16) n = 64 - t * 2; break;
        case SE_START: if (t < 24) n = 60 + (t / 4) * 4; break;
        }
        if (n) {
            set_ssg_tone(2, n, v);
            if (kick_t) kick_t--;
        } else {
            effect = 0;
            if (playing) set_ssg_tone(2, bass_note, bass_vol);
            else opn_write(10, 0);
        }
    } else if (kick_t > 0) {
        u8 idx = (u8)(4 - kick_t);
        set_ssg_tone(2, kick_note[idx], kick_vol[idx]);
        kick_t--;
    } else if (playing) {
        set_ssg_tone(2, bass_note, bass_vol);
    }

    opn_write(7, mixer);
}

void sound_init(void) {
    u8 r;
    for (r = 0; r < 14; r++) opn_write(r, 0);
    mixer = 0x38;
    opn_write(7, mixer);
    lead_note = lead_vol = 0;
    pad_note = pad_vol = 0;
    arp_note = arp_vol = 0;
    bass_note = bass_vol = 0;
    kick_t = 0;
    env_tick = 0;
    ready = 1;
}
