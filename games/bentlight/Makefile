# BENT LIGHT for the PC-98 (256 colours). Copyright (c) 2027 haruka_apps. MIT License.
CC = clang
LD = ld.lld -m elf_i386
CFLAGS = --target=i386-unknown-none-elf -march=i386 -O2 -fomit-frame-pointer -falign-functions=1 -falign-loops=1 -mllvm -x86-pad-for-align=false \
         -ffreestanding -fno-builtin -fno-pic -fno-pie -fno-asynchronous-unwind-tables -fno-stack-protector -nostdlib \
         -Wall -Wextra -Wno-sign-compare -Wno-parentheses -Wno-unused-parameter -Isrc -Ibuild
NAMES = crt0 main common ring jet star fall light screen hole disk sound input libc data
OBJ = $(NAMES:%=build/%.o)
FILES = build/pictures.bin build/star.bin build/light.bin build/jet.bin
MADE = build/pictures.bin build/star.bin build/music.h build/disk.h build/font.bin build/logo.bin
all: build/BENT98.IMG
build/pictures.bin: tools/mkhole.py tools/hole.py
	mkdir -p build && cd tools && python3 mkhole.py ../build
build/star.bin: tools/mkscenes.py build/pictures.bin
	cd tools && python3 mkscenes.py ../build
build/music.h: tools/mkmusic.py
	python3 tools/mkmusic.py build
build/font.bin: tools/mkfont.py
	python3 tools/mkfont.py $@
build/logo.bin: tools/mklogo.py
	python3 tools/mklogo.py build
build/disk.h: build/star.bin tools/mkdisk98.py
	python3 tools/mkdisk98.py --plan $@ $(FILES)
build/%.o: src/%.c src/game.h src/pc98.h $(MADE)
	$(CC) $(CFLAGS) -c $< -o $@
build/%.o: src/%.S $(MADE)
	$(CC) --target=i386-unknown-none-elf -march=i386 -c $< -o $@
build/boot.bin: build/boot.o
	$(LD) --image-base=0 -Ttext=0 -e _boot_start --oformat=binary $< -o $@
build/game.elf: $(OBJ) src/link.ld
	$(LD) --image-base=0x100000 -z noexecstack -T src/link.ld -o $@ $(OBJ)
build/game.bin: build/game.elf
	$(LD) --image-base=0x100000 -z noexecstack -T src/link.ld --oformat=binary -o $@ $(OBJ)
build/BENT98.IMG: build/boot.bin build/game.bin
	python3 tools/mkdisk98.py build/boot.bin build/game.bin $@ $(FILES)
