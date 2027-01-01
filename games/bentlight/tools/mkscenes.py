"""The other scenes: the star that is torn, the view from the ring of light, the twisted jet, colours.
Copyright (c) 2027 haruka_apps. MIT License."""
import struct, sys
import numpy as np
import hole
from mkhole import pack, W, H, GROUPS, PHASES, FIRST

OUT = sys.argv[1]
ONLY = sys.argv[2] if len(sys.argv) > 2 else ""
rng = np.random.default_rng(11)
jit, jit2 = rng.random((H, W)), rng.random((H, W))


def noise3(seed, n=16):
    return np.random.default_rng(seed).random((n, n, n)).astype(np.float32)


def sample(t, p):
    """Smooth periodic noise at points p (..., 3)."""
    n = t.shape[0]
    i = np.floor(p).astype(int)
    f = p - i
    f = f * f * (3 - 2 * f)
    i %= n
    j = (i + 1) % n
    g = lambda a, b, c: t[a[..., 0], b[..., 1], c[..., 2]]
    x, y, z = f[..., 0], f[..., 1], f[..., 2]
    return (((g(i, i, i) * (1 - x) + g(j, i, i) * x) * (1 - y) + (g(i, j, i) * (1 - x) + g(j, j, i) * x) * y) * (1 - z)
            + ((g(i, i, j) * (1 - x) + g(j, i, j) * x) * (1 - y) + (g(i, j, j) * (1 - x) + g(j, j, j) * x) * y) * z)


def save(name, ims):
    K = len(ims)
    blob, offs, start = bytearray(), [], K * 4 + K * H * 4
    for im in ims:
        rows, body = pack(im)
        offs.append([start + len(blob) + r for r in rows])
        blob += body
    out = struct.pack("<%di" % K, *([0] * K)) + b"".join(struct.pack("<%dI" % H, *o) for o in offs) + bytes(blob)
    open(f"{OUT}/{name}.bin", "wb").write(out)
    print(name, K, "pictures", len(out))


def index(light, phase):
    level = np.log2(np.maximum(light, 1e-6) / .035) / np.log2(1.35 / .035) * GROUPS
    grp = np.floor(level + jit - .5).astype(int)
    ph = np.floor(phase * PHASES + jit2).astype(int) % PHASES
    return np.where(level > .2, FIRST + np.clip(grp, 0, GROUPS - 1) * PHASES + ph, 0).astype(np.uint8)


