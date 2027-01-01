/* DEEPER - embedded art & background streams (made by tools/mkart.py, mkback.py).
 * Copyright (c) 2026 haruka_apps. MIT License. */
.section .rodata
.balign 16
.global art_sky
art_sky:
    .incbin "build/sky.bin"

.balign 16
.global art_rings
art_rings:
    .incbin "build/rings.bin"

.balign 16
.global back_tunnel
back_tunnel:
    .incbin "build/tunnel.bin"

.balign 16
.global back_fractal
back_fractal:
    .incbin "build/fractal.bin"
