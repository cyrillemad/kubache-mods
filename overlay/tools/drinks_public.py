"""Generate the public pixel atlas from model IDs and serving sizes (Python + Pillow)."""
import argparse
import json
import re
from pathlib import Path

from PIL import Image, ImageDraw
import drinks_farm
from drinks_recipes import DRINKS
from drinks_vessel_recipes import VESSELS

BASE = Path(__file__).resolve().parents[1] / "game/create-builtin/assets/kubache_drinks"
COLORS = dict(zip((*DRINKS, "beer_wort", "carbon_dioxide", "sugar_syrup", "berry_syrup", "cola_base"),
                  "28bada 76c7ee efab34 f47614 f04557 b52968 fc76ad 853627 f8d65d ffadc2 8c54c0 e88a1e c9762c 952752 f5b42c f2da82 94543b a86324 b4cadc e4b56d 922044 672534".split(), strict=True))
# Half-width at each scan line, from rim to foot.
FORMS = {
    "glass":       [6, 6, 6, 6, 6, 5, 5, 5, 5, 5, 5, 4],
    "glass_cup":   [6, 6, 6, 6, 6, 5, 5, 5, 5, 5, 5, 4],
    "cup_coupe":   [7, 7, 6, 5, 3, 1, 1, 1, 1, 1, 3, 5],
    "wine_goblet": [4, 5, 5, 6, 6, 5, 4, 2, 1, 1, 1, 1, 4],
    "wide_cup":    [7, 7, 7, 7, 6, 6, 6, 5, 4],
    "ceramic_mug": [5, 5, 5, 5, 5, 5, 5, 5, 5, 4],
    "tulip_glass": [5, 4, 4, 4, 5, 6, 6, 6, 6, 5, 4, 2, 2, 4],
    "wheat_glass": [6, 6, 6, 6, 5, 5, 4, 4, 4, 3, 3, 3, 4, 4],
    "beer_mug":    [5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5],
}
BOTTLES = {250:(4,10), 500:(4,12), 750:(4,14), 1000:(5,14), 3000:(7,14)}


def shade(rgb, n):
    return tuple(max(0, min(255, v+n)) for v in bytes.fromhex(rgb)) + (255,)


def ingredient(name):
    colors = {
        "grapes":"a268c9", "barley":"f5bf51", "hops":"88ba48", "boiled_hops":"939237",
        "malt":"b67936", "soaked_barley":"96885e", "crushed_malt":"e0a557",
        "brewer_yeast":"ffd5ad", "limestone_dust":"ded9c8",
        "apple_pulp":"f9ac50", "apple_pomace":"c76638", "grape_pulp":"cd74ad",
        "grape_pomace":"98345d",
    }
    img = Image.new("RGBA",(16,16))
    pen = ImageDraw.Draw(img)
    if "cylinder" in name:
        size = 1 if name.startswith("small") else 3 if name.startswith("large") else 2
        w = size+2
        pen.rounded_rectangle((8-w,6-size,7+w,15), radius=2, fill="#476177", outline="#233346")
        pen.rectangle((7-w+2,7-size,8-w+2,12),fill="#8dbccd")
        pen.line((6,4-size,9,4-size),fill="#ef6344",width=2)
        fill = int(name[-1]) if name[-1].isdigit() else 4 if "co2" in name else 0
        for i in range(4):
            pen.line((8,12-2*i,9,12-2*i), fill="#60f9dc" if i<fill else "#172536")
        return img
    rgb = colors[name]
    if name in ("grapes","hops","boiled_hops","barley"):
        pen.line((6,13,9,1),fill="#635427",width=2)
        pen.polygon([(8,3),(12,0),(14,1),(12,4)],fill="#79bb3d")
        points = [(4,5),(8,5),(6,8),(10,8),(7,11),(6,13)]
    else:
        points = [(3,11),(11,11),(6,10),(8,12),(9,8),(5,7),(7,5)]
    for x,y in points:
        r = 1 if name in ("barley","brewer_yeast","malt") else 2
        pen.ellipse((x-r,y-2,x+r,y+2), fill=shade(rgb,-14), outline=shade(rgb,-74))
        pen.point((x,y-1),fill=shade(rgb,54))
    return img


