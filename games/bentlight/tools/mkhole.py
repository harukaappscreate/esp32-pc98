"""Everything that is calculated before the game starts: the pictures of the disk, where light from
a point arrives, stars, balls. Copyright (c) 2027 haruka_apps. MIT License."""
import struct, sys
import numpy as np
import hole

OUT = sys.argv[1] if len(sys.argv) > 1 else '.'
W, H, K = 800, 240, 44            # larger than the screen (640 x 200 double lines), so it can look around
GROUPS, PHASES, FIRST = 12, 16, 32
TOP = 32.0                        # degrees
rng = np.random.default_rng(7)
ring_phase = rng.random(400)
ring_light = .72 + .28 * rng.random(400)
jitter = rng.random((H, W))
jitter2 = rng.random((H, W))


def index_map(e):
    r, p, g, dark = hole.look(e, W, H * 2)
    low = r[::2] == 0             # a thin ring between two lines must not get lost
    r, p, g = (np.where(low, a[1::2], a[::2]) for a in (r, p, g))
    k = np.maximum(np.round(3 * (r / 6) ** 1.5), 1)
    ring = np.clip((r * 9).astype(int), 0, 399)
    light = np.where(r > 0, (6 / np.maximum(r, 1)) ** 1.0, 0) * np.clip((r - 6) / .5, 0, 1) * np.clip((13.5 - r) / 3, 0, 1) ** .8
    light = light * g ** 2.1 * ring_light[ring] * .60
    level = np.log2(np.maximum(light, 1e-6) / .035) / np.log2(1.35 / .035) * GROUPS     # steps of equal ratio
    grp = np.floor(level + jitter - .5).astype(int)
    ph = np.floor((k * p / (2 * np.pi) + ring_phase[ring]) * PHASES + jitter2).astype(int) % PHASES
    return np.where((r > 0) & (level > .3) & (grp >= 0), FIRST + np.clip(grp, 0, GROUPS - 1) * PHASES + ph, 0).astype(np.uint8)


def pack(im):
    """Rows of runs: u16 offset of each row; a row: u8 n, n x (u8 from, u8 length) in dwords, then at a dword border the dots."""
    rows, body = [], bytearray()
    for y in range(H):
        d = (im[y].reshape(-1, 4) != 0).any(1)
        runs, x = [], 0
        while x < W // 4:
            if not d[x]:
                x += 1
                continue
            a = x
            end = x
            while x < W // 4 and x - end < 22:       # a new run costs more than some black dots
                x += 1
                if d[x - 1]: end = x
            x = end
            runs.append((a, x - a))
        rows.append(len(body))
        body += bytes([len(runs)]) + b"".join(bytes(t) for t in runs)
        while len(body) % 4:
            body.append(0)
        for a, n in runs:
            body += im[y, a * 4:(a + n) * 4].tobytes()
    return rows, bytes(body)