# ------------------------------------------------------------ the star: balls that melt together
def star():
    t1, t2 = noise3(1), noise3(2)
    x = (np.arange(W) + .5 - W / 2) / 100
    y = (H / 2 - np.arange(H) - .5) / 50
    X, Y = np.meshgrid(x, y)
    ims = []
    hx, hy = 2.55, 1.15                                     # the small black hole that eats it
    for stage in range(4):
        for k in range(12):
            a = 2 * np.pi * k / 12
            s = [0, .45, .95, 1.35][stage]
            c = [(-.25 - .55 * s + .05 * np.sin(a), -.1 + .25 * s * np.sin(a * 1) * .4, 0.0, [1.15, 1.0, .82, .62][stage]),
                 (-.25 + .75 * s, -.25 - .25 * s + .08 * np.cos(a), .25 * np.sin(a), [.55, .72, .66, .52][stage]),
                 (-.1 - .1 * s + .1 * np.cos(a), .35 + .75 * s + .06 * np.sin(a), .2 * np.cos(a), [.5, .55, .58, .5][stage])]
            n = 9                                           # the stream towards the hole, a curve
            for i in range(1, n + 1):
                u = i / n
                px = c[1][0] * (1 - u) ** 2 + 2 * u * (1 - u) * (1.5 + .1 * np.sin(a)) + u * u * hx
                py = c[1][1] * (1 - u) ** 2 + 2 * u * (1 - u) * (-.35 + .1 * np.cos(a)) + u * u * (hy - .25)
                c.append((px, py, 0, (.33 + .07 * stage) * (1 - u * .78) * (1 + .18 * np.sin(a - u * 9))))
            z = np.full(X.shape, 2.2, np.float32)
            hit = np.zeros(X.shape, bool)
            def field(z):
                f = np.zeros_like(X)
                for (cx, cy, cz, r) in c:
                    f += np.exp(-2.2 * (((X - cx) ** 2 + (Y - cy) ** 2 + (z - cz) ** 2) / (r * r) - 1))
                return f
            lo, hi = z.copy(), z.copy()
            for st in range(44):
                f = field(z)
                new = (f >= 1) & ~hit
                hit |= new
                lo = np.where(new, z, lo)
                z = np.where(hit, z, z - .1)
            a0, b0 = lo, lo + .1
            for _ in range(6):
                m = (a0 + b0) / 2
                g = field(m) >= 1
                a0, b0 = np.where(g, m, a0), np.where(g, b0, m)
            z = a0
            e = .02
            fx = sum(-4.4 * (X - cx) / (r * r) * np.exp(-2.2 * (((X - cx) ** 2 + (Y - cy) ** 2 + (z - cz) ** 2) / (r * r) - 1)) for cx, cy, cz, r in c)
            fy = sum(-4.4 * (Y - cy) / (r * r) * np.exp(-2.2 * (((X - cx) ** 2 + (Y - cy) ** 2 + (z - cz) ** 2) / (r * r) - 1)) for cx, cy, cz, r in c)
            fz = sum(-4.4 * (z - cz) / (r * r) * np.exp(-2.2 * (((X - cx) ** 2 + (Y - cy) ** 2 + (z - cz) ** 2) / (r * r) - 1)) for cx, cy, cz, r in c)
            m = -fz / np.maximum(np.sqrt(fx * fx + fy * fy + fz * fz), 1e-6)
            p = np.stack([X, Y, z], -1)
            big = sample(t1, p * 2.1 + 5)
            fine = sample(t2, p * 5.3 + 9)
            light = np.where(hit, (.12 + .88 * np.clip(m, 0, 1) ** .8) * (.55 + .75 * big) * .95, 0)
            rim = np.where(hit, np.clip(1 - m, 0, 1) ** 4 * .5, 0)
            light = np.maximum(light, rim)
            f0 = np.max(np.stack([field(zz) for zz in (-.4, 0, .4)]), 0)
            glow = np.clip(f0, 0, 1) ** 1.5 * .30
            light = np.where(hit, light, np.where(glow > .05, glow, 0))
            phase = big * 2.3 + fine * 1.4
            # the hole with a small ring
            dx, dy = X - hx, (Y - hy)
            rr = np.hypot(dx, dy * 2.6 + .12 * dx)
            ring = np.exp(-((rr - .42) / .1) ** 2) * (1.0 - .5 * dx / .5)
            over = np.hypot(dx, dy)
            arc = np.exp(-((over - .27) / .035) ** 2)
            l2 = np.maximum(ring * np.where((over < .25) & (dy > -.02), 0, 1), arc * .8)
            dark = over < .22
            ang = np.arctan2(dy, dx) / (2 * np.pi)
            use = (l2 > .06) | dark
            light = np.where(use, np.where(dark & (ring < .2), 0, l2), light)
            phase = np.where(use, ang * 3, phase)
            ims.append(index(light, phase))
    save("star", ims)


