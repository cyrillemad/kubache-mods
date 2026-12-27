"""Build the three Kubache field crops, wild patches and seed trades. Requires Pillow."""
import argparse
import json
from pathlib import Path

from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[1] / "game/create-builtin"
NS = "kubache_drinks:"
ASSETS = "assets/kubache_drinks/"
DATA = "data/kubache_drinks/"
CROPS = {
    "barley": ("barley", ["plains", "sunflower_plains", "meadow"]),
    "hops": ("hops", ["forest", "birch_forest", "flower_forest"]),
    "grape": ("grapes", ["meadow", "windswept_hills", "cherry_grove"]),
}
PALETTES = {
    "barley": ("#8c4a24", "#c48433", "#e7ae4c", "#ffe191"),
    "hops": ("#456023", "#799f2a", "#b6cc4b", "#e6ed90"),
    "grape": ("#3b214e", "#63357f", "#9758b1", "#dea7db"),
}


def seed_icon(key):
    image = Image.new("RGBA", (16, 16))
    pen = ImageDraw.Draw(image)
    palette = PALETTES[key]
    for x, y, side in [(5, 6, 1), (10, 4, -1), (4, 12, -1), (11, 11, 1), (8, 8, 1)]:
        for i, row in enumerate((" 10", "132", "120", "00 ")):
            for j, value in enumerate(row):
                if value.isdigit():
                    pen.point((x + side * (j - 1), y + i - 2), palette[int(value)])
    return image


def plant(key, age, wild=False):
    """Small shoots, visible buds, then ripe ears, cones or grape clusters."""
    image = Image.new("RGBA", (16, 16))
    pen = ImageDraw.Draw(image)
    green = {
        "barley": ("#465523", "#738437", "#aeba50", "#d9d96c"),
        "hops": ("#27482d", "#48823d", "#75ad49", "#b0d472"),
        "grape": ("#204336", "#34704b", "#5a9c5e", "#91c665"),
    }[key]
    leaves = PALETTES[key] if key == "barley" and age == 7 else green
    if wild:
        for x in range(0, 16, 2):
            pen.line((x, 15, max(0, x - 1), 12 - x % 5), green[1])
    for n, x in enumerate((3, 12, 8)):
        side = -1 if n == 0 else 1
        top = max(1, 13 - age * 2 + (n != 2) * (n + 1) + int(wild))
        base = x - side * (1 if age < 3 else 2)
        pen.line((base, 15, x, top), leaves[1])
        for i, y in enumerate(range(14, top + 1, -3)):
            dx = side if i % 2 == 0 else -side
            mid = round(x + (base - x) * (y - top) / (15 - top))
            width = min(3, age + 1)
            pen.line((mid, y, mid + width * dx, y - 2), leaves[2])
            if key != "barley" and age >= 2:
                pen.line((mid + dx, y, mid + width * dx, y - 1), leaves[0])
                pen.point((mid + dx * 2, y - 2), leaves[3])
        if age < 4:
            continue
        colors = PALETTES[key] if age == 7 else green
        if key == "barley":
            for j in range(2 + age - 4):
                pen.point((x + (-1 if j % 2 else 1), top + j), colors[3 if j % 2 else 2])
                pen.point((x, top + j), colors[2])
            pen.point((x, top - 1), colors[3])
        elif age >= 5:
            y = top + 1
            shape = (" 21 ", "1321", "1210", " 21 ", " 0  ") if key == "hops" else (
                "12121", "23232", "01210", " 231 ", " 120 ", "  0  ")
            for j, row in enumerate(shape[:2 + 2 * (age - 5)]):
                for i, v in enumerate(row):
                    if v.isdigit():
                        pen.point((x + i - 2, y + j), colors[int(v)])
    return image


def loot(seed, crop=None, product=None):
    pools = [{"rolls": 1, "entries": [{"type": "minecraft:item", "name": seed}]}]
    if crop:
        # One seed is always reserved for a replant. Ripe crops also allow farm expansion.
        for item in (product, seed):
            pools.append({
                "condition": {"type": "minecraft:match_block", "blocks": crop, "state": {"age": "7"}},
                "entries": [{"type": "minecraft:item", "name": item}], "rolls": 1,
            })
    return {"type": "minecraft:block", "modifier": {"type": "minecraft:explosion_decay"}, "pools": pools}


