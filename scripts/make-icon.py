#!/usr/bin/env python3
"""Draws the app icon (two voxel worlds) with the standard library only."""
import os, struct, zlib

S = 1024
BG = (14, 18, 20)
px = [[BG] * S for _ in range(S)]


def poly(pts, c):
    ys = [p[1] for p in pts]
    for y in range(max(0, int(min(ys))), min(S, int(max(ys)) + 1)):
        xs = sorted(x1 + (y + .5 - y1) * (x2 - x1) / (y2 - y1) for (x1, y1), (x2, y2) in zip(pts, pts[1:] + pts[:1]) if (y1 <= y + .5) != (y2 <= y + .5))
        for a, b in zip(xs[::2], xs[1::2]):
            for x in range(max(0, round(a)), min(S, round(b))):
                px[y][x] = c


def cube(ox, oy, x, y, z, s, top, side):
    w, h = s * .866, s * .5
    cx, cy = ox + (x - z) * w, oy + (x + z) * h - y * s
    dim = lambda f: tuple(int(v * f) for v in side)
    poly([(cx, cy), (cx + w, cy + h), (cx, cy + 2 * h), (cx - w, cy + h)], top)
    poly([(cx - w, cy + h), (cx, cy + 2 * h), (cx, cy + 2 * h + s), (cx - w, cy + h + s)], dim(.82))
    poly([(cx, cy + 2 * h), (cx + w, cy + h), (cx + w, cy + h + s), (cx, cy + 2 * h + s)], dim(.6))


def island(ox, oy, s, cols):
    for x, z in sorted(cols, key=lambda k: (k[0] + k[1], k[0])):
        for y, (top, side) in enumerate(cols[x, z]):
            cube(ox, oy, x, y, z, s, top, side)


GRASS, DIRT, WATER, TRUNK, LEAF = (122, 190, 82), (140, 100, 66), (64, 120, 214), (116, 88, 56), (74, 140, 60)
CHORUS, END, OBSIDIAN = (168, 124, 214), (222, 222, 160), (60, 44, 84)
d, g, w = (DIRT, DIRT), (GRASS, DIRT), (WATER, DIRT)
a = {(x, z): [d, g] for x in range(3) for z in range(3)}
a.update({(2, 2): [d, w], (2, 1): [d, w], (0, 0): [d, g, g], (1, 0): [d, g, g], (0, 1): [d, g, (TRUNK, TRUNK), (TRUNK, TRUNK), (LEAF, LEAF)]})
e, p = (END, (200, 196, 130)), (CHORUS, CHORUS)
b = {(x, z): [e, e] for x in range(3) for z in range(3)}
b.update({(0, 0): [e, e, p, p], (0, 1): [e, e, p], (2, 0): [e, e, p], (1, 1): [e, (OBSIDIAN, OBSIDIAN)]})
island(664, 330, 84, b)
island(376, 512, 96, a)
raw = b"".join(b"\0" + bytes(v for q in r for v in q) for r in px)
chunk = lambda t, c: struct.pack(">I", len(c)) + t + c + struct.pack(">I", zlib.crc32(t + c))
out = os.path.join(os.path.dirname(__file__), "../apps/ios/ZMFServerHosting/Assets.xcassets/AppIcon.appiconset/icon.png")
open(out, "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", S, S, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))
