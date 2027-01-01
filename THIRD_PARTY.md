# What comes from others

## In this repository

| What | Where from | License |
|---|---|---|
| `firmware/esp32s3/patches/xtensa-lx-rt/`: the start code of the chip | `xtensa-lx-rt` 0.23.0 by [esp-rs](https://github.com/esp-rs/esp-hal). One file is changed (`src/lib.rs`): the parts of `Reset` are in one block, because rustc may put separate blocks in another order. It contains assembly; the emulator does not | MIT or Apache-2.0, the texts are in the folder |
| `firmware/esp32s3/build.rs` | Written by [esp-generate](https://github.com/esp-rs/esp-generate) | MIT or Apache-2.0 |
| The base of the firmware (display, USB, reading the flash), the page `web/pad.html`, and the game in `games/deeper/` with its pictures and music | [esp32-x68k](https://github.com/harukaappscreate/esp32-x68k) by haruka_apps, changed for the PC-98 | MIT, same author |
| The start, the interrupts, the keys and the 8 x 8 letters of `games/bentlight/` | DEEPER | MIT, same author |
| The picture with the name of BENT LIGHT | Drawn with the font [Noto Sans CJK JP](https://github.com/notofonts/noto-cjk). The font itself is not here | SIL Open Font License 1.1 (the font) |
| Six Japanese characters in the title of DEEPER | [Shinonome font](http://openlab.ring.gr.jp/efont/shinonome/) of the Electronic Font Open Laboratory | public domain, as far as the law allows |

Everything else was written for this project: the 386, the PC-98, its BIOS, its letters. The sources for it were Intel's *80386 Programmer's Reference Manual* and published descriptions of the hardware of the PC-98.

**There is nothing of NEC in here**: no ROM, no font, no MS-DOS. There is no Windows and no commercial software either.

## Not in this repository

`tools/make_disks.py` downloads these from their authors, and puts them on your board only. If you pass on an image with them, you have to follow the GPL: give the sources, too.

| What | License |
|---|---|
| [Linux/pc98](https://github.com/awemorris/linux-pc98) v0.13.0 by awemorris: Linux 7.2, BusyBox 1.38.0, musl | GPL-2.0 (Linux, BusyBox), MIT (musl) |
| [FreeDOS(98)](https://github.com/lpproj/fdkernel), test-20220120-cherrypick, by lpproj and the FreeDOS project | GPL-2.0 |

`tools/fetch_sst.sh` gets [SingleStepTests/80386](https://github.com/SingleStepTests/80386) (MIT), tests for a 386.

## In the firmware that you build, or get from Releases

Cargo gets these crates from crates.io. The versions are in `firmware/esp32s3/Cargo.lock`. What ends up in the firmware can be used under the MIT license or Apache-2.0.

- esp-rs: `esp-hal`, `esp-alloc`, `esp-println`, `esp-storage`, `esp-sync`, `esp-rom-sys`, `esp-bootloader-esp-idf`, `esp32s3`, `xtensa-lx`
- Embassy: `embassy-usb-driver`, `embassy-usb-synopsys-otg`, `embassy-sync`, `embassy-futures`, `embassy-hal-internal`
- Rust's `core`, `alloc` and `compiler_builtins`, and small crates such as `critical-section`, `log`, `portable-atomic`, `heapless`, `embedded-hal`

`esp32-pc98-deeper.bin` and `esp32-pc98-bentlight.bin` in Releases also contain the boot loader of [ESP-IDF](https://github.com/espressif/esp-idf) (Apache-2.0), which `espflash` puts in front of the firmware. The license texts are in [LICENSES.txt](LICENSES.txt).

## In `web/pc98.wasm`

The emulator of this project and parts of Rust's standard library (MIT or Apache-2.0, The Rust Project Contributors; the text is in [LICENSES.txt](LICENSES.txt)). `index.html` loads it and the disks of the two games, and nothing else.

## Others who did this before

No code was taken from these. [98S3](https://github.com/mochimochi-man/98S3) (a PC-9801 on the ESP32-S3), [tiny386](https://github.com/hchunhui/tiny386) (an IBM PC on the ESP32-S3), [neetan](https://github.com/neetandev/neetan), [pc98-rust](https://github.com/takahirox/pc98-rust) and Neko Project II (PC-98 emulators for computers). [CHECKED.md](CHECKED.md) says how this was checked.
