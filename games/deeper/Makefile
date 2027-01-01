# DEEPER for PC-9821 PEGC 256-color (32-bit i386 protected mode).
# Copyright (c) 2026 haruka_apps. MIT License.

# Needs: Python 3 with NumPy, a C compiler for this computer, and clang + lld for
# the i386. A Rust toolchain has an lld, too:
#   make LLD="$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/host: //p')/bin/rust-lld"
PYTHON ?= python3
HOSTCC ?= cc
CLANG ?= clang
LLD ?= ld.lld

CFLAGS = --target=i386-unknown-none-elf -march=i386 -O2 -fomit-frame-pointer \
         -falign-functions=1 -falign-loops=1 -mllvm -x86-pad-for-align=false \
         -ffreestanding -fno-builtin \
         -fno-pic -fno-pie -fno-asynchronous-unwind-tables -fno-stack-protector \
         -nostdlib -Wall -Wextra -Wno-unused-parameter -Wno-sign-compare -Isrc -Ibuild
ASFLAGS = --target=i386-unknown-none-elf -march=i386 -ffreestanding -nostdlib

$(shell mkdir -p build)

OBJS = $(addprefix build/,crt0.o main.o title.o game.o input.o gfx.o clip.o draw.o view.o recip.o world.o \
       fighter.o metal.o wobble.o back.o sound.o ship.o city.o metal_data.o music.o art.o back_data.o art_data.o libc.o)
MADE = build/ship.c build/city.c build/art.h build/metal_data.h build/music.h build/back.h
HEADERS = src/pc98.h src/x68k.h src/deeper.h build/art.h build/metal_data.h build/music.h build/back.h

all: build/DEEPER98.IMG
.SECONDARY:

build/visible: tools/visible.c
	$(HOSTCC) -O3 -o $@ $< -lm

build/%.c: tools/mk%.py tools/world.py build/visible
	$(PYTHON) $< build build/visible
build/font.bin: tools/mkfont.py
	$(PYTHON) tools/mkfont.py $@
build/art.h: tools/mkart.py build/font.bin
	$(PYTHON) tools/mkart.py build build/font.bin
build/metal_data.h: tools/mkmetal.py
	$(PYTHON) tools/mkmetal.py build
build/music.h: tools/mkmusic.py
	$(PYTHON) tools/mkmusic.py build
build/recip.c: tools/mkrecip.py src/deeper.h
	$(PYTHON) tools/mkrecip.py build
build/recip.o: build/recip.c src/deeper.h
	$(CLANG) $(CFLAGS) -c build/recip.c -o $@
build/back.h: tools/mkback.py tools/world.py
	$(PYTHON) tools/mkback.py build

build/boot.o: src/boot.S
	$(CLANG) $(ASFLAGS) -c $< -o $@
build/boot.bin: build/boot.o
	$(LLD) -flavor gnu --image-base=0x0 -Ttext=0x0 -e _boot_start --oformat=binary $< -o $@

build/%.o: src/%.S $(MADE)
	$(CLANG) $(ASFLAGS) -c $< -o $@
build/%.o: src/%.c $(HEADERS)
	$(CLANG) $(CFLAGS) -c $< -o $@
build/back_data.o: build/back.h
	$(CLANG) $(CFLAGS) -c build/back.c -o $@
build/%_data.o: build/%_data.h
	$(CLANG) $(CFLAGS) -c build/$*_data.c -o $@
build/%.o: build/%.h
	$(CLANG) $(CFLAGS) -c build/$*.c -o $@
build/%.o: build/%.c src/deeper.h
	$(CLANG) $(CFLAGS) -c $< -o $@

build/game.bin: $(OBJS) src/link.ld
	$(LLD) -flavor gnu --image-base=0x100000 -z noexecstack -T src/link.ld --oformat=binary -o $@ $(OBJS)

build/DEEPER98.IMG: build/boot.bin build/game.bin tools/mkdisk98.py
	$(PYTHON) tools/mkdisk98.py build/boot.bin build/game.bin $@

clean:
	rm -rf build/*

.PHONY: all clean
