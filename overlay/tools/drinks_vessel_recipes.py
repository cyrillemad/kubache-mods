"""Generate the seven additional reusable vessel recipes.

Run python tools/drinks_vessel_recipes.py to update the overlay, or pass
--check to verify the generated files without writing. The original 250 mB
glass is maintained by drinks_recipes.py.
"""
import argparse
import json

from drinks_recipes import DRINKS, NS, RECIPES, liquid


# Number of 50 mB sips. A full serving has no numeric suffix.
VESSELS = {
    "cup_coupe": 2,
    "wine_goblet": 3,
    "wide_cup": 4,
    "ceramic_mug": 6,
    "tulip_glass": 7,
    "wheat_glass": 8,
    "beer_mug": 10,
}
MATERIALS = {"P": "minecraft:glass_pane", "G": "minecraft:glass", "B": "minecraft:brick"}
PATTERNS = {
    "cup_coupe": ["P P", " G "],
    "wine_goblet": ["P P", " P ", " G "],
    "wide_cup": ["B B", "BBB"],
    "ceramic_mug": ["BB ", "B B", "BB "],
    "tulip_glass": ["P P", "G G", " P "],
    "wheat_glass": ["G G", "P P", " G "],
    "beer_mug": ["GG ", "G P", "GG "],
}


def recipes():
    result = {}
    for vessel, capacity in VESSELS.items():
        empty = NS + vessel
        pattern = PATTERNS[vessel]
        result[f"crafting/{vessel}"] = {
            "type": "minecraft:crafting_shaped",
            "category": "misc",
            "pattern": pattern,
            "key": {k: v for k, v in MATERIALS.items() if k in "".join(pattern)},
            "result": {"id": empty, "count": 1},
        }
        for drink in DRINKS:
            full = f"{drink}_{vessel}"
            for sips in range(1, capacity + 1):
                # Each drain returns the empty vessel. The spout fills it from
                # empty or tops up a partial serving of exactly the same drink.
                item = full if sips == capacity else f"{full}_{sips}"
                source = empty if sips == capacity else NS + item
                missing = capacity if sips == capacity else capacity - sips
                result[f"filling/{vessel}/{item}"] = {
                    "type": "create:filling",
                    "ingredients": [source, liquid(NS + drink, 50 * missing)],
                    "results": [{"id": NS + full}],
                }
                result[f"emptying/{vessel}/{item}"] = {
                    "type": "create:emptying",
                    "ingredients": [NS + item],
                    "results": [{"id": empty}, {"amount": 50 * sips, "id": NS + drink}],
                }
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="report stale files without writing")
    args = parser.parse_args()
    expected = recipes()
    changed = 0
    for name, recipe in expected.items():
        path = RECIPES / f"{name}.json"
        content = json.dumps(recipe, indent=2) + "\n"
        if path.exists() and path.read_text(encoding="utf-8") == content:
            continue
        changed += 1
        if args.check:
            print(f"Missing or outdated: {name}")
        else:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8", newline="\n")
    print(f"{len(expected)} recipes, {changed} {'outdated' if args.check else 'updated'}")
    return int(args.check and changed > 0)


if __name__ == "__main__":
    raise SystemExit(main())
