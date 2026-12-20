"""Draws the wtop icon and writes assets/wtop.ico (and wtop.png). Needs only the standard library.

The icon is a dark rounded tile holding a btop-style dot graph, colored with the default
theme's CPU gradient (green, yellow, red). Sizes up to 32 px use solid bars so they stay readable.
Run: python make_icon.py
"""
import os
import struct
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]

BG_TOP = (0x26, 0x26, 0x25)
BG_BOTTOM = (0x16, 0x16, 0x15)
BORDER = (0x4a, 0x4a, 0x47)
EMPTY_DOT = (0x33, 0x33, 0x31)
GRADIENT = [(0x77, 0xCA, 0x9B), (0xCB, 0xC0, 0x6C), (0xDC, 0x4C, 0x4C)]

# Column heights as fractions of the graph height: a CPU trace with a spike.
WAVE = [0.30, 0.45, 0.38, 0.55, 0.50, 0.72, 0.95, 0.68, 0.52, 0.60, 0.42, 0.50]


def lerp(a, b, t):
    return tuple(a[i] + (b[i] - a[i]) * t for i in range(3))


def grad(t):
    """Color at height t (0 bottom, 1 top)."""
    t = max(0.0, min(1.0, t))
    return lerp(GRADIENT[0], GRADIENT[1], t * 2) if t < 0.5 else lerp(GRADIENT[1], GRADIENT[2], t * 2 - 1)


def in_round_rect(x, y, x0, y0, x1, y1, r):
    if x < x0 or x > x1 or y < y0 or y > y1:
        return False
    cx = min(max(x, x0 + r), x1 - r)
    cy = min(max(y, y0 + r), y1 - r)
    return (x - cx) ** 2 + (y - cy) ** 2 <= r * r


def shapes(size):
    """Returns (tile, items): tile geometry and a list of (kind, geometry, color) drawn on it."""
    s = float(size)
    pad = s * (0.03 if size >= 48 else 0.0)
    tile = (pad, pad, s - pad, s - pad, s * 0.20)
    items = []
    if size <= 32:
        # Solid bars: 5 columns.
        heights = [0.40, 0.62, 0.95, 0.55, 0.75]
        gx0, gx1 = s * 0.17, s * 0.83
        gy0, gy1 = s * 0.18, s * 0.82
        n = len(heights)
        gap = max(1.0, s / 16)
        bw = (gx1 - gx0 - gap * (n - 1)) / n
        for i, h in enumerate(heights):
            x0 = gx0 + i * (bw + gap)
            top = gy1 - (gy1 - gy0) * h
            items.append(("bar", (x0, top, x0 + bw, gy1, gy0, gy1), None))
        return tile, items
    cols = 12 if size >= 64 else 8
    rows = cols
    wave = WAVE if cols == 12 else [WAVE[i] for i in (0, 3, 5, 6, 7, 9, 10, 11)]
    gx0, gx1 = s * 0.16, s * 0.84
    gy0, gy1 = s * 0.16, s * 0.84
    cell = (gx1 - gx0) / cols
    r = cell * 0.36
    for c in range(cols):
        filled = round(wave[c] * rows)
        for row in range(rows):  # row 0 is the bottom
            cx = gx0 + (c + 0.5) * cell
            cy = gy1 - (row + 0.5) * cell
            if row < filled:
                color = grad((row + 0.5) / rows)
            else:
                color = EMPTY_DOT
            items.append(("dot", (cx, cy, r), color))
    return tile, items


def render(size):
    tile, items = shapes(size)
    x0, y0, x1, y1, rad = tile
    ss = 4 if size < 128 else 3
    border_w = max(1.0, size / 48)
    px = bytearray()
    for y in range(size):
        px.append(0)  # PNG filter byte
        for x in range(size):
            acc = [0.0, 0.0, 0.0, 0.0]
            for sy in range(ss):
                for sx in range(ss):
                    fx = x + (sx + 0.5) / ss
                    fy = y + (sy + 0.5) / ss
                    if not in_round_rect(fx, fy, x0, y0, x1, y1, rad):
                        continue
                    t = (fy - y0) / (y1 - y0)
                    col = lerp(BG_TOP, BG_BOTTOM, t)
                    if not in_round_rect(fx, fy, x0 + border_w, y0 + border_w, x1 - border_w,
                                         y1 - border_w, max(0.0, rad - border_w)):
                        col = BORDER
                    for kind, g, color in items:
                        if kind == "dot":
                            cx, cy, r = g
                            if (fx - cx) ** 2 + (fy - cy) ** 2 <= r * r:
                                col = color
                                break
                        else:
                            bx0, btop, bx1, by1, gy0, gy1 = g
                            if bx0 <= fx <= bx1 and btop <= fy <= by1:
                                col = grad((gy1 - fy) / (gy1 - gy0))
                                break
                    acc[0] += col[0]
                    acc[1] += col[1]
                    acc[2] += col[2]
                    acc[3] += 1
            n = ss * ss
            a = acc[3] / n
            if acc[3]:
                px += bytes((round(acc[0] / acc[3]), round(acc[1] / acc[3]), round(acc[2] / acc[3]),
                             round(a * 255)))
            else:
                px += b"\0\0\0\0"
    return png(size, bytes(px))


def png(size, raw):
    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data
                + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF))

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 9))
            + chunk(b"IEND", b""))


def main():
    images = [(s, render(s)) for s in SIZES]
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    entries = b""
    for s, data in images:
        d = 0 if s >= 256 else s
        entries += struct.pack("<BBBBHHII", d, d, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    with open(os.path.join(HERE, "wtop.ico"), "wb") as f:
        f.write(header + entries + b"".join(d for _, d in images))
    with open(os.path.join(HERE, "wtop.png"), "wb") as f:
        f.write(dict(images)[256])
    print("wrote wtop.ico and wtop.png")


if __name__ == "__main__":
    main()
