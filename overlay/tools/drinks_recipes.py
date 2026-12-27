"""Generate fruit, syrup, brewing and drink recipes and the shared 250 mB glass.

Run python tools/drinks_recipes.py to update the checked-in recipes, or pass
--check to check for drift. The gas supply, water treatment, cylinder and
crafting recipes are maintained separately.
"""
import argparse
import json
from pathlib import Path


RECIPES = Path(__file__).resolve().parents[1] / "game/create-builtin/data/kubache_drinks/recipe"
NS = "kubache_drinks:"
DRINKS = (
    "sparkling_water", "boiled_water", "apple_juice", "carrot_juice", "melon_juice",
    "berry_mors", "pink_soda", "cola", "apple_lemonade", "berry_milkshake",
    "grape_juice", "beer", "cider", "wine", "mead", "sparkling_wine", "hot_chocolate",
)


def liquid(name, amount):
    return {"type": "neoforge:single", "amount": amount, "fluid": name}


def recipes():
    result = {}

    def add(machine, name, ingredients, outputs, *, heated=False, processing_time=None):
        key = f"{machine}/{name}"
        if key in result:
            raise ValueError(f"Duplicate recipe {key}")
        recipe = {"type": f"create:{machine}", "ingredients": ingredients}
        if heated:
            recipe["heat_requirement"] = "heated"
        if processing_time is not None:
            recipe["processing_time"] = processing_time
        recipe["results"] = outputs
        result[key] = recipe

    def mix(drink, inputs, *, heated=False, volume=1000):
        add("mixing", drink, inputs, [{"amount": volume, "id": NS + drink}], heated=heated)

    for fruit, item in (("apple", "minecraft:apple"), ("grape", NS + "grapes")):
        pulp = fruit + "_pulp"
        add("mixing", pulp, [item] * 2, [{"id": NS + pulp}])
        add("compacting", fruit + "_juice", [NS + pulp],
            [{"id": NS + fruit + "_pomace"}, {"amount": 500, "id": NS + fruit + "_juice"}])
    for fruit, item in (("carrot", "minecraft:carrot"), ("melon", "minecraft:melon_slice")):
        add("compacting", fruit + "_juice", [item] * 2, [{"amount": 500, "id": NS + fruit + "_juice"}])

    sugar = "minecraft:sugar"
    mix("sugar_syrup", [sugar, sugar, liquid("minecraft:water", 250)], heated=True, volume=250)
    syrup = liquid(NS + "sugar_syrup", 250)
    mix("berry_syrup", ["minecraft:sweet_berries"] * 2 + [syrup], heated=True, volume=250)
    mix("cola_base", ["minecraft:cocoa_beans", syrup], heated=True, volume=250)

    berries = liquid(NS + "berry_syrup", 250)
    sparkling = NS + "sparkling_water"
    mix("berry_mors", [liquid(NS + "boiled_water", 750), berries])
    mix("pink_soda", [liquid(sparkling, 750), berries])
    mix("berry_milkshake", [liquid("minecraft:milk", 750), berries])
    mix("cola", [liquid(sparkling, 750), liquid(NS + "cola_base", 250)])
    mix("apple_lemonade", [sugar, liquid(sparkling, 500), liquid(NS + "apple_juice", 500)])
    mix("hot_chocolate", [liquid("minecraft:milk", 750), liquid("create:chocolate", 250)], heated=True)

    # A heated mixer also accepts unheated recipes. Use distinct water IDs so
    # a third sugar in a syrup line can never turn the batch into yeast.
    yeast = NS + "brewer_yeast"
    add("mixing", "brewer_yeast", [sugar] * 3 + [liquid(NS + "boiled_water", 250)], [{"id": yeast}])
    add("mixing", "soaked_barley", [NS + "barley", liquid("minecraft:water", 250)],
        [{"id": NS + "soaked_barley"}])
    result["smoking/malt"] = {
        "type": "minecraft:smoking",
        "category": "food",
        "cookingtime": 100,
        "experience": 0.0,
        "ingredient": NS + "soaked_barley",
        "result": {"count": 1, "id": NS + "malt"},
    }
    # Crushing wheels also accept milling recipes.
    add("milling", "crushed_malt", [NS + "malt"], [{"id": NS + "crushed_malt"}], processing_time=100)
    add("mixing", "boiled_hops", [NS + "hops", liquid("minecraft:water", 250)],
        [{"id": NS + "boiled_hops"}], heated=True)
    mix("beer_wort", [NS + "crushed_malt", NS + "boiled_hops", liquid("minecraft:water", 1000)],
        heated=True)

    for drink, base in (
        ("beer", [liquid(NS + "beer_wort", 1000)]),
        ("cider", [liquid(NS + "apple_juice", 1000)]),
        ("wine", [liquid(NS + "grape_juice", 1000)]),
        ("mead", [liquid("minecraft:water", 750), liquid("create:honey", 250)]),
    ):
        # The first fluid is the one selected by the basin filter. The second
        # outlet can supply the carbonation press on the same line.
        add("mixing", drink, [yeast, *base], [
            {"amount": 1000, "id": NS + drink},
            {"amount": 100, "id": NS + "carbon_dioxide"},
        ], processing_time=400)
    add("compacting", "sparkling_wine", [liquid(NS + "wine", 1000), liquid(NS + "carbon_dioxide", 50)],
        [{"amount": 1000, "id": NS + "sparkling_wine"}])

    for drink in DRINKS:
        glass = f"{drink}_glass"
        cup = NS + "glass_cup"
        for sips in range(1, 6):
            name = glass if sips == 5 else f"{glass}_{sips}"
            # The full glass has a recipe starting with an empty cup. All
            # partial glasses may be topped up with their own drink only.
            source = cup if sips == 5 else NS + name
            needed = 250 if sips == 5 else 250 - 50 * sips
            add("filling", name, [source, liquid(NS + drink, needed)], [{"id": NS + glass}])
            add("emptying", name, [NS + name], [{"id": cup}, {"amount": 50 * sips, "id": NS + drink}])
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
