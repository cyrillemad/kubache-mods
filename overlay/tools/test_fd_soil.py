"""Check the soil, field and compost paths in the Farmer's Delight overlay."""
from collections import Counter

import fd_soil as soil


def test_compost_recipe_and_stages():
    files = soil.resources()
    recipe = files[soil.DATA + "recipe/crafting/organic_compost_from_rotten_flesh.json"]
    assert recipe["type"] == "minecraft:crafting_shapeless"
    assert Counter(recipe["ingredients"]) == {
        "minecraft:dirt": 1, "minecraft:rotten_flesh": 2,
        "farmersdelight:straw": 2, "minecraft:bone_meal": 4,
    }
    assert recipe["result"] == {"id": "farmersdelight:organic_compost", "count": 1}
    for block, prop in [("organic_compost", "composting"), ("rich_soil_farmland", "moisture")]:
        declaration = files[soil.DATA + f"sunrise/block/{block}.json"]
        assert declaration["properties"]["random_ticks"]
        assert declaration["default_state"] == {prop: "0"}
        assert declaration["state_properties"][prop]["values"] == list("01234567")
        models = files[soil.ASSETS + f"blockstates/{block}.json"]["variants"]
        assert set(models) == {f"{prop}={n}" for n in range(8)}
        for n in range(8):
            model = (f"organic_compost_stage{n // 2}" if block == "organic_compost"
                     else "rich_soil_farmland" + ("_moist" if n == 7 else ""))
            assert models[f"{prop}={n}"]["model"] == soil.NS + "block/" + model


def test_crop_support_and_trample_resistance():
    files = soil.resources()
    field = files[soil.DATA + "sunrise/block/rich_soil_farmland.json"]
    assert field["template"] == "minecraft:dirt_path"  # 15/16 surface, no farmland trample
    for tag in "grows_crops", "supports_crops":
        assert files[f"data/minecraft/tags/block/{tag}.json"] == {
            "values": ["farmersdelight:rich_soil_farmland"]
        }
    for block in ("organic_compost", "rich_soil", "rich_soil_farmland"):
        item = "organic_compost" if block == "organic_compost" else "rich_soil"
        loot = files[soil.DATA + f"loot_table/blocks/{block}.json"]
        pool, = loot["pools"]
        assert pool == {"rolls": 1, "entries": [{"type": "minecraft:item", "name": soil.NS + item}]}
        assert files[soil.DATA + f"sunrise/item/{item}.json"]["block"] == soil.NS + item
        assert files[soil.DATA + f"sunrise/block/{block}.json"]["block_item"] == soil.NS + item
