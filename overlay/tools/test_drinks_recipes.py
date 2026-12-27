"""Recipe and content contracts for Kubache drinks, without a running game."""
import json
from pathlib import Path

import pytest

from drinks_recipes import DRINKS, recipes


ROOT = Path(__file__).resolve().parents[1]
RECIPES = ROOT / "game/create-builtin/data/kubache_drinks/recipe"
NS = "kubache_drinks:"
GAS = NS + "carbon_dioxide"
SODA = NS + "sparkling_water"
DUST = NS + "limestone_dust"


def read(name):
    return json.loads((RECIPES / f"{name}.json").read_text(encoding="utf-8"))


def fluid(name, amount):
    return {"type": "neoforge:single", "fluid": name, "amount": amount}


@pytest.mark.parametrize("machine,rock", [
    ("milling", "create:limestone"),
    ("crushing", "minecraft:calcite"),
])
def test_dust(machine, rock):
    recipe = read(f"{machine}/{rock.split(':')[1]}")
    assert recipe["type"] == f"create:{machine}"
    assert recipe["ingredients"] == [rock]
    assert recipe["processing_time"] > 0
    assert recipe["results"] == [{"id": DUST}]


def test_preserve_creates_calcite_milling():
    # The millstone already produces bone meal from calcite. Crushing wheels
    # prefer a dedicated recipe over their milling fallback.
    for path in (RECIPES / "milling").rglob("*.json"):
        assert "minecraft:calcite" not in json.loads(path.read_text(encoding="utf-8"))["ingredients"]


def test_hot_mixer_and_press():
    mixer = read("mixing/carbon_dioxide")
    assert mixer["type"] == "create:mixing"
    assert mixer["heat_requirement"] == "heated"
    assert mixer["ingredients"] == [DUST]
    assert mixer["results"] == [{"amount": 250, "id": GAS}]

    press = read("compacting/sparkling_water")
    assert press["type"] == "create:compacting"
    assert press["ingredients"] == [fluid("minecraft:water", 1000), fluid(GAS, 50)]
    assert press["results"] == [{"amount": 1000, "id": SODA}]


@pytest.mark.parametrize("container,material", [
    ("small_cylinder", "create:copper_sheet"),
    ("cylinder", "create:iron_sheet"),
    ("large_cylinder", "create:brass_sheet"),
    ("glass_cup", "minecraft:glass_pane"),
])
def test_craft_empty_container(container, material):
    recipe = read(f"crafting/{container}")
    assert recipe["type"] == "minecraft:crafting_shaped"
    assert recipe["result"] == {"id": NS + container, "count": 1}
    pattern = recipe["pattern"]
    assert 1 <= len(pattern) <= 3
    assert all(1 <= len(row) == len(pattern[0]) <= 3 for row in pattern)
    ingredients = [recipe["key"][symbol] for row in pattern for symbol in row if symbol != " "]
    expected = [material] * 3
    if container != "glass_cup":
        expected.append("minecraft:iron_nugget")
    assert sorted(ingredients) == sorted(expected)


@pytest.mark.parametrize("liquid,capacity,stages", [
    (GAS, 250, ["small_cylinder", "small_co2_cylinder"]),
    (GAS, 1000, ["cylinder", "co2_cylinder"]),
    (GAS, 4000, ["large_cylinder", "large_co2_cylinder_1", "large_co2_cylinder_2",
                 "large_co2_cylinder_3", "large_co2_cylinder"]),
    *((NS + drink, 250, ["glass_cup", f"{drink}_glass"]) for drink in DRINKS),
])
def test_fill_and_drain_are_exact_inverses(liquid, capacity, stages):
    total = 0
    for before, after in zip(stages, stages[1:]):
        fill = read(f"filling/{after}")
        assert fill["type"] == "create:filling"
        amount = fill["ingredients"][1]["amount"]
        assert 0 < amount <= 1000  # Spout holds 1000 mB, drain holds 1500 mB.
        assert fill["ingredients"] == [NS + before, fluid(liquid, amount)]
        assert fill["results"] == [{"id": NS + after}]

        drain = read(f"emptying/{after}")
        assert drain["type"] == "create:emptying"
        assert drain["ingredients"] == [NS + after]
        assert drain["results"] == [{"id": NS + before}, {"id": liquid, "amount": amount}]
        total += amount
    assert total == capacity