def pictures():
    elev = np.degrees(np.arcsin(np.sin(np.radians(TOP)) * (np.arange(K) + .35) / (K - 1 + .35)))
    head, blob = [], bytearray()
    start = K * 4 + K * H * 4
    offs = []
    for e in elev:
        rows, body = pack(index_map(e))
        offs.append((len(blob), rows))
        blob += body
    out = bytearray()
    for i, (o, rows) in enumerate(offs):
        out += struct.pack("<%dI" % H, *[start + o + r for r in rows])
    np.array([int(round(np.sin(np.radians(e)) * 16384)) for e in elev], np.int32).tofile(OUT + "/elevations.bin")
    out = bytes(K * 4) + bytes(out) + bytes(blob)
    open(OUT + "/pictures.bin", "wb").write(out)
    print("runs a line", sum(blob[o + r] for o, rows in offs for r in rows) / K / H)
    print("pictures", len(out), "average", len(blob) // K)


def arrive():
    """rho(r, psi): how far from the middle of the hole the light of a point arrives, over the distance from the
    line camera - hole. Two ways around the hole."""
    t = hole.table()
    al = hole._alpha
    def solve(u_want, psi):       # alpha with u(psi, alpha) = u_want
        k = min(int(psi / hole.DPSI), hole.NPSI - 1)
        col = t[k]                # falls with alpha
        ok = al[col <= u_want]
        if not ok.size: return np.nan
        i = np.argmax(col <= u_want)
        if i == 0: return al[0]
        a, b = col[i - 1], col[i]
        return al[i - 1] + (al[i] - al[i - 1]) * (a - u_want) / (a - b + 1e-12)
    F = hole.FOCUS
    # stars: s = 1 + cos(psi), 16384 = 1; fine 0..1023, coarse (s >> 5)
    def star(s, way):
        c = max(min(s / 16384 - 1, 1), -1)
        psi = np.arccos(c)
        a = solve(2e-4, psi if way == 0 else 2 * np.pi - psi)
        if np.isnan(a) or a > 1.2: return 0
        return min(int(F * np.tan(a) / max(np.sin(psi), 1e-3) * 64), 2 ** 31 - 1)
    tab = []
    for way in (0, 1):
        tab += [star(s + .5, way) for s in range(1024)] + [star(s * 32 + 16, way) for s in range(1024)]
    np.array(tab, np.int32).tofile(OUT + "/stars_at.bin")
    # things: r = 2.2 .. 30 (48 steps), s: 0..510 by 2, then 512.. by 128
    rs = 2.2 * (30 / 2.2) ** (np.arange(48) / 47)
    ss = np.concatenate([np.arange(256) * 2 + 1, 512 + np.arange(253) * 128])
    th = np.zeros((2, 48, 512), np.int32)
    for way in (0, 1):
        for i, r in enumerate(rs):
            for j, s in enumerate(ss):
                psi = np.arccos(np.clip(s / 16384 - 1, -1, 1 - 1e-7))
                a = solve(1 / r, max(psi if way == 0 else 2 * np.pi - psi, .003))
                if np.isnan(a) or a > 1.25: continue
                th[way, i, j] = min(int(F * np.tan(a) / (r * max(np.sin(psi), 1e-3)) * 256), 2 ** 30)
    th.tofile(OUT + "/things_at.bin")
    print("things", th.nbytes, "stars", len(tab) * 4)
    # r squared (8 bits of fraction) -> row of the table (8 bits of fraction): by size
    return rs


def stars():
    n = 420
    v = rng.normal(size=(n, 3))
    band = rng.random(n) < .55    # a milky way, tilted
    v[band, 2] *= .12
    v /= np.linalg.norm(v, axis=1)[:, None]
    a = np.radians(58)
    m = np.array([[1, 0, 0], [0, np.cos(a), -np.sin(a)], [0, np.sin(a), np.cos(a)]])
    v[band] = v[band] @ m.T
    mag = np.minimum((rng.random(n) ** 2.2 * 3).astype(int), 2)
    az = np.mod(np.arctan2(v[:, 1], v[:, 0]) / (2 * np.pi), 1)
    o = np.argsort(az)            # so that those behind us need not be looked at
    a = np.zeros((n, 4), np.int16)
    a[:, 0] = np.floor(az[o] * 65536).astype(np.int64).astype(np.uint16).view(np.int16)
    a[:, 1] = np.round(np.hypot(v[o, 0], v[o, 1]) * 16384)
    a[:, 2] = np.round(v[o, 2] * 16384)
    a[:, 3] = mag[o]
    a.tofile(OUT + "/stars.bin")
    np.searchsorted(az[o] * 64, np.arange(64)).astype(np.uint16).tofile(OUT + "/first_star.bin")


def balls():
    """Balls of 15 sizes in 4 colours: u16 offset each; rows, then per row: s8 from, u8 length, dots."""
    sizes = [2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 24, 28, 32, 36, 40]
    blob, offs = bytearray(), []
    for col in range(4):
        for d in sizes:
            offs.append(len(blob))
            rows = d // 2
            blob += bytes([rows])
            for y in range(rows):
                yy = (y + .5) / rows * 2 - 1
                half = np.sqrt(max(1 - yy * yy, .05)) * d / 2
                n = max(int(round(half * 2)), 2)
                x = (np.arange(n) + .5 - n / 2) / (d / 2)
                z = np.sqrt(np.maximum(1 - x * x - yy * yy, 0))
                l = np.clip(-.45 * x - .55 * yy + .65 * z, 0, 1)
                sp = np.clip((-.4 * x - .5 * yy + .77 * z), 0, 1) ** 14
                v = np.clip((.12 + .7 * l + .6 * sp) * 8 + rng.random(n) - .5, 0, 7).astype(int)
                blob += struct.pack("bB", -(n // 2), n) + bytes((224 + col * 8 + v).astype(np.uint8))
    head = struct.pack("<60H", *[o + 120 for o in offs])
    open(OUT + "/balls.bin", "wb").write(head + bytes(blob))
    print("balls", 120 + len(blob))


def colours():
    """12 steps of brightness x 64 of the wave -> green, red, blue."""
    xs = [0, .10, .24, .42, .62, .80, 1]
    c = np.array([[0, 0, 0], [56, 6, 14], [150, 28, 18], [240, 104, 24], [255, 206, 112], [255, 250, 236], [188, 220, 255]], float)
    out = bytearray()
    for g in range(GROUPS):
        base = .035 * (1.35 / .035) ** ((g + .5) / GROUPS)
        for w in range(64):
            l = min((base * (.35 + .75 * w / 63)) ** .8, 1)
            rgb = [int(np.interp(l, xs, c[:, i])) for i in range(3)]
            out += bytes([rgb[1], rgb[0], rgb[2], 0])
    open(OUT + "/colours.bin", "wb").write(out)
    t = np.arange(256) / 256 * 2 * np.pi
    w = .5 + .30 * np.sin(t) + .17 * np.sin(2 * t + 1.1) + .12 * np.sin(3 * t + 2.6)
    w = (w - w.min()) / (w.max() - w.min())
    (w * 63).round().astype(np.uint8).tofile(OUT + "/wave.bin")
    (np.round(np.sin(t) * 16384).astype(np.int16)).tofile(OUT + "/sine.bin")
    (np.round(np.sin(np.arange(1024) / 512 * np.pi) * 16384).astype(np.int16)).tofile(OUT + "/fine_sine.bin")
    # r * 256 and the row in things_at (* 256), by r^2 * 256: steps of 16 below 65536, then of 64
    r2 = np.concatenate([np.arange(4096) * 16 + 8, np.arange(4096) * 64 + 32]) / 256
    np.round(np.sqrt(r2) * 256).astype(np.uint16).tofile(OUT + "/far.bin")
    row = np.log(np.sqrt(r2) / 2.2) / np.log(30 / 2.2) * 47
    (np.clip(row, 0, 46.99) * 256).astype(np.uint16).tofile(OUT + "/row_of.bin")


if __name__ == "__main__":
    pictures(); arrive(); stars(); balls(); colours()
