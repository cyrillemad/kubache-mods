"""Generate the native Farmer's Delight overlay. Models live in the pinned asset jar.

Run python tools/farmers_delight.py to refresh it, or use --check to detect drift.
"""
import argparse
import json
from pathlib import Path

if __package__:
    from .drinks_farm import patch
    from . import fd_cutting, fd_feasts, fd_kitchen, fd_nutrition, fd_soil
else:
    from drinks_farm import patch
    import fd_cutting, fd_feasts, fd_kitchen, fd_nutrition, fd_soil

PACK = Path(__file__).resolve().parents[1] / "game/create-builtin"
NS = "farmersdelight:"
DATA = "data/farmersdelight/"
ASSETS = "assets/farmersdelight/"
# Planting item, mature produce, wild habitats. All eight ages use the existing
# farm scheduler. Model selection does not decide when a plant can be harvested.
FIELDS = {
    "cabbages": ("cabbage_seeds", "cabbage", ["beach", "stony_shore", "meadow"]),
    "onions": ("onion", "onion", ["plains", "sunflower_plains", "flower_forest"]),
    "tomatoes": ("tomato_seeds", "tomato", ["savanna", "savanna_plateau", "windswept_savanna"]),
    "rice": ("rice", "rice_panicle", ["swamp", "mangrove_swamp", "jungle"]),
}
# Hunger points and saturation modifier from Farmer's Delight FoodValues.
# Sunrise consumes the absolute saturation value.
FOOD = {
    **{dish: (14, .75) for dish in fd_feasts.PLATES},
    "kelp_roll": (12, .5), "kelp_roll_slice": (6, .5),
    "pumpkin_slice": (1, .3),
    "cabbage": (2, .4), "tomato": (1, .3), "onion": (2, .4), "cabbage_leaf": (1, .4),
    "fried_egg": (4, .4), "raw_pasta": (2, .3), "minced_beef": (2, .3), "beef_patty": (4, .8),
    "mixed_salad": (6, .6), "fruit_salad": (6, .6), "egg_sandwich": (8, .8),
    "chicken_sandwich": (10, .8), "hamburger": (11, .8), "salmon_roll": (7, .6),
    "cod_roll": (7, .6), "cabbage_rolls": (5, .5), "dumplings": (8, .8),
    "cooked_rice": (6, .4), "beef_stew": (12, .8), "vegetable_soup": (12, .8),
    "fish_stew": (12, .8), "onion_soup": (12, .8), "chicken_soup": (12, .8),
    "fried_rice": (12, .8), "pumpkin_soup": (14, .75), "baked_cod_stew": (14, .75),
    "noodle_soup": (14, .75), "ratatouille": (10, .6), "mushroom_rice": (12, .8),
    "vegetable_noodles": (14, .75), "grilled_salmon": (14, .75),
    "pasta_with_meatballs": (12, .8), "pasta_with_mutton_chop": (12, .8),
}
# Short names here are resolved against our own declared items, then Minecraft.
CRAFT = {
    **fd_feasts.CRAFT,
    "tomato_seeds": (1, "tomato"),
    "raw_pasta": (2, "wheat egg"),
    "rice": (1, "rice_panicle"),
    "rope": (1, "straw straw straw"),
    "trellised_tomato_seeds": (1, "tomato_seeds rope"),
    "mixed_salad": (1, "cabbage_leaf tomato beetroot bowl"),
    "fruit_salad": (1, "apple melon_slice sweet_berries kubache_drinks:grapes bowl"),
    "egg_sandwich": (1, "bread fried_egg fried_egg"),
    "chicken_sandwich": (1, "bread cooked_chicken cabbage_leaf carrot"),
    "hamburger": (1, "bread beef_patty cabbage_leaf tomato onion"),
}
# Bowl is an actual input. No virtual inventory or free containers.
COOK = {
    **fd_feasts.COOK,
    "cooked_rice": "rice bowl",
    "fried_rice": "rice egg carrot onion bowl",
    "mushroom_rice": "rice brown_mushroom red_mushroom onion bowl",
    "salmon_roll": "rice salmon dried_kelp",
    "cod_roll": "rice cod dried_kelp",
    "vegetable_soup": "carrot potato beetroot cabbage_leaf bowl",
    "onion_soup": "onion onion bread bowl",
    "fish_stew": "cod tomato onion bowl",
    "chicken_soup": "chicken carrot cabbage_leaf onion bowl",
    "beef_stew": "beef carrot potato bowl",
    "pumpkin_soup": "pumpkin potato onion bowl",
    "baked_cod_stew": "cooked_cod potato egg tomato bowl",
    "noodle_soup": "raw_pasta egg carrot chicken bowl",
    "ratatouille": "tomato onion beetroot potato bowl",
    "vegetable_noodles": "raw_pasta carrot cabbage_leaf brown_mushroom bowl",
    "grilled_salmon": "cooked_salmon sweet_berries cabbage rice bowl",
    "pasta_with_meatballs": "raw_pasta tomato minced_beef bowl",
    "pasta_with_mutton_chop": "raw_pasta tomato cooked_mutton bowl",
    "cabbage_rolls": "cabbage_leaf minced_beef",
    "dumplings": "wheat cabbage_leaf onion porkchop",
}
BOWLS = set(fd_feasts.PLATES) | {"mixed_salad", "fruit_salad"} | {n for n, items in COOK.items() if "bowl" in items.split()}
PLANTS = {seed: name for name, (seed, _, _) in FIELDS.items()}
PLANTS["trellised_tomato_seeds"] = "tomatoes_on_rope"
ITEMS = set(FOOD) | set(PLANTS) | {"rice_panicle", "straw", "rope"}


