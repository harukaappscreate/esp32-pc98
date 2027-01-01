"""Light around a black hole that does not rotate (Schwarzschild, mass 1, so the edge is at r = 2).

A ray of light stays in one plane. u = 1/r as a function of the angle psi in that plane obeys
u'' = 3u^2 - u. So one table r(alpha, psi) for one distance of the camera is enough for every picture.
Copyright (c) 2027 haruka_apps. MIT License."""
import numpy as np

R0, FOCUS = 20.0, 430.0          # distance of the camera; dots on a screen 640 wide
INNER, OUTER = 6.0, 13.5         # the disk
NPSI, DPSI = 2600, 0.004         # psi: 0 .. 10.4


def rays(alpha, r0=R0):
    """u along the rays that leave the camera at these angles to the direction of the hole."""
    u = np.full(alpha.shape, 1 / r0)
    du = np.sqrt(1 - 2 / r0) / (r0 * np.tan(alpha))
    out = np.zeros((NPSI, alpha.size), np.float32)
    live = np.ones(alpha.shape, bool)
    f = lambda u: 3 * u * u - u
    for i in range(NPSI):
        out[i] = np.where(live, u, out[i - 1] if i else u)
        h = DPSI
        k1, l1 = du, f(u)
        k2, l2 = du + h / 2 * l1, f(u + h / 2 * k1)
        k3, l3 = du + h / 2 * l2, f(u + h / 2 * k2)
        k4, l4 = du + h * l3, f(u + h * k3)
        nu, nd = u + h / 6 * (k1 + 2 * k2 + 2 * k3 + k4), du + h / 6 * (l1 + 2 * l2 + 2 * l3 + l4)
        live = live & (u < 0.5) & (u > 0)
        u, du = np.where(live, nu, u), np.where(live, nd, du)
    return out                    # >= 0.5: fell in; <= 0: gone to the stars


_alpha = np.concatenate([np.linspace(1e-4, 0.2, 400, endpoint=False), np.linspace(0.2, 0.36, 2400, endpoint=False),
                         np.linspace(0.36, 1.3, 2000)])
_table = None


def table():
    global _table
    if _table is None:
        _table = rays(_alpha)
    return _table


def look(elevation, w=640, h=400, ss=1, shift=(0, 0)):
    """What the eye sees: r, angle and colour shift of the disk; r = 0 where there is none; black: the hole."""
    t = table()
    e = np.radians(elevation)
    x = (np.arange(w * ss) + .5) / ss - w / 2 + shift[0]
    y = h / 2 - (np.arange(h * ss) + .5) / ss * 1.0 + shift[1]
    X, Y = np.meshgrid(x / FOCUS, y / FOCUS)
    c, s = np.cos(e), np.sin(e)
    # basis: e1 from the hole to the camera, R to the right, U up
    rho = np.hypot(X, Y)
    alpha = np.arctan(rho)
    # transverse direction in the plane of the ray: (X R + Y U) / rho; z parts:
    e1z, e2z, e2r = s, Y / rho * c, X / rho
    first = np.mod(np.arctan2(-e1z, e2z), np.pi)
    ia = np.interp(alpha, _alpha, np.arange(_alpha.size))
    i0 = np.clip(ia.astype(int), 0, _alpha.size - 2)
    fa = (ia - i0).astype(np.float32)
    R = np.zeros(alpha.shape, np.float32)
    PHI = np.zeros_like(R)
    G = np.zeros_like(R)
    done = np.zeros(alpha.shape, bool)
    b = R0 * np.sin(alpha) / np.sqrt(1 - 2 / R0)
    for n in range(3):
        psi = first + n * np.pi
        k = psi / DPSI
        k0 = np.clip(k.astype(int), 0, NPSI - 2)
        fk = (k - k0).astype(np.float32)
        u = ((t[k0, i0] * (1 - fa) + t[k0, i0 + 1] * fa) * (1 - fk) + (t[k0 + 1, i0] * (1 - fa) + t[k0 + 1, i0 + 1] * fa) * fk)
        r = np.where((u > 1e-3) & (u < .499), 1 / np.maximum(u, 1e-3), 0)
        hit = ~done & (r > INNER) & (r < OUTER)
        # position in the disk: cos(psi) e1 + sin(psi) e2, e1 = (c, 0, s), e2 = (X R + Y U)/rho, R = (0, 1, 0), U = (-s, 0, c)
        px = np.cos(psi) * c + np.sin(psi) * (-s * Y / rho)
        py = np.sin(psi) * e2r
        R = np.where(hit, r, R)
        PHI = np.where(hit, np.arctan2(py, px), PHI)
        # angular momentum of the light about the axis of the disk: b * (e1 x e2)_z
        lz = b * (c * X / rho)
        om = np.maximum(r, 1) ** -1.5
        g = np.sqrt(np.maximum(1 - 3 / np.maximum(r, 3.1), 0)) / (1 - om * lz * SPIN)
        G = np.where(hit, g / np.sqrt(1 - 2 / R0), G)
        done |= hit | (u >= .499) | (u <= 1e-3)
    # the hole itself
    last = t[-1]
    dark = np.interp(alpha, _alpha, (last >= .499).astype(float)) > .5
    return R, PHI, G, dark & (R == 0)


SPIN = -1                         # -1: the left side comes towards us
