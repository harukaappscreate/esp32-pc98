#!/usr/bin/env python3
# Copyright (c) 2026 haruka_apps. MIT License.
"""Build an external PC-98 font image from BDF files (e.g. Shinonome fonts).

Output layout (matches `crates/pc98-core/src/font.rs`):
    0x00000..0x01000 : 256 ANK 8x16 glyphs (16 bytes each)
    0x01000..        : 94 x 94 JIS X 0208 16x16 glyphs (32 bytes each, 282,752 bytes)

Usage (Shinonome 0.9.11, effectively public domain):
    python3 tools/make_font.py \\
        --ank16 shinonome-0.9.11/bdf/shnm8x16r.bdf \\
        --kanji16 shinonome-0.9.11/bdf/shnmk16.bdf \\
        -o roms/pc98font.bin

Generated font files are for local use; do not commit them.
"""

import argparse
import sys

ANK16_OFFSET = 0x00000
KANJI16_OFFSET = 0x01000
TOTAL_SIZE = KANJI16_OFFSET + 94 * 94 * 32


def read_bdf(path):
    glyphs = {}
    enc = None
    bitmap = None
    with open(path, encoding="latin-1") as f:
        for raw in f:
            line = raw.strip()
            if line.startswith("ENCODING "):
                enc = int(line.split()[1])
            elif line == "BITMAP":
                bitmap = []
            elif line == "ENDCHAR":
                if bitmap is not None and enc is not None and enc >= 0:
                    glyphs[enc] = bitmap
                enc, bitmap = None, None
            elif bitmap is not None and line:
                bitmap.append(bytes.fromhex(line))
    return glyphs


def put(image, offset, rows, width_bytes, height):
    for y in range(height):
        row = rows[y] if y < len(rows) else b""
        row = (row + bytes(width_bytes))[:width_bytes]
        image[offset + y * width_bytes : offset + (y + 1) * width_bytes] = row


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--ank16", help="8x16 JIS X 0201 BDF (e.g. shnm8x16r.bdf)")
    ap.add_argument("--kanji16", help="16x16 JIS X 0208 BDF (e.g. shnmk16.bdf)")
    ap.add_argument("-o", "--output", required=True)
    args = ap.parse_args()
    if not (args.ank16 or args.kanji16):
        ap.error("specify at least --ank16 or --kanji16")

    image = bytearray(TOTAL_SIZE)
    if args.ank16:
        count = 0
        for code, rows in read_bdf(args.ank16).items():
            if 0 <= code < 256:
                put(image, ANK16_OFFSET + code * 16, rows, 1, 16)
                count += 1
        print(f"8x16 ANK: {count} glyphs", file=sys.stderr)

    if args.kanji16:
        count = 0
        for code, rows in read_bdf(args.kanji16).items():
            hi = (code >> 8) & 0xFF
            lo = code & 0xFF
            if 0x21 <= hi <= 0x7E and 0x21 <= lo <= 0x7E:
                off = KANJI16_OFFSET + ((hi - 0x21) * 94 + (lo - 0x21)) * 32
                put(image, off, rows, 2, 16)
                count += 1
        print(f"16x16 Kanji: {count} glyphs", file=sys.stderr)

    with open(args.output, "wb") as f:
        f.write(image)
    print(f"Wrote {args.output} ({len(image)} bytes)", file=sys.stderr)


if __name__ == "__main__":
    main()
