"""Generate empty transport bottles and reversible Create spout/drain steps.

Run python tools/drinks_bottle_recipes.py to update the overlay, or pass
--check to compare the recipes without writing.
"""
import argparse
import json

if __package__:
    from .drinks_recipes import DRINKS, NS, RECIPES, liquid
else:
    from drinks_recipes import DRINKS, NS, RECIPES, liquid

SIP = 50


def bottle_id(drink, capacity, amount):
    """Unqualified ID. Preserve the existing carboy's one and two litre save IDs."""
    assert 0 <= amount <= capacity and amount % SIP == 0
    if not amount:
        return f"bottle_{capacity}"
    full = f"{drink}_bottle_{capacity}"
    if amount == capacity:
        return full
    if amount % 1000 == 0:
        return f"{full}_{amount // 1000}"
    return f"{full}_s{amount // SIP}"


# A wooden button is the stopper. The large carboy is three sealed litre
# bottles bound with copper sheets, using empty bottles only.
MATERIALS = {
    "S": "#minecraft:wooden_buttons",
    "B": "minecraft:glass_bottle",
    "P": "minecraft:glass_pane",
    "G": "minecraft:glass",
    "L": NS + "bottle_1000",
    "C": "create:copper_sheet",
}
PATTERNS = {
    250: ["S", "B"],
    500: [" S ", "PBP"],
    750: [" S ", "PBP", " G "],
    1000: [" S ", "GBG", " G "],
    3000: [" L ", "CLC", " L "],
}


def recipes():
    result = {}
    for capacity, pattern in PATTERNS.items():
        bottle = f"bottle_{capacity}"
        result[f"crafting/{bottle}"] = {
            "type": "minecraft:crafting_shaped",
            "category": "misc",
            "pattern": pattern,
            "key": {k: v for k, v in MATERIALS.items() if k in "".join(pattern)},
            "result": {"id": NS + bottle, "count": 1},
        }
        for drink in DRINKS:
            # Both machines transfer at most a bucket. Even after a sip, a
            # bottle can be drained to empty or topped up with the same drink.
            for amount in range(0, capacity + 1, SIP):
                current = bottle_id(drink, capacity, amount)
                if amount < capacity:
                    take = min(1000, capacity - amount)
                    filled = bottle_id(drink, capacity, amount + take)
                    # Preserve the recipe IDs used by the factory's original route.
                    name = filled if amount % 1000 == 0 else f"top_up_{current}"
                    result[f"filling/bottles/{name}"] = {
                        "type": "create:filling",
                        "ingredients": [NS + current, liquid(NS + drink, take)],
                        "results": [{"id": NS + filled}],
                    }
                if amount:
                    give = min(amount, 1000)
                    left = bottle_id(drink, capacity, amount - give)
                    result[f"emptying/bottles/{current}"] = {
                        "type": "create:emptying",
                        "ingredients": [NS + current],
                        "results": [{"id": NS + left}, {"amount": give, "id": NS + drink}],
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