@pytest.mark.parametrize("sips", [1, 2, 3, 4])
@pytest.mark.parametrize("drink", DRINKS)
def test_partial_glass_drain_and_top_up(drink, sips):
    name = f"{drink}_glass_{sips}"
    amount = 50 * sips
    drain = read(f"emptying/{name}")
    assert drain["type"] == "create:emptying"
    assert drain["ingredients"] == [NS + name]
    assert drain["results"] == [{"id": NS + "glass_cup"}, {"id": NS + drink, "amount": amount}]

    fill = read(f"filling/{name}")
    assert fill["type"] == "create:filling"
    assert fill["ingredients"] == [NS + name, fluid(NS + drink, 250 - amount)]
    assert fill["results"] == [{"id": NS + drink + "_glass"}]


@pytest.mark.parametrize("drink", DRINKS)
def test_five_sips_return_one_reusable_glass(drink):
    item_dir = RECIPES.parent / "sunrise/item"
    current = NS + drink + "_glass"
    for sips in range(5, 0, -1):
        name = current.removeprefix(NS)
        assert name == (f"{drink}_glass" if sips == 5 else f"{drink}_glass_{sips}")
        item = json.loads((item_dir / f"{name}.json").read_text(encoding="utf-8"))
        assert item["max_stack_size"] == 1
        components = item["components"]
        action = components["minecraft:consumable"]
        assert action["animation"] == "drink" and action["consume_seconds"] == 0.4
        food = components.get("minecraft:food")
        if drink == "apple_juice" and sips == 1:
            assert food == {"nutrition": 1, "saturation": 0.6, "can_always_eat": True}
        elif drink in ("berry_milkshake", "hot_chocolate") and sips in (3, 1):
            assert food == {"nutrition": 1, "saturation": 1.2, "can_always_eat": True}
        else:
            assert food is None
        effects = action.get("on_consume_effects", [])
        if drink == "apple_lemonade":
            effect, = effects
            assert effect["type"] == "minecraft:apply_effects" and effect["probability"] == 1
            speed, = effect["effects"]
            assert (speed["id"], speed["duration"], speed["amplifier"]) == ("minecraft:speed", 160, 0)
        else:
            assert not effects
        assert read(f"emptying/{name}")["results"][1]["amount"] == sips * 50
        remaining = components["minecraft:use_remainder"]
        assert remaining["count"] == 1
        current = remaining["id"]
    assert current == NS + "glass_cup"


@pytest.mark.parametrize("fruit", ["apple", "grape"])
def test_pomace_is_compostable(fruit):
    item = RECIPES.parent / f"sunrise/item/{fruit}_pomace.json"
    components = json.loads(item.read_text(encoding="utf-8"))["components"]
    assert components["minecraft:compostable"] == {"layers": 1}


def test_fluids_have_sprites_but_no_world_source():
    assets = ROOT / "game/create-builtin/assets/kubache_drinks"
    atlas = json.loads((assets / "models/block/fluid_sprites.json").read_text(encoding="utf-8"))
    for name in (*DRINKS, "carbon_dioxide", "sugar_syrup", "berry_syrup", "cola_base", "beer_wort"):
        look = json.loads((RECIPES.parent / "sunrise/fluid" / f"{name}.json").read_text(encoding="utf-8"))
        assert "world" not in look
        assert look["sprite"] in atlas["textures"].values()
        sprite = look["sprite"].removeprefix(NS) + ".png"
        assert (assets / "textures" / sprite).is_file()
        assert (assets / "textures/gui/sprites" / sprite).is_file()


def test_generated_recipes_and_glass_allowlist():
    expected = recipes()
    for name, recipe in expected.items():
        assert read(name) == recipe, f"Update {name} with tools/drinks_recipes.py"
    for machine in ("filling", "emptying"):
        glasses = {path.stem for path in (RECIPES / machine).glob("*_glass*.json")}
        assert glasses == {f"{drink}_glass{suffix}" for drink in DRINKS
                           for suffix in ("", "_1", "_2", "_3", "_4")}
    cup = NS + "glass_cup"
    offers = [read(f"filling/{path.stem}")["ingredients"]
              for path in (RECIPES / "filling").glob("*.json")]
    assert sorted(stack["fluid"] for item, stack in offers if item == cup) == sorted(
        NS + drink for drink in DRINKS
    )