def patch(name):
    offset = {"type": "minecraft:trapezoid", "min": -4, "max": 4, "plateau": 0}
    return {"feature": NS + name, "placement": [
        {"type": "minecraft:rarity_filter", "chance": 18},
        {"type": "minecraft:in_square"},
        {"type": "minecraft:count", "count": 6},
        {"type": "minecraft:offset", "x": offset, "y": 0, "z": offset},
        {"type": "minecraft:heightmap", "heightmap": "WORLD_SURFACE_WG"},
        {"type": "minecraft:biome"},
        {"type": "minecraft:block_predicate_filter", "predicate": {
            "type": "minecraft:all_of", "predicates": [
                {"type": "minecraft:matching_block_tag", "tag": "minecraft:air"},
                {"type": "minecraft:matching_blocks", "blocks": "minecraft:grass_block", "offset": [0, -1, 0]},
            ],
        }},
    ]}


def resources():
    files = {}
    seeds, crops = [], []
    for level, (key, (product, biomes)) in enumerate(CROPS.items(), 1):
        seed, crop, wild = key + "_seeds", key + "_crop", "wild_" + key
        seeds.append(NS + seed)
        crops.append(NS + crop)
        files[DATA + f"sunrise/item/{seed}.json"] = {
            "template": "minecraft:wheat_seeds", "block": NS + crop,
        }
        files[ASSETS + f"items/{seed}.json"] = {
            "model": {"type": "minecraft:model", "model": NS + "item/" + seed},
        }
        files[ASSETS + f"models/item/{seed}.json"] = {
            "parent": "minecraft:item/generated", "textures": {"layer0": NS + "item/" + seed},
        }
        files[ASSETS + f"textures/item/{seed}.png"] = seed_icon(key)
        for block, template in [(crop, "wheat"), (wild, "dandelion")]:
            files[DATA + f"sunrise/block/{block}.json"] = {
                "template": "minecraft:" + template, "item": False, "block_item": NS + seed,
            }
            variants = {}
            for age in range(8) if block == crop else [7]:
                model = f"{crop}_{age}" if block == crop else wild
                part = "crop" if block == crop else "cross"
                resource = NS + "block/" + model
                variants[f"age={age}" if block == crop else ""] = {"model": resource}
                files[ASSETS + f"models/block/{model}.json"] = {
                    "parent": "minecraft:block/" + part, "textures": {part: resource},
                }
                files[ASSETS + f"textures/block/{model}.png"] = plant(key, age, block == wild)
            files[ASSETS + f"blockstates/{block}.json"] = {"variants": variants}
        files[DATA + f"loot_table/blocks/{wild}.json"] = loot(NS + seed)
        files[DATA + f"loot_table/blocks/{crop}.json"] = loot(NS + seed, NS + crop, NS + product)
        files[DATA + f"worldgen/feature/{wild}.json"] = {
            "type": "minecraft:simple_block", "to_place": {"id": NS + wild},
        }
        files[DATA + f"worldgen/placed_feature/{wild}.json"] = patch(wild)
        files[DATA + f"neoforge/biome_modifier/{wild}.json"] = {
            "type": "neoforge:add_features", "step": "vegetal_decoration",
            "features": NS + wild, "biomes": ["minecraft:" + b for b in biomes],
        }
        files[DATA + f"villager_trade/farmer/{seed}.json"] = {
            "wants": {"id": "minecraft:emerald"}, "gives": {"id": NS + seed, "count": 4},
            "max_uses": 8, "reputation_discount": 0.05, "xp": (1, 5, 10)[level - 1],
        }
        files[f"data/minecraft/tags/villager_trade/farmer/level_{level}.json"] = {
            "values": [NS + "farmer/" + seed],
        }
    # The built-in namespace overlay supplies one merged file for each vanilla tag.
    crops.extend("farmersdelight:" + n for n in ("cabbages", "onions", "tomatoes", "rice", "tomatoes_on_rope"))
    seeds.extend("farmersdelight:" + n for n in ("cabbage_seeds", "onion", "tomato_seeds"))
    files["data/minecraft/tags/block/crops.json"] = {"values": crops}
    files["data/minecraft/tags/item/villager_plantable_seeds.json"] = {"values": seeds}
    files[DATA + "recipe/crafting/grape_seeds.json"] = {
        "type": "minecraft:crafting_shapeless", "ingredients": [NS + "grapes"],
        "result": {"id": NS + "grape_seeds", "count": 2},
    }
    return files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    for name, value in resources().items():
        path = ROOT / name
        if isinstance(value, Image.Image):
            if path.exists():
                with Image.open(path) as old:
                    if old.size == value.size and old.convert("RGBA").tobytes() == value.tobytes():
                        continue
        elif path.exists() and json.loads(path.read_text(encoding="utf-8")) == value:
            continue
        if args.check:
            raise SystemExit(f"Outdated farm resource: {name}")
        path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(value, Image.Image):
            value.save(path)
        else:
            path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8", newline="\n")


if __name__ == "__main__":
    main()
