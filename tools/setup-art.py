"""Draws the setup program's pictures, the arcade cabinet glowing in a quiet night, from the pixel
grids in brand-icons.py. Needs only Python.

    python tools/setup-art.py
"""

import struct
import zlib
from math import hypot
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "packaging/windows/art"
# brand-icons.py writes the app's icons as it runs, so take all of it but the last call
brand = {"__file__": str(ROOT / "tools/brand-icons.py")}
exec((ROOT / "tools/brand-icons.py").read_text("utf-8").rstrip().removesuffix("main()"), brand)
COLORS, G24, G32 = brand["COLORS"], brand["G24"], brand["G32"]

# each panel's size and how many pixels wide one drawn pixel is
SIDES = {(202, 386): 4, (269, 515): 5, (336, 643): 7, (403, 772): 8, (430, 824): 9, (534, 1022): 11}
SMALLS = {58: (G24, 2), 77: (G24, 3), 97: (G32, 3), 116: (G32, 3), 124: (G32, 3), 159: (G32, 4)}

PAGE = (0x17, 0x14, 0x1A)
NIGHT = (0x35, 0x2A, 0x48)
GLOW = (0x8E, 0x58, 0x6C)
LINE = (0xF3, 0x9B, 0xB0)
BAYER = ((0, 8, 2, 10), (12, 4, 14, 6), (3, 11, 1, 9), (15, 7, 13, 5))

# What hangs in the sky, in drawn pixels from the cabinet's top left corner
HEART = (".oo.oo.", "owooooo", "ooooooo", ".ooooo.", "..ooo..", "...o...")
LITTLE = ("BB.BB", "BBBBB", ".BBB.", "..B..")
SPARK = ("..b..", "..B..", "bBwBb", "..B..", "..b..")
SKY = [(HEART, 19, -16), (LITTLE, 8, -10), (SPARK, 1, -29)]
SKY += [(dot, x, y) for dot, x, y in (
    ("w", 27, -31), ("b", 14, -24), ("b", -4, -17), ("B", 31, -21), ("b", 21, -36),
    ("B", 10, -38), ("b", -3, -5), ("b", 33, -7),
)]  # fmt: skip


def png(width, height, rows):
    def chunk(kind, data):
        crc = zlib.crc32(kind + data)
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", crc)

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(b"".join(b"\0" + r for r in rows), 9))
        + chunk(b"IEND", b"")
    )


def picture(width, height, cell, left, top, color):
    """RGBA rows of `color(x, y)`, one drawn pixel per cell, (0, 0) at left, top."""
    rows, last = [], None
    for py in range(height):
        y = (py - top) // cell
        if y != last:
            row = b"".join(bytes(color((px - left) // cell, y)) for px in range(width))
            last = y
        rows.append(row)
    return png(width, height, rows)


def ramp(color, amount, steps, x, y):
    """The page fading into `color`, in a few flat steps with a dither between them."""
    level = int(max(0, min(1, amount)) * steps + (BAYER[y % 4][x % 4] + 0.5) / 16)
    return tuple(p + (c - p) * level // steps for p, c in zip(PAGE, color))


def side(width, height, cell):
    left = width // 2 - 16 * cell
    top = height * 79 // 100 - 32 * cell
    edge = (width - left) // cell  # the first column cut by the right edge, or past it
    drawn = {}
    for art, dx, dy in [*SKY, (G32, 0, 0)]:
        for j, line in enumerate(art if isinstance(art, tuple | list) else [art]):
            drawn |= {(dx + i, dy + j): COLORS[c] for i, c in enumerate(line) if c != "."}

    def color(x, y):
        fade = max(0, min(1, (edge - 1 - x) / 10))
        across = abs(x - 15.5)
        if (x, y) in drawn:
            r = drawn[x, y]
        elif y < 32:
            r = ramp(NIGHT, (1 - hypot(x - 15.5, (y - 14) * 0.8) / 34) * fade, 4, x, y)
        elif y == 32:
            lit = max(0, min(1, 1.2 - across / 22)) * fade
            r = tuple(round(p + (c - p) * lit) for p, c in zip(PAGE, LINE))
        else:
            # the screen's light, spreading over the floor towards us
            r = ramp(GLOW, (1 - hypot(across / 22, (y - 32) / 13)) * fade, 5, x, y)
        return (*r, 255)

    return picture(width, height, cell, left, top, color)


def small(size, grid, cell):
    at = (size - len(grid) * cell) // 2

    def color(x, y):
        c = grid[y][x] if 0 <= y < len(grid) and 0 <= x < len(grid) else "."
        return (*COLORS[c], 255) if c != "." else (0, 0, 0, 0)

    return picture(size, size, cell, at, at, color)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for (width, height), cell in SIDES.items():
        (OUT / f"side-{width}x{height}.png").write_bytes(side(width, height, cell))
    for size, (grid, cell) in SMALLS.items():
        (OUT / f"small-{size}x{size}.png").write_bytes(small(size, grid, cell))


main()
