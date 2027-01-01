"""Draws the simple gates, own pixels: a plate for each mode, the items, and `src/gates.txt`, which tells
`src/plate.rs` how high each pixel is and what lights it. Usage: python gates.py [preview.png]

Row 0 is the edge a gate gives its signal to. Pixels of the map: `.` the plate, `F R B L` the trace to that
edge, `o` a trace lit with the output, `#` a raised part that stays dark, `s` one lit with the output, `t` the
same a step higher, `1` and `2` the left and the right way through a multiplexer.
"""
import sys
from pathlib import Path

from PIL import Image

CRATE = Path(__file__).parents[1]
OUT = CRATE / "assets/kubache_circuits/textures"


def rgb(text):
    return tuple(int(text[i:i + 2], 16) for i in (0, 2, 4))


PLATE = [rgb(c) for c in ("b9b8b2", "c6c5bf", "c9c8c2", "d3d2cc")]
SHADE, SHINE, BED = rgb("8d8c88"), rgb("e6e5df"), rgb("8f8e8b")
DARK, LIT = [rgb("511410"), rgb("7a2018")], [rgb("ff3a22"), rgb("b3160c")]
HOT = rgb("ffb09a")
RIM, RIM_LIT, RIM_DARK = rgb("2b2a30"), (64, 63, 69), (32, 32, 36)
FILL, SCREEN, WAY = rgb("6a1d16"), rgb("1e1a1c"), rgb("4b2a28")
DOT, NO_DOT = rgb("e8d9b0"), rgb("3a3336")

DOME = """
...####...
.########.
.########.
##########
##########
##########
##########
##########
##########"""
ARROW = """
....##....
...####...
..######..
.########.
.########.
##########
##########
####..####
##......##"""
ARC = """
....##....
..######..
.########.
##########
##########
###....###
#........#
..######..
###....###"""
TRIANGLE = """
....##....
....##....
...####...
...####...
..######..
..######..
.########.
.########.
##########"""
TRAPEZE = """
...####...
...####...
..######..
..######..
.########.
.########.
##########
##########
##########"""
SQUARE = "\n" + "\n".join(["#" * 10] * 9)
DIAL = "\n" + "\n".join(["#" * 10] * 10)

WAVE = [(4, 10), (5, 10), (6, 10), (6, 9), (6, 8), (6, 7), (6, 6), (7, 6), (8, 6), (9, 6), (9, 7), (9, 8), (9, 9),
        (9, 10), (10, 10), (11, 10)]
LEFT_WAY = [(4, 11), (5, 11), (5, 10), (6, 9), (6, 8), (7, 7), (7, 6), (7, 5)]

# The symbol, whether there is a torch, the inputs, the outputs, and the edges that bits 0, 1, 2 of the mode switch off.
GATES = {
    "or": (ARROW, False, "RBL", "F", "RBL"),
    "nor": (ARROW, True, "RBL", "F", "RBL"),
    "not": (TRIANGLE, True, "B", "RFL", "RFL"),
    "and": (DOME, False, "RBL", "F", "RBL"),
    "nand": (DOME, True, "RBL", "F", "RBL"),
    "xor": (ARC, False, "RL", "F", ""),
    "xnor": (ARC, True, "RL", "F", ""),
    "buffer": (TRIANGLE, False, "B", "FRL", "RL"),
    "multiplexer": (TRAPEZE, False, "RBL", "F", ""),
    "pulse_former": (SQUARE, False, "B", "F", ""),
    "repeater": (DIAL, False, "B", "F", ""),
}
MODES = {"repeater": 9, "buffer": 4, "xor": 1, "xnor": 1, "multiplexer": 1, "pulse_former": 1}
INPUTS = {
    "L": [(x, y) for x in range(4) for y in (7, 8)],
    "R": [(x, y) for x in range(12, 16) for y in (7, 8)],
    "B": [(x, y) for x in (7, 8) for y in range(11, 16)],
}


