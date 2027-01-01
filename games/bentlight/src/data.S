/* Made by the programs in tools/. Copyright (c) 2027 haruka_apps. MIT License. */
.section .rodata
.macro file name, path
.global \name
.balign 16
\name:
.incbin "\path"
.endm
file elevations, "build/elevations.bin"
file balls, "build/balls.bin"
file colours, "build/colours.bin"
file colours_star, "build/colours_star.bin"
file colours_jet, "build/colours_jet.bin"
file colours_light, "build/colours_light.bin"
file wave, "build/wave.bin"
file sine_data, "build/sine.bin"
file stars_at, "build/stars_at.bin"
file things_at, "build/things_at.bin"
file star_list, "build/stars.bin"
file row_of, "build/row_of.bin"
file far_of, "build/far.bin"
file fine_sine, "build/fine_sine.bin"
file first_star, "build/first_star.bin"
file font, "build/font.bin"
file logo, "build/logo.bin"