def test_generated_recipes_only_reference_declared_items_and_fluids():
    declarations = RECIPES.parent / "sunrise"
    for name, recipe in recipes().items():
        inputs = recipe.get("ingredients") or [recipe["ingredient"]]
        outputs = recipe.get("results") or [recipe["result"]]
        for entry in [*inputs, *outputs]:
            if isinstance(entry, str):
                kind, identifier = "item", entry
            else:
                kind = "fluid" if "amount" in entry else "item"
                identifier = entry.get("fluid") or entry["id"]
            if identifier.startswith(NS):
                declaration = declarations / kind / f"{identifier.removeprefix(NS)}.json"
                assert declaration.is_file(), (name, declaration)


def test_direct_inputs_select_a_single_recipe():
    # A machine sees ingredient IDs, not the output name or the required amount.
    # Check for duplicates in this overlay and in the port's Create/addon recipes.
    base = ROOT / "mods/create-sunrise/create/data"
    for machine in ("milling", "mixing", "compacting", "filling", "emptying"):
        signatures = {}
        local = list((RECIPES / machine).glob("*.json"))
        for path in [*local, *base.glob(f"*/recipe/{machine}/**/*.json")]:
            recipe = json.loads(path.read_text(encoding="utf-8"))
            if recipe.get("type") != "create:" + machine:
                continue
            identifiers = []
            for entry in recipe["ingredients"]:
                if isinstance(entry, str):
                    identifiers.append(entry)
                elif isinstance(entry, dict) and "fluid" in entry:
                    identifiers.append("fluid:" + entry["fluid"])
                else:
                    break  # Tags and alternatives require the live registry.
            else:
                key = tuple(sorted(identifiers))
                assert key not in signatures, (signatures.get(key), path)
                if path in local:
                    signatures[key] = path


def test_press_juice_and_pomace():
    for fruit, item in [("apple", "minecraft:apple"), ("grape", NS + "grapes")]:
        pulp = read(f"mixing/{fruit}_pulp")
        assert pulp["ingredients"] == [item] * 2
        assert pulp["results"] == [{"id": NS + fruit + "_pulp"}]
    for fruit, source in [
        ("apple", [NS + "apple_pulp"]),
        ("grape", [NS + "grape_pulp"]),
        ("carrot", ["minecraft:carrot"] * 2),
        ("melon", ["minecraft:melon_slice"] * 2),
    ]:
        press = read("compacting/" + fruit + "_juice")
        assert press["ingredients"] == source
        outputs = [{"id": NS + fruit + "_juice", "amount": 500}]
        if fruit in ("apple", "grape"):
            outputs.insert(0, {"id": NS + fruit + "_pomace"})
        assert press["results"] == outputs


def test_heated_syrups_and_cold_drinks_fit_the_two_basin_tanks():
    syrup = fluid(NS + "sugar_syrup", 250)
    berries = fluid(NS + "berry_syrup", 250)
    drinks = {
        "sugar_syrup": ["minecraft:sugar"] * 2 + [fluid("minecraft:water", 250)],
        "berry_syrup": ["minecraft:sweet_berries"] * 2 + [syrup],
        "cola_base": ["minecraft:cocoa_beans", syrup],
        "berry_mors": [fluid(NS + "boiled_water", 750), berries],
        "pink_soda": [fluid(SODA, 750), berries],
        "cola": [fluid(SODA, 750), fluid(NS + "cola_base", 250)],
        "berry_milkshake": [fluid("minecraft:milk", 750), berries],
        "apple_lemonade": ["minecraft:sugar", fluid(SODA, 500), fluid(NS + "apple_juice", 500)],
    }
    for name, inputs in drinks.items():
        recipe = read("mixing/" + name)
        assert recipe["ingredients"] == inputs
        heated = name in {"sugar_syrup", "berry_syrup", "cola_base"}
        assert recipe.get("heat_requirement") == ("heated" if heated else None)
        assert recipe["results"] == [{"id": NS + name, "amount": 250 if heated else 1000}]
        assert sum(isinstance(entry, dict) for entry in inputs) <= 2


