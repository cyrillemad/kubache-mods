"""Bottles preserve their contents across drinking, topping up and draining."""
import json
from collections import Counter, defaultdict

import pytest

from drinks_bottle_recipes import recipes
from drinks_recipes import DRINKS, NS, RECIPES


CAPACITIES = (250, 500, 750, 1000, 3000)


@pytest.fixture(scope="module")
def book():
    return recipes()


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


def test_bottle_crafts_are_distinct_and_use_only_empty_containers(book):
    occupied = set()
    for path in (RECIPES / "crafting").rglob("*.json"):
        if path.relative_to(RECIPES).with_suffix("").as_posix() in book:
            continue
        other = read(path)
        if other["type"] == "minecraft:crafting_shaped":
            occupied.add(tuple(tuple(other["key"].get(c, "") for c in row) for row in other["pattern"]))

    extras = {
        250: [],
        500: ["minecraft:glass_pane"] * 2,
        750: ["minecraft:glass_pane"] * 2 + ["minecraft:glass"],
        1000: ["minecraft:glass"] * 3,
    }
    for capacity in CAPACITIES:
        bottle = f"bottle_{capacity}"
        craft = book[f"crafting/{bottle}"]
        assert craft["type"] == "minecraft:crafting_shaped"
        assert craft["result"] == {"id": NS + bottle, "count": 1}
        pattern, key = craft["pattern"], craft["key"]
        assert 1 <= len(pattern) <= 3
        assert all(1 <= len(row) == len(pattern[0]) <= 3 and row.strip() for row in pattern)
        assert all("".join(column).strip() for column in zip(*pattern))
        assert set(key) == set("".join(pattern)) - {" "}
        grid = tuple(tuple(key.get(c, "") for c in row) for row in pattern)
        assert grid not in occupied and tuple(row[::-1] for row in grid) not in occupied
        occupied.add(grid)
        if capacity == 3000:
            expected = [NS + "bottle_1000"] * 3 + ["create:copper_sheet"] * 2
        else:
            expected = ["#minecraft:wooden_buttons", "minecraft:glass_bottle", *extras[capacity]]
        assert Counter(item for row in grid for item in row if item) == Counter(expected)


@pytest.fixture(scope="module")
def machines(book):
    # Select a recipe the way Create does. A spout sees both the item and
    # fluid, but each drain input has exactly one possible result.
    spout, drain = defaultdict(dict), {}
    for name, data in book.items():
        if name.startswith("filling/bottles/"):
            assert data["type"] == "create:filling"
            item, liquid = data["ingredients"]
            assert liquid["type"] == "neoforge:single"
            fluid = liquid["fluid"]
            assert fluid not in spout[item]
            result, = data["results"]
            assert set(result) == {"id"}
            spout[item][fluid] = (result["id"], liquid["amount"])
        elif name.startswith("emptying/bottles/"):
            assert data["type"] == "create:emptying"
            item, = data["ingredients"]
            assert item not in drain
            leftover, liquid = data["results"]
            assert set(leftover) == {"id"}
            drain[item] = (leftover["id"], liquid["id"], liquid["amount"])
    assert len(drain) == sum(map(len, spout.values())) == len(DRINKS) * sum(c // 50 for c in CAPACITIES)
    return spout, drain


@pytest.mark.parametrize("capacity", CAPACITIES)
@pytest.mark.parametrize("drink", DRINKS)
def test_fill_and_drain_each_size_in_both_directions(machines, capacity, drink):
    spout, drain = machines
    empty = f"{NS}bottle_{capacity}"
    full = f"{NS}{drink}_bottle_{capacity}"
    route = [empty, full] if capacity <= 1000 else [empty, full + "_1", full + "_2", full]
    assert empty not in drain and full not in spout
    assert set(spout[empty]) == {NS + name for name in DRINKS}
    total = 0
    for start, end in zip(route, route[1:]):
        if start != empty:
            assert set(spout[start]) == {NS + drink}
        next_item, taken = spout[start][NS + drink]
        assert next_item == end
        assert taken == min(capacity, 1000)
        assert drain[end] == (start, NS + drink, taken)
        total += taken
    assert total == capacity


def test_installed_bottle_recipes_match_the_generator(book):
    paths = set((RECIPES / "crafting").glob("bottle_*.json"))
    for machine in ("filling", "emptying"):
        paths.update((RECIPES / machine / "bottles").rglob("*.json"))
    assert {p.relative_to(RECIPES).with_suffix("").as_posix() for p in paths} == set(book)
    for name, recipe in book.items():
        assert read(RECIPES / f"{name}.json") == recipe, name


@pytest.mark.parametrize("capacity", CAPACITIES)
@pytest.mark.parametrize("drink", DRINKS)
def test_every_sip_and_machine_transfer_preserves_the_volume(machines, capacity, drink):
    spout, drain = machines
    items = RECIPES.parent / "sunrise/item"
    assets = RECIPES.parents[2] / "assets/kubache_drinks"
    empty = f"bottle_{capacity}"
    full = f"{drink}_{empty}"
    states = [empty]
    for n in range(1, capacity // 50):
        # Saved carboys at 1 and 2 litres predate individual sips.
        states.append(f"{full}_{n // 20}" if n in (20, 40) else f"{full}_s{n}")
    states.append(full)
    for n, item in enumerate(states):
        declaration = read(items / f"{item}.json")
        assert declaration["max_stack_size"] == (16 if item in (empty, full) else 1)
        model = read(assets / f"items/{item}.json")["model"]["model"]
        texture = read(assets / f"models/{model.removeprefix(NS)}.json")["textures"]["layer0"]
        assert (assets / f"textures/{texture.removeprefix(NS)}.png").is_file()
        components = declaration["components"]
        if not n:
            assert not {"minecraft:consumable", "minecraft:food", "minecraft:use_remainder"} & components.keys()
            continue
        serving = (n - 1) % 5 + 1
        glass = f"{drink}_glass" + (f"_{serving}" if serving < 5 else "")
        reference = read(items / f"{glass}.json")["components"]
        action = reference["minecraft:consumable"]
        assert action["consume_seconds"] == 0.4
        assert components["minecraft:consumable"] == {**action, "consume_seconds": 2.0}
        assert components.get("minecraft:food") == reference.get("minecraft:food")
        assert components["minecraft:use_remainder"] == {"id": NS + states[n - 1], "count": 1}
        out = min(20, n)
        assert drain[NS + item] == (NS + states[n - out], NS + drink, out * 50)
        if item != full:
            take = min(20, capacity // 50 - n)
            assert spout[NS + item] == {NS + drink: (NS + states[n + take], take * 50)}
