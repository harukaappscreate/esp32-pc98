# esp32-pc98 (unofficial)

**A PC-98 on a microcontroller: an emulator of NEC's 386 computers for Japan, written in Rust for the ESP32-S3. It starts Linux 7.2, and it plays two 3D shooters of its own in 256 colours with sound: DEEPER, and BENT LIGHT, a flight around a black hole.** ([日本語](README.ja.md))

Unlike [98S3](https://github.com/mochimochi-man/98S3), the PC-9801 for the ESP32-S3 that was there before, it emulates the 32-bit mode of the 386, so Linux for the PC-98 starts, and the same emulator runs in the browser.

### ▶ Play in the browser: [DEEPER](https://harukaappscreate.github.io/esp32-pc98/) or [BENT LIGHT](https://harukaappscreate.github.io/esp32-pc98/#bentlight)

[<img src="images/deeper.gif" width="49%" alt="DEEPER, a 3D shooter, in the emulator: a giant ship, a city at night, a tunnel, liquid metal, a fractal">](https://harukaappscreate.github.io/esp32-pc98/) [<img src="images/bentlight.gif" width="49%" alt="BENT LIGHT, a 3D shooter, in the emulator: a black hole with its bent ring, a twisted beam, a star that is torn apart, the fall, the ring of light">](https://harukaappscreate.github.io/esp32-pc98/#bentlight)

There the same emulator runs on your computer or telephone, made into WebAssembly. What follows is about the board.

No JIT, and no assembly in the emulator: a plain interpreter in Rust, `no_std`. No ROM of NEC is needed, and none is included.

> An **unofficial hobby project** by one person, not connected with or endorsed by NEC or the makers of the software named here. No warranty.

## What runs

| | | Seen on the board |
|---|---|---|
| **DEEPER** | The 3D shooter in the left picture above: a title and seven scenes. MIT, [included](games/deeper/) | yes |
| **BENT LIGHT** | The one in the right picture: a title, five scenes and an end. MIT, [included](games/bentlight/) | yes |
| **Linux 7.2** | [Linux/pc98](https://github.com/awemorris/linux-pc98) by awemorris with BusyBox, as far as a shell, in 5 MB of memory | yes |
| **A demo in 256 colours** | Built into the firmware. It starts when there is no disk | only in the version for a computer |
| **FreeDOS(98)** | [FreeDOS for the PC-98](https://github.com/lpproj/fdkernel), up to `A:\>` and `DIR` | only in the version for a computer |

Linux and FreeDOS are not part of this repository. A [small program](tools/make_disks.py) gets them from their authors.

![Linux 7.2 starts on the emulated PC-98 and answers uname, cpuinfo and free](images/linux.gif)

![Six scenes of DEEPER](images/scenes.png)

![The title and the five scenes of BENT LIGHT](images/bentlight_scenes.png)

In BENT LIGHT the arch over the black hole is the back of the flat disk around it: the light comes over the top. Enemies behind the hole appear twice, and shots are bent as well. The way of the light was calculated beforehand on a computer of today; what the 386 does is to move the colours and to draw the enemies, the shots and the ship. [More about it](games/bentlight/).

The pictures were recorded with the same emulator on a computer, at the 8 MHz of the board. In the GIF of Linux the start runs four times as fast. Those of the games are a few cuts out of one game each, for BENT LIGHT out of its demo.

## How fast it is

From the log of the board on January 1, 2027 (ESP32-S3 at 240 MHz, PSRAM at 40 MHz):

| | The PC-98 runs at | Time the CPU core needs | New pictures on the display |
|---|---|---|---|
| **DEEPER**, 160 seconds: one round of its demo through all scenes, and the title | **55.1 to 56.4 frames a second** (full speed is 56.4) | 61 to 84% | 8.3 to 14.3 a second, 11 on average |
| DEEPER, the scene with the liquid metal (the heaviest) | 56.4 | 84% | 8.3 to 8.6 a second |
| **Linux**, waiting at the prompt | **56.4** | 16% | 3 to 4 a second |
| Linux, while it starts | 9 while the kernel is loaded (12 seconds), then 33 to 45 | 84 to 99% | 3 to 4 a second |

Linux takes about 42 seconds from the first line of the log to *Please press Enter*.

BENT LIGHT was played on the board, but not measured there. In the version for a computer, with the same 8 MHz, it draws 10 to 25 new pictures a second.

There are two kinds of "fps" here. The first column says whether the PC-98 keeps time: music, clock and game speed depend on it. The last one says how many different pictures you see. DEEPER draws every dot with the emulated 386, so a picture takes it four to seven frames. The number in the corner of the game is this second kind.

### Why 56.4?

A PC-98 sends its picture to the monitor 56.4 times a second, not 60. It follows from its dot clock:

```
21.0526 MHz ÷ (848 dots × 440 lines) = 56.4 Hz      (24.83 kHz for one line)
```

848 and 440 include the border that is not seen around the 640 × 400 dots. Data sheets of monitors list this timing, for example [24.83 kHz and 56.42 Hz, 848 × 440](https://auto.manualsonline.com/manuals/mfg/acer/acer_al1715_etl2102105.html?p=13) and [24.8 kHz and 56.4 Hz at 21.053 MHz](https://jp.sharp/products/llt1820/text/system.html).

The emulator gives the 386 140,000 clock cycles for each of these frames: 140,000 × 56.4 = 7.9 million a second, the "8 MHz" of the PC-98. At 56.4 it waits for the next frame. More would be a PC-98 that runs too fast. How many cycles an instruction takes is simplified, so do not use it to measure programs.

## What you need

- A board with an **ESP32-S3 N16R8** (16 MB flash, 8 MB PSRAM) and its pins soldered
- A 2.4 inch SPI display, 240 × 320, with an **ILI9341**
- 8 jumper wires, and a USB cable that carries data
- A computer with Chrome or Edge

| Display | Board | |
|---|---|---|
| VCC | 5V | read the note below |
| GND | GND | |
| CS | 3 | |
| RESET | 1 | |
| DC | 2 | |
| SDI (MOSI) | 42 | |
| SCK | 41 | |
| LED | 3V3 | the light behind the picture |

The other pins of the display stay free. It is the wiring of [esp32-x68k](https://github.com/harukaappscreate/esp32-x68k): one board for both.

- **Unplug the USB cable before you change wires.**
- Do not mix up **3** and **3V3**.
- Only VCC gets 5 V, and only if the data sheet of your display allows it. Some displays want 3.3 V. 5 V on a numbered pin can destroy the board.
- Of two USB sockets, use the one named *USB* or *USB-OTG*, not *UART* or *COM*.

The picture also comes to the browser, so it may do without the display. That was not tried.

## Put it on the board

**This erases what is on the board now.**

### One of the games, with Chrome alone

1. Download [`esp32-pc98-deeper.bin`](https://github.com/harukaappscreate/esp32-pc98/releases/latest/download/esp32-pc98-deeper.bin) (3.8 MB) or [`esp32-pc98-bentlight.bin`](https://github.com/harukaappscreate/esp32-pc98/releases/latest/download/esp32-pc98-bentlight.bin) (9.7 MB). The board holds one of them at a time.
2. Open <https://espressif.github.io/esptool-js/>, the flash tool of the maker of the chip. Press **Connect** and choose *USB JTAG/serial debug unit*.
3. Change *Flash Address* to **`0x0`**, choose the file, leave the rest as it is, and press **Program**. DEEPER took 10 seconds here; BENT LIGHT is two and a half times as large.
4. When it is done, unplug the cable and plug it in again. Close that page.

If Connect finds nothing: hold **BOOT**, press and release **RST**, release BOOT, and try again.

### With Linux, from the source

You need [Rust](https://rustup.rs/) and Python 3.

```sh
cargo install espup espflash --locked
espup install                     # Rust for this chip, once
. ~/export-esp.sh                 # in every new terminal (macOS, Linux)

cd firmware/esp32s3 && cargo build --release && cd ../..
python3 tools/make_disks.py       # gets Linux and FreeDOS, makes build/pc98_fs.img

espflash flash --confirm-port --flash-size 16mb --partition-table firmware/esp32s3/partitions.csv \
    firmware/esp32s3/target/xtensa-esp32s3-none-elf/release/pc98-esp32s3
espflash write-bin --confirm-port 0x310000 build/pc98_fs.img
```

The display turns blue, green squares appear in the corner, and Linux begins. Without Linux on the board, DEEPER begins at once. For BENT LIGHT, write `python3 tools/make_disks.py --bentlight` in the place of the line with `make_disks.py`.

## Use it

![The page that talks to the board](images/page.png)

1. Open [the page for the board](https://harukaappscreate.github.io/esp32-pc98/web/pad.html) in Chrome or Edge. It is `web/pad.html` of this repository and works as a file, too.
2. Press the button at the top right (基板とつなぐ, *connect*) and choose *esp32-pc98*.
3. Press 画面を映す, *show the screen*. Picture and sound come to the page.

The page is in Japanese. Its buttons:

| Button | |
|---|---|
| 画面を映す / 高画質で写真に保存 / 録画を始める | show the screen / save a picture of 640 × 400 / record a video with sound |
| Linux 7.2 を起動 / DEEPERを起動 / フロッピーを起動 / 256色デモを起動 | start Linux / DEEPER / the floppy (FreeDOS) / the demo |
| ピポッ！を見る | watch the PC-98 count its memory |
| 早送り (ふつう/最高速) | fast forward: no limit at 56.4 |
| CPU を速くする (8MHz/おまかせ) | a faster 386 where there is time left: good for Linux, little use in DEEPER |
| 状態を表示 / リセット / 書き込みモード | show numbers / reset / get ready to be flashed |

| | |
|---|---|
| DEEPER | arrow keys or W A S D: fly. Z, X or Space: fire, start. F: the number in the corner. A gamepad on the computer works, too |
| BENT LIGHT | the same keys. After 20 seconds at the title it plays by itself to the end. Shot down? Press Z within 9 seconds and go on from there; the last digit of the score counts how often |
| Linux | press Enter once, then type: `uname -a`, `free`, `cat /proc/cpuinfo` |

On a board with BENT LIGHT, the button for Linux (Linux 7.2 を起動) starts BENT LIGHT.

The board is a USB sound device as well, *esp32-pc98 Audio*.

## What does not work

- It was made for the programs in the table above. Other software for the PC-98, MS-DOS and Windows were not tried. Virtual 8086 mode is missing, and so is a floating point unit
- Sound: the beep and the three square waves of the YM2203. Its FM voices are silent
- Most kanji appear as boxes: only a few characters are built in
- EGC, mouse, networks
- What Linux writes to its disk is forgotten at the next start
- The display has a quarter of the dots of a PC-98. Small letters are easier to read on the page

## How it works

| Part | What it does |
|---|---|
| [`crates/i386`](crates/i386) | The 386: real and protected mode, paging, tasks. `src/fast.rs` is the quick path for ordinary 32-bit code; everything else goes the general way, and a test compares the two |
| [`crates/pc98-core`](crates/pc98-core) | The PC-98: memory, interrupts, timer, text, 16 and 256 colours, disks, floppies, sound, and a BIOS written from scratch |
| [`crates/pc98-flashfs`](crates/pc98-flashfs) | Reads the disks out of the flash |
| [`crates/pc98-pc`](crates/pc98-pc) | The same PC-98 on a computer, without a window: writes PNG, WAV and text |
| [`firmware/esp32s3`](firmware/esp32s3) | The board. One core is the 386. The other one feeds the display, USB, sound and the page |
| [`games/deeper`](games/deeper) | DEEPER in C for a bare 386. The disk is ready to use; its Makefile makes it again |
| [`games/bentlight`](games/bentlight) | BENT LIGHT, the same way |
| [`web/pad.html`](web/pad.html) | The page for the board. It loads nothing from elsewhere |
| [`crates/pc98-web`](crates/pc98-web), [`index.html`](index.html) | The same PC-98 in the browser. `web/pc98.wasm` is made from it |

Try it without a board:

```sh
cargo run --release -p pc98-pc -- --hdd0 games/deeper/DEEPER98.IMG --ext-mb 5 --frames 600 --out deeper.png
cargo test --release
```

The page in the browser, on your computer: `python3 -m http.server`, then open <http://localhost:8000/>. To make its program again (`rustup target add wasm32-unknown-unknown` once):

```sh
cargo build --profile wasm --lib --target wasm32-unknown-unknown -p pc98-web
cp target/wasm32-unknown-unknown/wasm/pc98_web.wasm web/pc98.wasm
node tests/web.mjs
```

[CHECKED.md](CHECKED.md) says what was checked, and how.

## Others on this road

- [98S3](https://github.com/mochimochi-man/98S3) by mochimochi-man was there before: a PC-9801 on the ESP32-S3, in C, with a 286 and some instructions of the 386.
- np2_espresso, by mochimochi-man too, was there even earlier (August 2026): a PC-9801 on the ESP32-S3, based on np2kai. Its page could not be found on January 1, 2027, but somebody [wrote about running it](https://note.com/naokiya_sgc/n/n0ccd64777f16) (in Japanese).
- [tiny386](https://github.com/hchunhui/tiny386) by Chunhui He runs Linux and Windows 95 on an ESP32-S3, as an IBM PC, in C.
- [neetan](https://github.com/neetandev/neetan) and [pc98-rust](https://github.com/takahirox/pc98-rust) are PC-98 emulators in Rust for computers and browsers.

No code was taken from them.

## How AI was used

haruka_apps had the idea, chose what it should run, and tried every version on the real board. The logs from there led to the corrections. "No JIT" and "nothing but Rust" are decisions of haruka_apps, too: when the AI had put six pieces of assembly into the 386 to make it faster, they had to go. AIs wrote the programs and did the measuring: one made the first version, up to Linux and DEEPER, and Claude then found why it stopped on the board, made the 386, DEEPER and the display faster, checked everything, and wrote this page. DEEPER and the base of the firmware come from [esp32-x68k](https://github.com/harukaappscreate/esp32-x68k), an earlier work of haruka_apps, made with the help of AI, too. BENT LIGHT was made by Claude: haruka_apps wanted a 3D game full of the tricks of megademos, chose this idea out of several, asked for the demo and for going on from the same place, and played it on the board.

## License

[MIT](LICENSE), DEEPER and BENT LIGHT included. [THIRD_PARTY.md](THIRD_PARTY.md) names what comes from others.

PC-98, PC-9801 and PC-9821 are names of products of NEC. Linux® is the registered trademark of Linus Torvalds in the U.S. and other countries.
