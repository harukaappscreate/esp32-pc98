# What was checked, and what was not

## By hand (haruka_apps, on the board, January 1, 2027)

An ESP32-S3 N16R8 with an ILI9341 display, 240 × 320. The firmware and the disks were the ones of this repository (only comments were changed after that). BENT LIGHT came later on the same day, with a small change in the firmware; `esp32-pc98-deeper.bin` is still the file from before that.

| What | Result |
|---|---|
| Linux | Starts from the flash as far as the prompt. The kernel in memory is the right one, block by block (`[crc]` in the log) |
| DEEPER | One whole round of its demo and the title. 53 reports, one every 3 seconds: 49 of them say 56.3 or 56.4 frames a second, the lowest 55.1 |
| Display, page in Chrome, sound | Seen and heard |
| `esp32-pc98-deeper.bin` (SHA-256 `ffd1bf5639afc1d1d6c118a24a0a45977803360adcbf18ddab82ada5c9abc371`), written with Chrome and esptool-js | Written in 10 seconds and compared by the tool. DEEPER appears on the display |
| DEEPER in the browser (not the board) | Played, and the sound is right |
| `esp32-pc98-bentlight.bin` (SHA-256 `83291b23f237f48b8eb1ad35c48e2d337a6fb93d869abf783a31f20eea6b5817`) | BENT LIGHT was played with the page for the board. The display shows the same picture. Nobody wrote down the numbers of the log |

The numbers in the README for DEEPER and Linux come from this log. In it, `fps` is the speed of the PC-98, `cpu` is the time that the core with the 386 was busy, and `c1=25x` means 25 new pictures on the display in those 3 seconds.

## By programs

| What | How | Result |
|---|---|---|
| The tests | `cargo test --release` | 61 pass |
| The quick path of the 386 is the same as the general one | `crates/i386/tests/fast_diff.rs` makes programs out of random instructions and runs them both ways. Registers, flags, cycles and all memory have to agree | More than 41,000 programs, no difference |
| The same with Linux | Started both ways, four commands typed, everything compared every 100 frames, 5 MB of memory included | No difference |
| The disks | `tools/make_disks.py` compares what it downloads with known SHA-256 sums | The Linux image has the sum that its author publishes |
| FreeDOS(98) | Started in the version for a computer, `DIR` typed | It lists the disk |
| The firmware | In QEMU for the ESP32-S3: Linux, DEEPER, the demo, FreeDOS, reset, fast forward, one after the other | It does not stop. QEMU has no display and no USB, so the parts for them were replaced there |
| The PC-98 in the browser: the pictures | `node tests/web.mjs` plays 7,100 frames of DEEPER with `web/pc98.wasm`. 75 pictures from six places were compared with those of the version for a computer | All the same. It needed 0.7 seconds for 126 seconds of a PC-98 |
| The page in the browser | `index.html` in Chrome 159 for Linux, without a window: keys, stick and fire button by touch on the screen of a telephone, the five keys under the screen, full screen, both languages. Later with both games: changing from one to the other and back, and an address that begins with BENT LIGHT | 56.4 frames a second. 11 to 14 new pictures a second with 8 MHz, like the board, and 56 with 80 MHz. No errors. It loads only its own files |
| The page for the board | `web/pad.html` in Chrome 159 with a stand-in for the board that sends what the board would send | Picture appears, no errors, nothing is loaded from elsewhere |
| BENT LIGHT from the beginning to the end | In the version for a computer with the 8 MHz of the board: its own demo, and a program that plays by the ordinary rules | Both reach the end. New pictures a second: 11 at the title, 10 to 15 in scene 1, 18 or 19 in scenes 2 and 3, 14 or 15 in scene 4, 13 to 25 in scene 5 |
| BENT LIGHT when one is shot down | A game without moving the ship | It ends, and Z goes on from the same place. The last digit of the score goes up by one |
| BENT LIGHT with the firmware | In QEMU, with the same stand-ins for display and USB, from the title to the beginning of scene 2 | 55.5 to 56.4 frames a second. It does not stop |
| `esp32-pc98-bentlight.bin` | The firmware was built again from this repository, and the disk packed again | The same bytes. Only the date and the serial number of the file system differ, six bytes |
| BENT LIGHT from its source | `make` in `games/bentlight` with clang 18.1.3, NumPy 2.5.3 and Pillow 13.0.0 | The same disk, byte for byte |
| The light around the black hole | `games/bentlight/tools/hole.py` against the formulas for the size of the shadow and for a ray that passes far away | Half the shadow: 14.267 degrees, the formula says 14.269. Bent at a distance of 200: 0.020300, and the formula says the same |
| DEEPER from its source | `make` in `games/deeper` | The same disk, byte for byte, with the compiler that made `DEEPER98.IMG` (clang of Zig); another compiler may make other bytes |

The pictures in `images/` come from the version for a computer. `page.png` shows the page for the board with that stand-in.

## Is anything copied?

On January 1, 2027 an AI (Claude) compared all files with 24 public projects by program, without reading their code:

98S3, 98TAB5, neetan, pc98-rust, three PC-98 crates by JidouGhost-TL, NP2kai, np21w, DOSBox-X, MAME (the PC-98 and the 386), tiny386, r86, v86, Bochs, QEMU (the 386), retrowin32, dustbox-rs, MartyPC, dream86, ymfm, TinyUSB, and esp-hal and esp-generate.

- It looked for 20 words of program in a row that are the same, for 40 in a row that are the same but for the names, for tables of numbers, and for comments.
- It found `build.rs`, which is from esp-generate, and the parts taken over from esp32-x68k by the same author. So it does find what is copied. Both are named in [THIRD_PARTY.md](THIRD_PARTY.md).
- The rest were short pieces that look alike everywhere: lists of `#include`, the bits of an IDE disk, five instructions that enter protected mode, the rule of Intel for who may use a segment.
- The built-in letters are not those of a VGA or of the Shinonome font. Only signs like `.` `:` `(` and `=` have the same shape as in a VGA.

Such a comparison cannot notice a program that was rewritten in other words.

BENT LIGHT was written after this comparison and was not part of it. Claude wrote it on the base of DEEPER, without looking at other games.

## What was corrected on the way

- Linux stopped on the board without a word. An error while handling an error went round in circles. Now the PC-98 stops and says where.
- Pressing *show the screen* in DEEPER showed nothing for a long time: every picture was replaced before it was sent.
- In four scenes of DEEPER letters, shots and explosions had wrong colours that changed all the time. They shared colour numbers with the moving background.
- The firmware compared every disk that it reads piece by piece with the kernel of Linux, and called all of them Linux. With BENT LIGHT it reported an error that was none, and the first seconds were slower. Now it does that with the disk of Linux only.
- The 386 had six pieces of assembly for speed. They are gone, and it is faster than with them.

## Not checked

- Boards and displays other than these, and the board without a display
- The speed of BENT LIGHT on the board, and how hard the game is for people
- The two games on a real PC-98
- FreeDOS and the built-in demo on the board: nobody has written down that they were seen there
- Windows, and building on Linux or Windows
- The page for the board in Safari and Firefox: they have no Web Serial
- The games in the browser: a gamepad, a real telephone, Safari and Firefox
