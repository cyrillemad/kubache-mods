"""Crafting, filling, draining and drinking contracts for reusable drinkware."""
import json
from collections import defaultdict

import pytest

from drinks_recipes import DRINKS, NS, RECIPES
from drinks_vessel_recipes import VESSELS, recipes


CAPACITY_MB = {
    "cup_coupe": 100, "wine_goblet": 150, "wide_cup": 200, "ceramic_mug": 300,
    "tulip_glass": 350, "wheat_glass": 400, "beer_mug": 500,
}


@pytest.fixture(scope="module")
def book():
    return recipes()


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def test_all_seven_capacities(book):
    assert {v: n * 50 for v, n in VESSELS.items()} == CAPACITY_MB
    assert len(book) == len(VESSELS) + 2 * len(DRINKS) * sum(VESSELS.values())


def test_each_volume_is_localized_item_lore_and_never_part_of_the_name():
    items = RECIPES.parent / "sunrise/item"
    langs = RECIPES.parents[2] / "assets/kubache_drinks/lang"
    translations = [read(langs / f"{locale}.json") for locale in ("en_us", "ru_ru")]
    for lang, unit in zip(translations, ("mB", "мБ")):
        template = lang["kubache.drinks.volume"]
        assert "%1$s" in template and "%2$s" in template and unit in template

    def check(item, amount, capacity):
        data = read(items / f"{item}.json")
        line, = data["components"]["minecraft:lore"]
        assert line["translate"] == "kubache.drinks.volume" and line["italic"] is False
        current, maximum = line["with"]
        assert (current["text"], maximum["text"]) == (str(amount), str(capacity)), item
        assert current["color"] != maximum["color"]
        names = [lang["item.kubache_drinks." + item] for lang in translations]
        assert all("mB" not in name and "мБ" not in name for name in names), item
        return names

    bottles = {f"bottle_{size}": size for size in (250, 500, 750, 1000, 3000)}
    for empty, size in {**CAPACITY_MB, "glass_cup": 250, **bottles}.items():
        check(empty, 0, size)
        suffix = "glass" if empty == "glass_cup" else empty
        for drink in DRINKS:
            full = f"{drink}_{suffix}"
            names = check(full, size, size)
            for amount in range(50, size, 50):
                level = str(amount // 50)
                if empty in bottles:
                    level = f"s{level}" if amount % 1000 else str(amount // 1000)
                assert check(f"{full}_{level}", amount, size) == names


@pytest.mark.parametrize("vessel,capacity", CAPACITY_MB.items())
def test_fill_top_up_and_drain_conserve_the_exact_volume(book, vessel, capacity):
    for drink in DRINKS:
        full = f"{drink}_{vessel}"
        for amount in range(50, capacity + 1, 50):
            item = full if amount == capacity else f"{full}_{amount // 50}"
            drain = book[f"emptying/{vessel}/{item}"]
            assert drain["type"] == "create:emptying"
            assert drain["ingredients"] == [NS + item]
            assert drain["results"] == [{"id": NS + vessel}, {"id": NS + drink, "amount": amount}]

            fill = book[f"filling/{vessel}/{item}"]
            assert fill["type"] == "create:filling"
            source, fluid = fill["ingredients"]
            assert source == NS + (vessel if amount == capacity else item)
            missing = capacity if amount == capacity else capacity - amount
            assert fluid == {"type": "neoforge:single", "fluid": NS + drink, "amount": missing}
            assert fill["results"] == [{"id": NS + full}]


def test_spout_and_drain_keys_are_unambiguous_across_all_drinks(book):
    # Include the original glass and gas cylinders. A spout selects by item
    # AND fluid, whereas an item drain can only select by item.
    offers = defaultdict(set)
    drains = set()
    for machine in ("filling", "emptying"):
        entries = {name: data for name, data in book.items() if name.startswith(machine + "/")}
        for path in (RECIPES / machine).rglob("*.json"):
            name = path.relative_to(RECIPES).with_suffix("").as_posix()
            if name not in entries:
                entries[name] = read(path)
        for name, recipe in entries.items():
            item = recipe["ingredients"][0]
            if machine == "filling":
                fluid = recipe["ingredients"][1]["fluid"]
                assert fluid not in offers[item], name
                offers[item].add(fluid)
            else:
                assert item not in drains, name
                drains.add(item)
    for vessel, capacity in {**VESSELS, "glass_cup": 5}.items():
        empty = NS + vessel
        assert empty not in drains
        assert offers[empty] == {NS + drink for drink in DRINKS}
        suffix = "glass" if vessel == "glass_cup" else vessel
        for drink in DRINKS:
            full = f"{NS}{drink}_{suffix}"
            assert full in drains and full not in offers
            for i in range(1, capacity):
                partial = f"{full}_{i}"
                assert partial in drains
                assert offers[partial] == {NS + drink}


def shape(pattern, key):
    """Minecraft accepts the horizontal mirror of each shaped recipe."""
    grid = tuple(tuple(key[c] if c != " " else "" for c in row) for row in pattern)
    return min(grid, tuple(row[::-1] for row in grid))


def test_crafts_are_distinct_even_mirrored_and_use_survival_materials(book):
    materials = {"G": "minecraft:glass", "P": "minecraft:glass_pane", "B": "minecraft:brick"}
    occupied = {
        shape(pattern, materials): item for item, pattern in {
            "glass_bottle": ["G G", " G "],
            "glass_pane": ["GGG", "GGG"],
            "bricks": ["BB", "BB"],
            "flower_pot": ["B B", " B "],
            "decorated_pot": [" B ", "B B", " B "],
        }.items()
    }
    for path in (RECIPES / "crafting").rglob("*.json"):
        if path.stem in VESSELS:
            continue
        existing = read(path)
        if existing["type"] == "minecraft:crafting_shaped":
            occupied[shape(existing["pattern"], existing["key"])] = path.stem
    for vessel in VESSELS:
        recipe = book[f"crafting/{vessel}"]
        assert recipe["type"] == "minecraft:crafting_shaped"
        assert recipe["result"] == {"id": NS + vessel, "count": 1}
        pattern, key = recipe["pattern"], recipe["key"]
        assert 1 <= len(pattern) <= 3
        assert all(1 <= len(row) == len(pattern[0]) <= 3 and row.strip() for row in pattern)
        assert all("".join(column).strip() for column in zip(*pattern))
        assert set(key) == set("".join(pattern)) - {" "}
        if vessel in {"wide_cup", "ceramic_mug"}:
            assert set(key.values()) == {"minecraft:brick"}
        else:
            assert set(key.values()) <= {"minecraft:glass_pane", "minecraft:glass"}
        signature = shape(pattern, key)
        assert signature not in occupied, (vessel, occupied.get(signature))
        occupied[signature] = vessel


def test_installed_recipes_match_the_generator(book):
    for name, data in book.items():
        assert read(RECIPES / f"{name}.json") == data, name
    for vessel in VESSELS:
        for machine in ("filling", "emptying"):
            folder = RECIPES / machine / vessel
            assert len(list(folder.rglob("*.json"))) == len(DRINKS) * VESSELS[vessel]


@pytest.mark.parametrize("vessel,sips", VESSELS.items())
def test_installed_servings_return_the_original_vessel(vessel, sips):
    items = RECIPES.parent / "sunrise/item"
    assert (items / f"{vessel}.json").is_file()
    for drink in DRINKS:
        full = f"{drink}_{vessel}"
        current = NS + full
        for left in range(sips, 0, -1):
            expected = full if left == sips else f"{full}_{left}"
            assert current == NS + expected
            item = read(items / f"{expected}.json")
            assert item["max_stack_size"] == 1
            components = item["components"]
            action = components["minecraft:consumable"]
            assert action["animation"] == "drink" and action["consume_seconds"] == 0.4
            remainder = components["minecraft:use_remainder"]
            assert remainder["count"] == 1
            current = remainder["id"]
        assert current == NS + vessel
