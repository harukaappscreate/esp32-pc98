#!/usr/bin/env python3
"""A PC-98 hard disk (8 heads, 17 sectors of 512 bytes): boot sector, program, and from sector 1024 on the files
that are read later. First call: --plan disk.h FILES..., then: boot.bin game.bin out.img FILES...
Copyright (c) 2026-2027 haruka_apps. MIT License."""
import os, struct, sys
START = 1024
size = lambda f: (os.path.getsize(f) + 511) // 512
if sys.argv[1] == "--plan":
    at, out = START, "static const u32 disk_at[][2] = {\n"
    for f in sys.argv[3:]:
        assert size(f) * 512 <= 0x570000 - 0x190000, f
        out += f"    {{{at}, {size(f)}}}, /* {os.path.basename(f)} */\n"
        at += size(f)
    open(sys.argv[2], "w").write(out + "};\n")
    sys.exit()
boot, game, out, files = bytearray(open(sys.argv[1], "rb").read()), open(sys.argv[2], "rb").read(), sys.argv[3], sys.argv[4:]
assert len(boot) == 512 and boot[4:8] == b"IPL1"
n = (len(game) + 511) // 512
assert n < START, f"the program is too large: {n} sectors"
boot[0x10:0x14] = struct.pack("<I", n)
image = bytes(boot) + game
image += bytes(START * 512 - len(image))
for f in files:
    b = open(f, "rb").read()
    image += b + bytes(-len(b) % 512)
image += bytes(-len(image) % (8 * 17 * 512))
open(out, "wb").write(image)
print(f"{out}: {len(image)} bytes, the program {len(game)}")
