"""Draws Chez Haruo's 8-bit logo, an arcade cabinet: the app, tray and notification icons and the
title bar's SVGs, all from the pixel grids below. Needs only Python.

    python tools/brand-icons.py
"""

import struct
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# '#' outline, 'B' body, 'b' its shade, 'o' the screen, 'w' light, 'k' dark
COLORS = {
    "#": (0x1B, 0x18, 0x20),
    "B": (0xC9, 0xB3, 0xE6),
    "b": (0x9F, 0x86, 0xC4),
    "o": (0xF3, 0x9B, 0xB0),
    "w": (0xFF, 0xFF, 0xFF),
    "k": (0x1B, 0x18, 0x20),
}

# The arcade cabinet, drawn by hand for each small size.
G16 = """
..############..
..#oooooooooo#..
..#oowwwwwwoo#..
..############..
..#B########B#..
..#B#oooooo#B#..
..#B#owoowo#B#..
..#B#oooooo#B#..
..#B#oooooo#B#..
.##B########B##.
.#BBkBBBBoBwBB#.
.##############.
..#BBBBBBBBBB#..
..#BBBB##BBBB#..
..#BBBBBBBBBB#..
..############..
""".split()
G20 = """
...##############...
...#oooooooooooo#...
...#oowwwwwwwwoo#...
...#oooooooooooo#...
...##############...
...#BB########BB#...
...#B#oooooooo#B#...
...#B#oowoowoo#B#...
...#B#oowoowoo#B#...
...#B#oooooooo#B#...
...#B#oooooooo#B#...
..##BB########BB##..
.##BkBBBBBBBBBBBB##.
.#BBkBBBBBoBBwBBBB#.
.##################.
...#BBBBBBBBBBBB#...
...#BBBB####BBBB#...
...#BBBB#kk#BBBB#...
...#BBBBBBBBBBBB#...
...##############...
""".split()
G24 = """
...##################...
...#oooooooooooooooo#...
...#oowwowwwwwwowwoo#...
...#oowwowwwwwwowwoo#...
...#oooooooooooooooo#...
...##################...
...#BB############BB#...
...#BB#oooooooooo#BB#...
...#BB#oooooooooo#BB#...
...#BB#ooowoowooo#BB#...
...#BB#ooowoowooo#BB#...
...#BB#oooooooooo#BB#...
...#BB#oooooooooo#BB#...
...#BB############BB#...
..##BBBBBBBBBBBBBBBB##..
.##BBkkBBBBBBBooBBwwB##.
.#BBBkkBBBBBBBooBBwwBB#.
.######################.
...#BBBBBBBBBBBBBBBB#...
...#BBBBB######BBBBB#...
...#BBBBB#oBBo#BBBBB#...
...#BBBBB######BBBBB#...
...#BBBBBBBBBBBBBBBB#...
...##################...
""".split()
G32 = """
....########################....
....#oooooooooooooooooooooo#....
....#owowoowoowwoowowoowwoo#....
....#owowowowowowowowowoowo#....
....#owwwowwwowwoowowowoowo#....
....#owowowowowowowowowoowo#....
....#owowowowowowowwwoowwoo#....
....#oooooooooooooooooooooo#....
....########################....
....#BB##################BB#....
....#BB#oooooooooooooooo#BB#....
....#BB#oooooooooooooooo#BB#....
....#BB#oooowwoooowwoooo#BB#....
....#BB#oooowwoooowwoooo#BB#....
....#BB#oooooooooooooooo#BB#....
....#BB#ooowoooooooowooo#BB#....
....#BB#oooowwwwwwwwoooo#BB#....
....#BB#oooooooooooooooo#BB#....
....#BB#oooooooooooooooo#BB#....
....#BB##################BB#....
...##BBBBBBBBBBBBBBBBBBBBBB##...
..##BBkkBBBBBBBBBBBooBBwwBBB##..
.##BBBkkBBBBBBBBBBBooBBwwBBBB##.
.#BBBBkkBBBBBBBBBBBBBBBBBBBBBB#.
.##############################.
....#bbbbbbbbbbbbbbbbbbbbbb#....
....#BBBBBBB########BBBBBBB#....
....#BBBBBBB#ooBBoo#BBBBBBB#....
....#BBBBBBB#ooBBoo#BBBBBBB#....
....#BBBBBBB########BBBBBBB#....
....#BBBBBBBBBBBBBBBBBBBBBB#....
....########################....
""".split()
# '#' the letter, 'o' the rising sun
WORD = """
.#####..##..........................##.....##...............................
#######.##..........................##.....##...............................
##...##.######...#####..#######.....##.ooo.##..#####..##.###.##...##..#####.
##......#######.##...##.#######.....##ooooo##......##.######.##...##.#######
##......##...##.#######....###......##ooooo##..######.###....##...##.##...##
##...##.##...##.##.......###........##.....##.##...##.##.....##...##.##...##
#######.##...##.#######.#######.....##.....##.#######.##.....#######.#######
.#####..##...##..#####..#######.....##.....##..######.##......######..#####.
""".split()
# the drawing for each icon size, always in whole pixels
DRAWN = {
    16: G16, 20: G20, 24: G24, 32: G32, 40: G20,
    48: G24, 64: G32, 128: G32, 256: G32, 512: G32,
}  # fmt: skip


