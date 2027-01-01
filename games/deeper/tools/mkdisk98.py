#!/usr/bin/env python3
"""Build a bootable PC-98 IDE raw disk image (8H x 17S x 512B) for DEEPER."""
import struct
import sys

boot_path, game_path, out_path = sys.argv[1], sys.argv[2], sys.argv[3]
boot = bytearray(open(boot_path, "rb").read())
game = open(game_path, "rb").read()

assert len(boot) == 512, f"boot.bin must be 512 bytes, got {len(boot)}"
assert boot[4:8] == b"IPL1", "Missing IPL1 signature"

sectors = (len(game) + 511) // 512
# Patch sector_count dword at offset 0x10 inside boot sector.
boot[0x10:0x14] = struct.pack("<I", sectors)

game_padded = game + b"\x00" * (sectors * 512 - len(game))
image = bytes(boot) + game_padded

# Pad to exact multiple of 8 heads * 17 sectors * 512 bytes per cylinder.
cyl_bytes = 8 * 17 * 512
rem = len(image) % cyl_bytes
if rem:
    image += b"\x00" * (cyl_bytes - rem)

open(out_path, "wb").write(image)
print(f"Wrote {out_path}: {len(image)} bytes ({len(image)//cyl_bytes}C/8H/17S, game={len(game)} bytes / {sectors} sectors)")