def test_yeast_uses_boiled_water_to_avoid_the_syrup_recipe():
    yeast = read("mixing/brewer_yeast")
    assert yeast["ingredients"] == ["minecraft:sugar"] * 3 + [fluid(NS + "boiled_water", 250)]
    assert yeast["results"] == [{"id": NS + "brewer_yeast"}]
    assert "heat_requirement" not in yeast


def test_barley_hops_and_wort():
    soak = read("mixing/soaked_barley")
    assert soak["ingredients"] == [NS + "barley", fluid("minecraft:water", 250)]
    assert soak["results"] == [{"id": NS + "soaked_barley"}]
    smoke = read("smoking/malt")
    assert smoke["type"] == "minecraft:smoking"
    assert smoke["ingredient"] == soak["results"][0]["id"]
    assert smoke["result"] == {"id": NS + "malt", "count": 1}
    assert smoke["cookingtime"] > 0
    mill = read("milling/crushed_malt")
    assert mill["ingredients"] == [smoke["result"]["id"]]
    assert mill["results"] == [{"id": NS + "crushed_malt"}]
    hops = read("mixing/boiled_hops")
    assert hops["ingredients"] == [NS + "hops", fluid("minecraft:water", 250)]
    assert hops["results"] == [{"id": NS + "boiled_hops"}]
    wort = read("mixing/beer_wort")
    assert hops["heat_requirement"] == wort["heat_requirement"] == "heated"
    assert wort["ingredients"] == [NS + "crushed_malt", NS + "boiled_hops", fluid("minecraft:water", 1000)]
    assert wort["results"] == [{"id": NS + "beer_wort", "amount": 1000}]


@pytest.mark.parametrize("drink,base", [
    ("beer", [fluid(NS + "beer_wort", 1000)]),
    ("cider", [fluid(NS + "apple_juice", 1000)]),
    ("wine", [fluid(NS + "grape_juice", 1000)]),
    ("mead", [fluid("minecraft:water", 750), fluid("create:honey", 250)]),
])
def test_fermentation_primary_product_and_byproduct(drink, base):
    recipe = read("mixing/" + drink)
    assert recipe["ingredients"] == [NS + "brewer_yeast", *base]
    assert "heat_requirement" not in recipe
    assert recipe["processing_time"] > 100
    assert recipe["results"] == [{"id": NS + drink, "amount": 1000}, {"id": GAS, "amount": 100}]


def test_sparkling_wine_and_hot_chocolate():
    press = read("compacting/sparkling_wine")
    assert press["ingredients"] == [fluid(NS + "wine", 1000), fluid(GAS, 50)]
    assert press["results"] == [{"id": NS + "sparkling_wine", "amount": 1000}]
    chocolate = read("mixing/hot_chocolate")
    assert chocolate["heat_requirement"] == "heated"
    assert chocolate["ingredients"] == [fluid("minecraft:milk", 750), fluid("create:chocolate", 250)]
    assert chocolate["results"] == [{"id": NS + "hot_chocolate", "amount": 1000}]


def test_native_drink_effects_have_icons_names_and_matching_penalties():
    assets = RECIPES.parents[2] / "assets/kubache_drinks"
    labels = [json.loads((assets / f"lang/{lang}.json").read_text(encoding="utf-8"))
              for lang in ("ru_ru", "en_us")]
    for name, severity in [("tipsy", 0), ("intoxication", 0), ("intoxication_ii", 1),
                           ("severe", 2), ("poisoning", 2), ("hangover", 0)]:
        path = RECIPES.parent / f"sunrise/mob_effect/{name}.json"
        effect = json.loads(path.read_text(encoding="utf-8"))
        assert effect["category"] == ("neutral" if name == "tipsy" else "harmful")
        assert all(lang[f"effect.kubache_drinks.{name}"] for lang in labels)
        sprite = (assets / f"textures/mob_effect/{name}.png").read_bytes()
        assert sprite[12:24] == b"IHDR" + (18).to_bytes(4, "big") * 2
        modifiers = {m["attribute"]: (m["operation"], m["amount"])
                     for m in effect.get("attribute_modifiers", [])}
        expected = {
            "minecraft:movement_speed": ("add_multiplied_total", -0.15 * severity),
            "minecraft:attack_damage": ("add_value", -4 * severity),
        } if severity else {}
        assert modifiers == expected