# ------------------------------------------------------------ what is seen from the ring of light, r = 3
def ring_view():
    r0 = 3.0
    w, h = W, H * 2
    t_alpha = np.concatenate([np.linspace(1e-3, np.pi / 2 - .02, 1500, endpoint=False), np.linspace(np.pi / 2 - .02, np.pi / 2 + .12, 5000, endpoint=False),
                              np.linspace(np.pi / 2 + .12, np.pi - 1e-3, 2500)])
    old = hole.NPSI
    u = np.full(t_alpha.shape, 1 / r0)
    du = np.sqrt(1 - 2 / r0) / (r0 * np.tan(t_alpha))
    tab = np.zeros((old, t_alpha.size), np.float32)
    live = np.ones(t_alpha.shape, bool)
    f = lambda u: 3 * u * u - u
    for i in range(old):
        tab[i] = u
        hh = hole.DPSI
        k1, l1 = du, f(u); k2, l2 = du + hh / 2 * l1, f(u + hh / 2 * k1); k3, l3 = du + hh / 2 * l2, f(u + hh / 2 * k2); k4, l4 = du + hh * l3, f(u + hh * k3)
        nu, nd = u + hh / 6 * (k1 + 2 * k2 + 2 * k3 + k4), du + hh / 6 * (l1 + 2 * l2 + 2 * l3 + l4)
        live &= (u < .5) & (u > 0)
        u, du = np.where(live, nu, u), np.where(live, nd, du)
    F = 330.0
    X, Y = np.meshgrid((np.arange(w) + .5 - w / 2) / F, (h / 2 - np.arange(h) - .5) / F)
    e = np.radians(62)
    c, s = np.cos(e), np.sin(e)
    e1 = np.array([c, 0, s])                                # away from the hole: up on the screen
    fw = np.array([-s, 0, c])                               # ahead: towards the axis
    rt = np.array([0, 1, 0])
    d = fw + X[..., None] * rt + (Y[..., None] + .10) * e1
    d /= np.linalg.norm(d, axis=-1)[..., None]
    ca = -(d @ e1)
    alpha = np.arccos(np.clip(ca, -1, 1))
    e2 = d + ca[..., None] * e1
    e2 /= np.maximum(np.linalg.norm(e2, axis=-1), 1e-9)[..., None]
    first = np.mod(np.arctan2(-e1[2], e2[..., 2]), np.pi)
    ia = np.interp(alpha, t_alpha, np.arange(t_alpha.size))
    i0 = np.clip(ia.astype(int), 0, t_alpha.size - 2)
    fa = ia - i0
    R = np.zeros(alpha.shape); P = np.zeros_like(R); order = np.zeros_like(R)
    done = np.zeros(alpha.shape, bool)
    for n in range(4):
        psi = first + n * np.pi
        k = psi / hole.DPSI
        k0 = np.clip(k.astype(int), 0, old - 2)
        bad = k >= old - 2
        fk = k - k0
        uu = ((tab[k0, i0] * (1 - fa) + tab[k0, i0 + 1] * fa) * (1 - fk) + (tab[k0 + 1, i0] * (1 - fa) + tab[k0 + 1, i0 + 1] * fa) * fk)
        r = np.where((uu > 1e-3) & (uu < .499) & ~bad, 1 / np.maximum(uu, 1e-3), 0)
        hit = ~done & (r > 5.2) & (r < 14)
        q = np.cos(psi)[..., None] * e1 + np.sin(psi)[..., None] * e2
        R = np.where(hit, r, R); P = np.where(hit, np.arctan2(q[..., 1], q[..., 0]), P); order = np.where(hit, n, order)
        done |= hit | (uu >= .499) | (uu <= 1e-3) | bad
    light = np.where(R > 0, (6 / np.maximum(R, 1)) ** 1.0, 0) * np.clip((R - 5.2) / .6, 0, 1) * np.clip((14 - R) / 3, 0, 1)
    ring = np.clip((R * 9).astype(int), 0, 399)
    dice = np.random.default_rng(11)
    dice.random((2, H, W)); dice.random(129024)             # the throw that made the rings of the game
    rl, rp = .6 + .4 * dice.random(400), dice.random(400)
    light *= rl[ring] * .95 * np.where(order > 0, 1.25, 1)
    kk = np.maximum(np.round(4 * (np.maximum(R, 1) / 6) ** 1.5), 1)
    ph = kk * P / (2 * np.pi) + rp[ring]
    low = light[::2] <= .04
    light, ph = np.where(low, light[1::2], light[::2]), np.where(low, ph[1::2], ph[::2])
    save("light", [index(light, ph)])