def ingredients(names):
    return [i if ":" in i else (NS if i in ITEMS else "minecraft:") + i for i in names.split()]


def definition(name):
    template = "stick"
    if name in PLANTS:
        template = "lily_pad" if name == "rice" else "wheat_seeds"
    item = {"template": "minecraft:" + template, "max_stack_size": 16 if name in BOWLS else 64}
    if name in PLANTS:
        item["block"] = NS + PLANTS[name]
    parts = {"!minecraft:cooking_fuel": {}} if template == "stick" else {}
    if name in FOOD:
        hunger, modifier = FOOD[name]
        parts["minecraft:food"] = {"nutrition": hunger, "saturation": round(2 * hunger * modifier, 2)}
        parts["minecraft:consumable"] = {"animation": "eat"}
    fd_nutrition.apply(name, parts)
    if name in BOWLS:
        parts["minecraft:use_remainder"] = {"id": "minecraft:bowl", "count": 1}
    if parts:
        item["components"] = parts
    return item


def harvest(name, always, ripe=()):
    pools = []
    for i, drop in enumerate([*always, *ripe]):
        pool = {"rolls": 1, "entries": [{"type": "minecraft:item", "name": NS + drop}]}
        if i >= len(always):
            pool["condition"] = {"type": "minecraft:match_block", "blocks": NS + name, "state": {"age": "7"}}
        pools.append(pool)
    return {"type": "minecraft:block", "modifier": {"type": "minecraft:explosion_decay"}, "pools": pools}


def crop_model(name, age):
    if name == "onions":
        return "onions_stage" + "00112223"[age]
    if name == "rice":
        return f"rice_stage{age}" if age < 4 else f"rice_panicles_stage{age - 4}"
    if name == "tomatoes":
        return f"budding_tomatoes_stage{age}" if age < 4 else f"tomatoes_stage{age - 4}"
    if name == "tomatoes_on_rope":
        return f"tomatoes_on_rope_stage{age // 2}"
    return f"{name}_stage{age}"

