"""Survival crafting, resource balance and visual references of the cutting board."""

import fd_kitchen
from fd_cutting import ASSETS, CUTS, DATA, KNIVES, NS, resources


def test_board_has_one_drop_without_duplicating_native_slot():
    data = resources()
    board = NS + "cutting_board"
    assert data[DATA + "sunrise/block/cutting_board.json"]["item"] is True
    assert DATA + "sunrise/item/cutting_board.json" not in data
    assert data[DATA + "loot_table/blocks/cutting_board.json"]["pools"] == [
        {"rolls": 1, "entries": [{"type": "minecraft:item", "name": board}]}
    ]
    recipe = data[DATA + "recipe/crafting/cutting_board.json"]
    assert recipe["key"] == {"/": "minecraft:stick", "#": "#minecraft:planks"}
    assert recipe["pattern"] == ["/##", "/##"]
    assert recipe["result"] == {"id": board, "count": 1}


def test_cutting_inputs_are_unique_and_outputs_are_balanced():
    data = resources()
    actual = {}
    for recipe in data.values():
        if recipe.get("type") == NS + "cutting":
            source, = recipe["ingredients"]
            assert source not in actual
            actual[source] = [(row["id"], row["count"]) for row in recipe["results"]]
    assert actual == {
        NS + "kelp_roll": [(NS + "kelp_roll_slice", 3)],
        "minecraft:beef": [(NS + "minced_beef", 2)],
        "minecraft:melon": [("minecraft:melon_slice", 9)],
        "minecraft:pumpkin": [(NS + "pumpkin_slice", 4)],
        "minecraft:wheat": [(NS + "straw", 1)],
        NS + "cabbage": [(NS + "cabbage_leaf", 2)],
        NS + "rice_panicle": [(NS + "rice", 1), (NS + "straw", 1)],
    }
    pumpkin = data[DATA + "recipe/crafting/pumpkin_from_slices.json"]
    assert pumpkin["key"] == {"#": NS + "pumpkin_slice"}
    assert pumpkin["pattern"] == ["##", "##"]
    assert pumpkin["result"] == {"id": "minecraft:pumpkin", "count": 1}


def test_knife_tiers_require_one_tool_and_use_native_durability():
    data = resources()
    knives = data[DATA + "tags/item/knives.json"]["values"]
    assert len(knives) == 5
    assert set(knives) == {NS + knife for knife in KNIVES}
    for knife, (material, _, durability) in KNIVES.items():
        spec = data[DATA + f"sunrise/item/{knife}.json"]
        assert spec["max_stack_size"] == 1
        assert spec["components"]["minecraft:max_damage"] == durability > 0
        assert spec["components"]["minecraft:damage"] == 0
        if knife == "netherite_knife":
            recipe = data[DATA + "recipe/smithing/netherite_knife.json"]
            assert recipe["type"] == "minecraft:smithing_transform"
            assert recipe["template"] == "minecraft:netherite_upgrade_smithing_template"
            assert recipe["base"] == NS + "diamond_knife"
            assert recipe["addition"] == "minecraft:netherite_ingot"
        else:
            recipe = data[DATA + f"recipe/crafting/{knife}.json"]
            assert recipe["key"] == {"m": "minecraft:" + material, "s": "minecraft:stick"}
            assert recipe["pattern"] == ["m", "s"]
        assert recipe["result"] == {"id": NS + knife, "count": 1}


def test_board_and_knives_reference_external_models_only():
    data = resources()
    assert not any(name.startswith(ASSETS + "models/") for name in data)
    for name in {"cutting_board", *KNIVES}:
        model = data[ASSETS + f"items/{name}.json"]["model"]
        assert model == {"type": "minecraft:model", "model": NS + "item/" + name}
    states = data[ASSETS + "blockstates/cutting_board.json"]["variants"]
    for index, facing in enumerate(("north", "east", "south", "west")):
        assert states["facing=" + facing] == {"model": NS + "block/cutting_board", "y": index * 90}


def test_deployer_requires_a_knife_and_yields_the_same_products_as_the_board():
    manual = resources()
    machines = fd_kitchen.resources({}, CUTS)
    for source in CUTS:
        name = source.split(":")[1]
        cut = manual[DATA + f"recipe/cutting/{name}.json"]
        deploy = machines[DATA + f"recipe/deploying/cut_{name}.json"]
        assert deploy["type"] == "create:deploying"
        assert deploy["ingredients"] == [*cut["ingredients"], "#farmersdelight:knives"]
        assert not deploy.get("keep_held_item")
        assert deploy["results"] == cut["results"]