# ------------------------------------------------------------ the jet: lines through a twisted beam with three ribs
def jet():
    widths = list(range(88, 284, 4))
    out, offs = bytearray(), []
    th = np.linspace(0, 2 * np.pi, 4000, endpoint=False)
    for w in widths:
        offs.append(len(out))
        for a in range(64):
            turn = a / 64 * 2 * np.pi / 3
            r = .62 + .38 * np.cos(3 * th) + .05 * np.cos(6 * th)
            px, pz = r * np.sin(th + turn), r * np.cos(th + turn)
            best = np.full(w, -9.0); who = np.zeros(w, int)
            cx = np.clip(((px + 1.05) / 2.1 * w).astype(int), 0, w - 1)
            o = np.argsort(pz)
            best[cx[o]] = pz[o]; who[cx[o]] = o
            for i in range(1, w):                           # no holes
                if best[i] == -9 and best[i - 1] != -9 and i < cx.max(): best[i], who[i] = best[i - 1], who[i - 1]
            dx, dz = np.gradient(px), np.gradient(pz)
            nx, nz = -dz, dx
            ln = np.hypot(nx, nz); nx, nz = nx / ln, nz / ln
            sign = np.sign(nx * px + nz * pz); nx, nz = nx * sign, nz * sign
            t = th[who]
            l = np.clip(.25 + .75 * np.clip(-.45 * nx[who] + .85 * nz[who], 0, 1), 0, 1) * (.45 + .55 * (r[who]))
            core = np.clip(1 - r[who] * 1.3, 0, 1)          # the valleys glow from inside
            l = np.where(best > -9, l ** 1.5 * .62 + core * .8 + .03, 0)
            lev = np.log2(np.maximum(l, 1e-6) / .035) / np.log2(1.35 / .035) * 12
            g = np.clip(np.floor(lev + rng.random(w) - .5), 0, 11).astype(int)
            p = np.floor((t / (2 * np.pi) * 6) * 16 + rng.random(w)).astype(int) % 16
            out += np.where(best > -9, 32 + g * 16 + p, 0).astype(np.uint8).tobytes()
    open(OUT + "/jet.bin", "wb").write(struct.pack("<49I", *[o + 392 for o in offs]) + struct.pack("<49I", *widths) + bytes(out))
    print("jet", len(out))


def ramps():
    """12 x 64 colours for every scene, as in mkhole.colours()."""
    sets = {
        "star": [(0, 0, 0), (14, 6, 52), (36, 24, 140), (40, 90, 230), (90, 190, 255), (210, 245, 255), (255, 255, 255)],
        "jet": [(0, 0, 0), (18, 4, 60), (62, 12, 142), (140, 36, 214), (224, 92, 238), (255, 206, 246), (255, 255, 255)],
        "light": [(0, 0, 0), (40, 16, 6), (130, 66, 20), (230, 150, 50), (255, 220, 130), (255, 250, 220), (255, 255, 255)],
    }
    xs = [0, .10, .24, .42, .62, .80, 1]
    for name, c in sets.items():
        c = np.array(c, float)
        out = bytearray()
        for g in range(GROUPS):
            base = .035 * (1.35 / .035) ** ((g + .5) / GROUPS)
            for w in range(64):
                l = min((base * (.45 + .65 * w / 63)) ** .8, 1)
                rgb = [int(np.interp(l, xs, c[:, i])) for i in range(3)]
                out += bytes([rgb[1], rgb[0], rgb[2], 0])
        open(f"{OUT}/colours_{name}.bin", "wb").write(out)


if __name__ == "__main__":
    for f in (ramps, jet, ring_view, star):
        if not ONLY or ONLY == f.__name__: f()