def draw(kind, mode, is_lit=False, is_icon=False):
    """The colours by pixel, and the map. An icon shows the way a multiplexer takes without inputs."""
    symbol, has_torch, inputs, outputs, switched = GATES[kind]
    off = {edge for bit, edge in enumerate(switched) if mode >> bit & 1}
    colors, marks = {}, {(x, y): "." for x in range(16) for y in range(16)}
    for x, y in marks:
        grain = (x * 7 + y * 13 + (x * y) % 5 * 3) % 11
        colors[x, y] = PLATE[0 if grain == 0 else 3 if grain == 5 else 1 if (x + y) % 2 else 2]
        if min(x, y, 15 - x, 15 - y) == 0:
            colors[x, y] = SHINE if 0 in (x, y) else SHADE

    traces = {}
    for edge in inputs:
        if edge not in off:
            traces |= {at: (edge, False) for at in INPUTS[edge]}
    traces |= {(x, y): ("o" if y > 1 else "F", is_lit) for x in (7, 8) for y in range(5) if y > 1 or "F" not in off}
    for edge, row, far, near in (("L", range(1, 7), 0, 1), ("R", range(9, 15), 15, 14)):
        if edge in outputs and edge not in off:
            ways = [(x, 2) for x in row] + [(near, y) for y in range(2, 9)] + [(far, y) for y in (7, 8)]
            traces |= {at: (edge, is_lit) for at in ways}
    for x, y in traces:
        for at in [(x + i, y + j) for i in (-1, 0, 1) for j in (-1, 0, 1)]:
            if at in marks and at not in traces:
                colors[at] = BED
    for (x, y), (mark, lit) in traces.items():
        first = 7 in (x, y)
        colors[x, y] = HOT if lit and first and (x + y) % 4 == 0 else LIT[0] if lit else DARK[first]
        marks[x, y] = mark

    top = 3 if symbol is DIAL else 4
    filled = {(3 + x, top + y) for y, row in enumerate(symbol.split()) for x, c in enumerate(row) if c == "#"}
    is_screen = symbol in (TRAPEZE, SQUARE, DIAL)
    for x, y in filled:
        if {(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)} <= filled:
            colors[x, y] = SCREEN if is_screen else LIT[0] if is_lit else FILL
            marks[x, y] = "#" if is_screen else "s"
        else:
            colors[x, y] = RIM_LIT if not {(x - 1, y), (x, y - 1)} <= filled else RIM_DARK
            marks[x, y] = "#"
    if kind == "multiplexer":
        for x, y in LEFT_WAY:
            colors[x, y], colors[15 - x, y] = WAY, DARK[1] if is_icon else WAY
            marks[x, y], marks[15 - x, y] = "1", "2"
    if kind == "pulse_former":
        for at in WAVE:
            colors[at] = LIT[0] if is_lit else DARK[1]
            marks[at] = "s"
    if kind == "repeater":
        for n in range(9):
            for at in [(4 + n % 3 * 3 + i, 4 + n // 3 * 3 + j) for i in (0, 1) for j in (0, 1)]:
                colors[at] = DOT if n <= mode else NO_DOT
                marks[at] = "s" if n <= mode else "#"
    if has_torch:
        for x, y in [(x, y) for x in range(6, 10) for y in range(1, 5)]:
            if x in (7, 8) and y in (2, 3):
                colors[x, y], marks[x, y] = HOT if is_lit else DARK[1], "t"
            elif x in (7, 8) or y in (2, 3):
                colors[x, y], marks[x, y] = RIM, "#"
    return colors, marks


def image(colors):
    picture = Image.new("RGBA", (16, 16))
    for at, color in colors.items():
        picture.putpixel(at, color + (255,))
    return picture


def main():
    (OUT / "block/gate").mkdir(parents=True, exist_ok=True)
    maps, rows = [], []
    for kind, (_, has_torch, *_) in GATES.items():
        row = []
        for mode in range(MODES.get(kind, 7)):
            colors, marks = draw(kind, mode)
            plate = image(colors)
            plate.save(OUT / f"block/gate/{kind}_{mode}.png")
            maps += [f"{kind} {mode}"] + ["".join(marks[x, y] for x in range(16)) for y in range(16)]
            row.append(plate)
        icon = image(draw(kind, 0, has_torch, True)[0])
        icon.save(OUT / f"item/{kind}_gate.png")
        rows.append([icon, image(draw(kind, 0, True)[0])] + row)
    (CRATE / "src/gates.txt").write_text("\n".join(maps) + "\n", newline="\n")
    if len(sys.argv) > 1:
        sheet = Image.new("RGB", (11 * 104 + 4, 11 * 104 + 4), (46, 47, 54))
        for y, row in enumerate(rows):
            for x, picture in enumerate(row):
                sheet.paste(picture.resize((96, 96), Image.NEAREST).convert("RGB"), (4 + x * 104, 4 + y * 104))
        sheet.save(sys.argv[1])


main()