def vessel(name):
    drink, form = next(((s, name[len(s)+1:]) for s in DRINKS if name not in FORMS and name.startswith(s+"_")), (None, name))
    if drink is None and not form.startswith("bottle_") and form not in FORMS:
        return ingredient(name)
    if form.startswith("bottle_"):
        _, size, *remaining = form.split("_")
        width, height = BOTTLES[int(size)]
        rows = [3, 2, 2, width-1] + [width]*(height-5) + [width-1]
        part = remaining[0] if remaining else ""
        amount = 50*int(part[1:]) if part.startswith("s") else 1000*int(part) if part else int(size)
        fraction = amount / int(size)
    else:
        stem = re.sub(r"_\d+$", "", form)
        rows = FORMS[stem]
        fraction = int(form[len(stem)+1:]) / VESSELS.get(stem, 5) if form != stem else 1
        form = stem
    image = Image.new("RGBA", (16, 16))
    pen = ImageDraw.Draw(image)
    handle = form in ("ceramic_mug", "beer_mug")
    x = 6 if handle else 8
    if handle:
        pen.rounded_rectangle((9, 17-len(rows), 15, 11), radius=2, outline="#426785", width=2)
        pen.line((11, 17-len(rows), 13, 17-len(rows)), fill="#d2fcfc")
    edge = "#5b3544" if form == "ceramic_mug" else "#315476"
    bottom = next((i-1 for i,r in enumerate(rows) if r == 1), len(rows)-2)
    top = 1 if fraction == 1 else max(2, bottom-round((bottom-1)*fraction))
    for i, radius in enumerate(rows):
        y = 15-len(rows)+i
        left, right = x-radius, x+radius-1
        pen.line((left,y,right,y), fill=edge)
        if radius == 1:
            pen.point((left,y), fill="#a5dfea")
            continue
        if i in (0,len(rows)-1):
            pen.line((left+1,y,right-2,y),fill="#d2f5ff")
            continue
        filled = drink and top <= i <= bottom
        for u in range(left+1, right):
            if filled:
                tone = 52 if i == top else -54 if u >= right-2 else 21 if u == left+2 else -12
                color = shade(COLORS[drink], tone)
            else:
                color = (125,196,226,105) if u < right-1 else (108,162,210,210)
            pen.point((u,y), fill=color)
        if i in (1,2,4,5,6):
            pen.point((left+1,y),fill=(234,255,255,238))
    return image


def tile(name):
    img = Image.new("RGBA", (16,16))
    for y in range(16):
        for x in range(16):
            band = (y + (x//4 + y//5) % 2) % 4
            tone = (-22,-6,9,20)[band] + ((x*13+y*7)%7-3)*2
            if (x+y*5) % 19 == 0:
                tone += 31
            img.putpixel((x,y),shade(COLORS[name],tone))
    return img


def effect(name):
    image = Image.new("RGBA",(18,18))
    pen = ImageDraw.Draw(image)
    level = ("tipsy","intoxication","intoxication_ii","severe","poisoning","hangover").index(name)
    color = ("f5d477","f5a642","f26430","d12d5f","83c049","8661c1")[level]
    pen.polygon([(9,0),(16,5),(16,13),(9,17),(1,13),(1,5)],fill="#28243c",outline=shade(color,0))
    pen.line([(4,8),(7,5),(10,8),(13,5)],fill=shade(color,50),width=2)
    for i in range(level+1):
        pen.line((8-level+2*i,11,8-level+2*i,13),fill=shade(color,0))
    return image


def resources():
    textures = {}
    for key, img in drinks_farm.resources().items():
        if isinstance(img, Image.Image):
            textures[key.split("/textures/")[1]] = img
    for name in COLORS:
        for folder in ("", "gui/sprites/"):
            textures[f"{folder}block/fluid/{name}_still.png"] = tile(name)
    for file in (BASE / "models/item").glob("*.json"):
        for ref in json.loads(file.read_text(encoding="utf-8"))["textures"].values():
            if not ref.startswith("kubache_drinks:item/"):
                continue
            key = ref.split(":")[1]+".png"
            if key not in textures:
                textures[key] = vessel(Path(key).stem)
    for name in ("tipsy","intoxication","intoxication_ii","severe","poisoning","hangover"):
        textures[f"mob_effect/{name}.png"] = effect(name)
    return textures


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    for_check = parser.parse_args().check
    images = resources()
    for key, img in images.items():
        path = BASE / "textures" / key
        if for_check:
            with Image.open(path) as old:
                if old.size != img.size or old.convert("RGBA").tobytes() != img.convert("RGBA").tobytes():
                    raise SystemExit(f"Out of date: {key}")
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            img.save(path)
    print(f"{len(images)} textures")
