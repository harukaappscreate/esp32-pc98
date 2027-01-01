"""The name of the game, bent a little by what it is about. Letters: Noto Sans CJK JP (SIL Open Font License).
Copyright (c) 2027 haruka_apps. MIT License."""
import os, struct, sys
import numpy as np
from PIL import Image, ImageDraw, ImageFont
W, H = 600, 150
# make FONT=/where/it/is/NotoSansCJK-Black.ttc
f = ImageFont.truetype(os.environ.get("FONT", "/usr/share/fonts/opentype/noto/NotoSansCJK-Black.ttc"), 74, index=0)
im = Image.new("L", (W, H), 0)
ImageDraw.Draw(im).text((W / 2, H / 2 + 8), "光が曲がる宇宙", 255, f, "mm")
a = np.asarray(im).astype(float)
x = np.arange(W)
lift = 30 * np.exp(-((x - W / 2) / 150) ** 2)               # over the hole the line of letters goes around it
b = np.zeros_like(a)
for i in range(W):
    b[:, i] = np.interp(np.arange(H) + lift[i], np.arange(H), a[:, i], 0, 0)
b = (b[::2] + b[1::2]) / 2 > 110                            # double lines
pad = np.pad(b, 3)
edge = np.zeros_like(pad)
for dy in (-1, 0, 1):
    for dx in (-2, -1, 0, 1, 2): edge |= np.roll(np.roll(pad, dy, 0), dx, 1)
out, n = bytearray(), 0
rows = []
for y in range(pad.shape[0]):
    c = np.where(pad[y], 15, np.where(edge[y], 1, 0))
    i, runs = 0, []
    while i < len(c):
        j = i
        while j < len(c) and c[j] == c[i]: j += 1
        if c[i]: runs.append((i, j - i, c[i]))
        i = j
    rows.append(runs)
for r in rows:
    out += struct.pack("<H", len(r)) + b"".join(struct.pack("<HBB", *t) for t in [(a, n, c) for a, n0, c in r for a, n in [(a + k, min(200, n0 - k)) for k in range(0, n0, 200)]])
open(sys.argv[1] + "/logo.bin", "wb").write(struct.pack("<HH", len(rows), pad.shape[1]) + bytes(out))
Image.fromarray((pad * 255).astype(np.uint8)).resize((pad.shape[1], pad.shape[0] * 2)).save(sys.argv[1] + "/logo.png")
print("logo", len(out), pad.shape)
