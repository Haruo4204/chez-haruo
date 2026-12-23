"""Draws Chez Haruo's 8-bit logo: the app, tray and notification icons and the
title bar's SVGs, all from the pixel grids below. Needs only Python.

    python tools/brand-icons.py
"""

import struct
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PINK, INK, PAPER, WHITE = (
    (0xF3, 0x9B, 0xB0),
    (0x13, 0x15, 0x17),
    (0xF3, 0xEC, 0xEF),
    (0xFF, 0xFF, 0xFF),
)

# '#' the letter, 'o' the rising sun
MARK = """
###........###
###........###
###........###
###........###
###..oooo..###
###.oooooo.###
###oooooooo###
###oooooooo###
###........###
###........###
###........###
###........###
###........###
""".split()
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
# whole pixels per cell at each icon size
CELL = {16: 1, 20: 1, 24: 1, 32: 2, 40: 2, 48: 2, 64: 3, 128: 5, 256: 11, 512: 22}


def tile(size, back, letter, sun):
    """The mark on a rounded square, as RGBA rows."""
    radius, cell = size * 0.2, CELL[size]
    left = (size - 14 * cell) // 2
    top = (size - 13 * cell) // 2
    rows = []
    for y in range(size):
        row = bytearray()
        for x in range(size):
            col, line = (x - left) // cell, (y - top) // cell
            at = MARK[line][col] if 0 <= col < 14 and 0 <= line < 13 else "."
            color = {"#": letter, "o": sun, ".": back}[at]
            inside = 0
            for sy in range(4):
                for sx in range(4):
                    px, py = x + (sx + 0.5) / 4, y + (sy + 0.5) / 4
                    dx = max(radius - px, px - (size - radius), 0)
                    dy = max(radius - py, py - (size - radius), 0)
                    inside += dx * dx + dy * dy <= radius * radius
            row += bytes((*color, inside * 255 // 16))
        rows.append(bytes(row))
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


def app_tile(size):
    """Pink where it is large; the near-black one stays readable when small."""
    if size > 64:
        return tile(size, PINK, INK, WHITE)
    return tile(size, INK, PAPER, PINK)


def ico(sizes):
    images = []
    for size in sizes:
        rows = app_tile(size)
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
    (icons / "hydra-logo.svg").write_text(svg(MARK, "#o"), newline="\n")
    for name, grid in (("brand-mark", MARK), ("brand-word", WORD)):
        (icons / f"{name}.svg").write_text(svg(grid, "#"), newline="\n")
        (icons / f"{name}-sun.svg").write_text(svg(grid, "o"), newline="\n")
    sizes = (16, 20, 24, 32, 40, 48, 64, 128, 256)
    (app / "resources/hydra.ico").write_bytes(ico(sizes))
    (app / "resources/hydra.png").write_bytes(png(256, app_tile(256)))
    (ROOT / "resources/icon.png").write_bytes(png(512, app_tile(512)))
    tray = png(32, app_tile(32))
    (ROOT / "resources/tray-icon.png").write_bytes(tray)
    (ROOT / "resources/tray-icon-dark.png").write_bytes(tray)


main()