def cabinet(size):
    """The cabinet on nothing, as RGBA rows."""
    grid = DRAWN[size]
    cell = size // len(grid)
    rows = []
    for line in grid:
        row = b"".join(bytes((*COLORS.get(c, (0, 0, 0)), 255 * (c != "."))) * cell for c in line)
        rows += [row] * cell
    return rows


def png(size, rows):
    def chunk(kind, data):
        crc = zlib.crc32(kind + data)
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", crc)

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(b"".join(b"\0" + r for r in rows), 9))
        + chunk(b"IEND", b"")
    )


def bitmap(size, rows):
    """An icon entry older readers take: a bottom-up BGRA bitmap."""
    head = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    body = b"".join(
        bytes(v for i in range(0, len(r), 4) for v in (r[i + 2], r[i + 1], r[i], r[i + 3]))
        for r in reversed(rows)
    )
    return head + body + bytes((size + 31) // 32 * 4 * size)


def ico(sizes):
    images = []
    for size in sizes:
        rows = cabinet(size)
        images.append((size, png(size, rows) if size == 256 else bitmap(size, rows)))
    out = struct.pack("<HHH", 0, 1, len(images))
    at = 6 + 16 * len(images)
    for size, data in images:
        side = size % 256
        out += struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(data), at)
        at += len(data)
    return out + b"".join(data for _, data in images)


def svg(grid, which):
    """The cells in `which`, 4 units each, as one path."""
    path = ""
    for y, row in enumerate(grid):
        x = 0
        while x < len(row):
            end = x
            while end < len(row) and row[end] in which:
                end += 1
            if end > x:
                path += f"M{x * 4} {y * 4}h{(end - x) * 4}v4H{x * 4}z"
            x = max(end, x + 1)
    w, h = len(grid[0]) * 4, len(grid) * 4
    return (
        f'<svg width="{w}" height="{h}" viewBox="0 0 {w} {h}" fill="none" '
        f'xmlns="http://www.w3.org/2000/svg">\n<path d="{path}" fill="white"/>\n</svg>\n'
    )


def main():
    app = ROOT / "crates/hydra-gpui"
    icons = app / "assets/icons"
    # one colour, where the app tints it
    mark = [row[1:15] for row in G16]
    (icons / "hydra-logo.svg").write_text(svg(mark, "Bow"), newline="\n")
    for name, grid, body in (("brand-mark", mark, "Bw"), ("brand-word", WORD, "#")):
        (icons / f"{name}.svg").write_text(svg(grid, body), newline="\n")
        (icons / f"{name}-sun.svg").write_text(svg(grid, "o"), newline="\n")
    sizes = (16, 20, 24, 32, 40, 48, 64, 128, 256)
    (app / "resources/hydra.ico").write_bytes(ico(sizes))
    (app / "resources/hydra.png").write_bytes(png(256, cabinet(256)))
    (ROOT / "resources/icon.png").write_bytes(png(512, cabinet(512)))
    tray = png(32, cabinet(32))
    (ROOT / "resources/tray-icon.png").write_bytes(tray)
    (ROOT / "resources/tray-icon-dark.png").write_bytes(tray)


main()
