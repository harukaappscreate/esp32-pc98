/* DEEPER - C port of wobble.S: animated liquid-metal vertex transformation.
 * Copyright (c) 2026 haruka_apps. MIT License. */
#include "deeper.h"
#include "metal_data.h"

struct wobble { s16 m[9], radius, distance, x, y; };
s16 wave_table[3][32][4];

static void emit_point(
    s16 dx,
    s16 dy,
    s16 dz,
    const s16 *widx,
    s16 *out,
    const struct wobble *how
) {
    s16 sx = dx >> 8;
    s16 sy = dy >> 8;
    s16 rad = how->radius;
    int k;
    s16 shade, z, recip;

    for (k = 0; k < 3; k++) {
        const s16 *wt = wave_table[k][((u16)widx[k] >> 3) & 31];
        rad = (s16)(rad + wt[0]);
        sx = (s16)(sx + wt[1]);
        sy = (s16)(sy + wt[2]);
    }
    shade = (s16)(metal_side[sx & 255] + metal_up[sy & 255]);
    z = (s16)((((s32)dz * (s32)rad) >> 14) + how->distance);
    out[3] = z;
    if (z < 2) z = 2;
    if (z > 32766) z = 32766;
    recip = view_reciprocal[(u16)z >> 1];
    {
        s16 px = (s16)(((s32)dx * (s32)rad) >> 14);
        s16 py = (s16)(((s32)dy * (s32)rad) >> 14);
        out[0] = (s16)((((s32)px * (s32)recip) >> 15) + how->x);
        out[1] = (s16)((((s32)py * (s32)recip) >> 15) + how->y);
        out[2] = shade;
    }
}

void wobble(const s16 (*points)[6], u32 pairs, s16 (*out)[4], const struct wobble *how) {
    u32 i;
    for (i = 0; i < pairs; i++) {
        const s16 *p0 = points[i * 2];
        const s16 *p1 = points[i * 2 + 1];
        s16 rx = (s16)(((s32)how->m[0] * p0[0] + (s32)how->m[1] * p0[1] + (s32)how->m[2] * p0[2]) >> 14);
        s16 ry = (s16)(((s32)how->m[3] * p0[0] + (s32)how->m[4] * p0[1] + (s32)how->m[5] * p0[2]) >> 14);
        s16 rz = (s16)(((s32)how->m[6] * p0[0] + (s32)how->m[7] * p0[1] + (s32)how->m[8] * p0[2]) >> 14);
        emit_point(rx, ry, rz, &p0[3], out[i * 2], how);
        emit_point((s16)-rx, (s16)-ry, (s16)-rz, &p1[3], out[i * 2 + 1], how);
    }
}
