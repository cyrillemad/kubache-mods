"""Cross-check placeable meals, serving containers, stages and survival inputs."""
from collections import Counter

import farmers_delight as fd
import fd_feasts as feasts


def test_partial_feast_never_drops_a_new_feast():
    files = fd.resources()
    for name in (*feasts.PLATES, feasts.MEDLEY):
        block = name + "_block"
        full = 8 if name == feasts.MEDLEY else 4
        pumpkin = name == feasts.PUMPKIN
        data = files[fd.DATA + f"sunrise/block/{block}.json"]
        assert data["item"] is True
        assert data["default_state"] == {"servings": str(full)}
        levels = data["state_properties"]["servings"]["values"]
        assert levels == [str(i) for i in range(int(pumpkin), full + 1)]
        models = files[fd.ASSETS + f"blockstates/{block}.json"]["variants"]
        assert set(models) == {f"facing={face},servings={level}" for face in
                               ("north", "east", "south", "west") for level in levels}
        loot = files[fd.DATA + f"loot_table/blocks/{block}.json"]["pools"]
        for level in levels:
            drops = [pool["entries"][0]["name"] for pool in loot
                     if pool["condition"] == {"type": "minecraft:match_block",
                                               "blocks": fd.NS + block,
                                               "state": {"servings": level}}]
            if level == str(full):
                assert drops == [fd.NS + block]
            else:
                assert drops == ([] if pumpkin else ["minecraft:bowl"])


def test_plate_remainders_and_medley_balance():
    files = fd.resources()
    for dish in feasts.PLATES:
        parts = files[fd.DATA + f"sunrise/item/{dish}.json"]["components"]
        assert parts["minecraft:use_remainder"] == {"id": "minecraft:bowl", "count": 1}
        assert parts["minecraft:food"] == {"nutrition": 14, "saturation": 21.0}
        action, = parts["minecraft:consumable"]["on_consume_effects"]
        effect, = action["effects"]
        assert effect["id"] == fd.NS + "nourishment" and effect["duration"] == 6000
    medley = files[fd.DATA + "recipe/crafting/rice_roll_medley_block.json"]
    assert Counter(medley["ingredients"]) == {"minecraft:bowl": 1, fd.NS + "cod_roll": 2,
                                             fd.NS + "salmon_roll": 3, fd.NS + "kelp_roll_slice": 3}
    for block in feasts.CRAFT:
        recipe = files[fd.DATA + f"recipe/crafting/{block}.json"]
        assert len(recipe["ingredients"]) == 9
        assert recipe["ingredients"].count("minecraft:bowl") == 1
    pumpkin = files[fd.DATA + "recipe/cooking/stuffed_pumpkin_block.json"]
    assert pumpkin["processing_time"] == 400
    assert "minecraft:pumpkin" in pumpkin["ingredients"] and "minecraft:bowl" not in pumpkin["ingredients"]
