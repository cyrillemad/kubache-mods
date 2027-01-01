"""Draws the textures of the wires, own pixels: items and block strips. Usage: python wires.py [preview.png]

Block strip, 16x16, read by `src/shape.rs`: columns 0-3 the top of an arm, 4-6 its side, both from
the middle of the block (row 0) outwards; rows 8-15 of columns 0-7 the knob of a lone wire, whose
middle is the crossing; rows 8-15 of columns 8-10 the side of the knob.
"""
import math
import sys
from pathlib import Path

from PIL import Image

OUT = Path(__file__).parents[1] / "assets/kubache_circuits/textures"
DYES = dict(white="e4e0d8", orange="f9801d", magenta="c74ebd", light_blue="3ab3da", yellow="fed83d", lime="80c71f",
            pink="f38baa", gray="5a6266", light_gray="9d9d97", cyan="169c9c", purple="8932b8", blue="3c44aa",
            brown="835432", green="5e7c16", red="b02e26", black="2c2d33")
ALLOY = ["2f0b08", "511410", "7a2018", "a5382a", "cf6a50"]


def rgb(text):
    return tuple(int(text[i:i + 2], 16) for i in (0, 2, 4))


def mix(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def ramp(base):
    """Outline, shadow, base, light, highlight."""
    base, black, white = rgb(base), (10, 8, 16), (255, 255, 250)
    return [mix(base, black, 0.55), mix(base, black, 0.28), base, mix(base, white, 0.22), mix(base, white, 0.5)]


def strip(sheath, core):
    """`core` None: a bare wire, two pixels wide and high."""
    image = Image.new("RGBA", (16, 16))
    put = lambda x, y, c: image.putpixel((x, y), c + (255,))
    for y in range(8):
        worn = y in (2, 6)
        if core is None:
            for x, tone in ((0, 3), (1, 2), (4, 2), (5, 1)):
                put(x, y, sheath[tone - (worn and x in (1, 4))])
        else:
            for x, tone in ((0, 3), (3, 2), (4, 2), (5, 2), (6, 1)):
                put(x, y, sheath[tone + (y == 3 and x in (0, 4)) - (y == 6 and x == 3)])
            put(1, y, core[1 - worn])
            put(2, y, core[2 - worn])
    for y in range(8):
        for x in range(8):
            edge = min(x, y, 7 - x, 7 - y)
            tone = 3 if min(x, y) == edge and edge < 2 else 2
            tone = 1 if edge == 0 and max(x, y) == 7 else tone
            color = sheath[tone]
            if edge == 3 and core:
                color = core[2 if x == y == 3 else 1]
            put(x, 8 + y, color)
        for x, tone in ((0, 2), (1, 2), (2, 1)):
            put(8 + x, 8 + y, sheath[tone])
    return image


def item(sheath, core):
    """A loop of wire with two ends."""
    def far(x, y):
        """How far a point is from the middle of the wire, where along it, and which way."""
        best = (9.0, 0, (0, 0))
        points = [(3.2, 13.0), (4.4, 11.4)]
        points += [(8 + 4.1 * math.cos(a), 6.6 + 4.1 * math.sin(a)) for a in [math.radians(140 + i * 10) for i in range(27)]]
        points += [(11.6, 11.4), (12.8, 13.0)]
        for i, (a, b) in enumerate(zip(points, points[1:])):
            d = (b[0] - a[0], b[1] - a[1])
            t = max(0, min(1, ((x - a[0]) * d[0] + (y - a[1]) * d[1]) / (d[0] ** 2 + d[1] ** 2)))
            off = (x - a[0] - d[0] * t, y - a[1] - d[1] * t)
            best = min(best, (math.hypot(*off), i, off))
        return best
    image = Image.new("RGBA", (16, 16))
    wide = 1.5 if core is None else 1.95
    inside = {(x, y): far(x + 0.5, y + 0.5) for x in range(16) for y in range(16)}
    inside = {at: f for at, f in inside.items() if f[0] <= wide}
    for (x, y), (_, where, off) in inside.items():
        bare = core is not None and y >= 12
        tones = core if bare else sheath
        lit = -(off[0] + off[1])
        tone = 4 if lit > 1.5 else 3 if lit > 0.5 else 2 if lit > -0.6 else 1
        if (x + 1, y) not in inside or (x, y + 1) not in inside:
            tone = 0
        elif tone == 4 and where % 6:
            tone = 3
        image.putpixel((x, y), tones[tone] + (255,))
    return image


def main():
    alloy = [rgb(c) for c in ALLOY]
    wires = {"red_alloy_wire": (alloy, None)}
    wires |= {f"{name}_insulated_wire": (ramp(base), alloy) for name, base in DYES.items()}
    sheet = Image.new("RGB", (9 * 132 + 4, 4 * 132 + 4), (255, 255, 255))
    for n, (name, colors) in enumerate(wires.items()):
        for row, (kind, image) in enumerate((("item", item(*colors)), ("block/wire", strip(*colors)))):
            path = OUT / kind / f"{name}.png"
            path.parent.mkdir(parents=True, exist_ok=True)
            image.save(path)
            x, y = 4 + n % 9 * 132, 4 + (n // 9 * 2 + row) * 132
            sheet.paste((139, 139, 139), (x, y, x + 128, y + 128))
            big = image.resize((128, 128), Image.NEAREST)
            sheet.paste(big, (x, y), big)
    if len(sys.argv) > 1:
        sheet.save(sys.argv[1])


main()