def resources():
    files = {}
    for item in sorted(ITEMS):
        files[DATA + f"sunrise/item/{item}.json"] = definition(item)
        icon = "tomato_seeds" if item == "trellised_tomato_seeds" else item
        files[ASSETS + f"items/{item}.json"] = {
            "model": {"type": "minecraft:model", "model": NS + "item/" + icon},
        }
    for locale, title in [("en_us", "Tomato Seeds on Rope"), ("ru_ru", "Семена томата с верёвкой")]:
        files[ASSETS + f"lang/{locale}.json"] = {
            "item.farmersdelight.trellised_tomato_seeds": title,
            **fd_feasts.labels(locale), **fd_kitchen.labels(locale), **fd_nutrition.labels(locale),
        }
    for seed, field in PLANTS.items():
        files[DATA + f"sunrise/block/{field}.json"] = {
            "template": "minecraft:wheat", "item": False, "block_item": NS + seed,
        }
        files[ASSETS + f"blockstates/{field}.json"] = {"variants": {
            f"age={age}": {"model": NS + "block/" + crop_model(field, age)} for age in range(8)
        }}
        if field == "tomatoes_on_rope":
            ripe = ["tomato", "tomato"]
        else:
            _, product, biomes = FIELDS[field]
            ripe = [product, product if field == "rice" else seed]
            wild = "wild_" + field
            files[DATA + f"sunrise/block/{wild}.json"] = {
                "template": "minecraft:dandelion", "item": True,
            }
            model = "wild_rice_top" if field == "rice" else wild
            files[ASSETS + f"blockstates/{wild}.json"] = {"variants": {"": {"model": NS + "block/" + model}}}
            loot = harvest(wild, [seed])
            entries = loot["pools"][0]["entries"]
            entries[0] = {"type": "minecraft:alternatives", "children": [
                {"type": "minecraft:item", "name": NS + wild,
                 "condition": {"type": "minecraft:match_tool", "predicate": {"items": "minecraft:shears"}}},
                entries[0],
            ]}
            files[DATA + f"loot_table/blocks/{wild}.json"] = loot
            files[DATA + f"worldgen/feature/{wild}.json"] = {
                "type": "minecraft:simple_block", "to_place": {"id": NS + wild},
            }
            placement = patch(wild)
            placement["feature"] = NS + wild
            if field == "cabbages":
                placement["placement"][-1]["predicate"]["predicates"][1]["blocks"] = [
                    "minecraft:grass_block", "minecraft:sand", "minecraft:gravel",
                ]
            files[DATA + f"worldgen/placed_feature/{wild}.json"] = placement
            files[DATA + f"neoforge/biome_modifier/{wild}.json"] = {
                "type": "neoforge:add_features", "step": "vegetal_decoration",
                "features": NS + wild, "biomes": ["minecraft:" + b for b in biomes],
            }
        files[DATA + f"loot_table/blocks/{field}.json"] = harvest(field, [seed], ripe)
    for name, (count, items) in CRAFT.items():
        files[DATA + f"recipe/crafting/{name}.json"] = {
            "type": "minecraft:crafting_shapeless", "category": "misc",
            "ingredients": ingredients(items), "result": {"id": NS + name, "count": count},
        }
    for name, raw in [("fried_egg", "minecraft:egg"), ("beef_patty", NS + "minced_beef")]:
        for machine, ticks in [("smelting", 200), ("smoking", 100), ("campfire_cooking", 600)]:
            files[DATA + f"recipe/{machine}/{name}.json"] = {
                "type": "minecraft:" + machine, "category": "food", "ingredient": raw,
                "result": {"id": NS + name, "count": 1}, "cookingtime": ticks, "experience": 0.35,
            }
    files[DATA + "recipe/milling/rice_panicle.json"] = {
        "type": "create:milling", "ingredients": [NS + "rice_panicle"],
        "results": [{"id": NS + "rice"}, {"id": NS + "straw"}], "processing_time": 100,
    }
    for name, raw in COOK.items():
        result = {"id": NS + name}
        if name == "dumplings":
            result["count"] = 2
        files[DATA + f"recipe/mixing/{name}.json"] = {
            "type": "create:mixing", "heat_requirement": "heated", "ingredients": ingredients(raw),
            "results": [result], "processing_time": {"cooked_rice": 100, "stuffed_pumpkin_block": 400}.get(name, 200),
        }
    meals = {n: files[DATA + f"recipe/mixing/{n}.json"] for n in COOK}
    for additions in (fd_cutting.resources(), fd_kitchen.resources(meals, fd_cutting.CUTS),
                      fd_nutrition.resources(), fd_soil.resources(), fd_feasts.resources()):
        overlap = files.keys() & additions.keys()
        if overlap:
            raise ValueError(f"Duplicate resources {overlap}")
        files.update(additions)
    return files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    files = resources()
    for name, value in files.items():
        path = PACK / name
        text = json.dumps(value, indent=2, ensure_ascii=False) + "\n"
        if path.exists() and path.read_text(encoding="utf-8") == text:
            continue
        if args.check:
            raise SystemExit(f"Outdated Farmer's Delight resource: {name}")
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8", newline="\n")
    count = sum(path.startswith(ASSETS + "items/") for path in files)
    print(f"{len(files)} resources, {count} items, {len(COOK)} heated recipes")


if __name__ == "__main__":
    main()
