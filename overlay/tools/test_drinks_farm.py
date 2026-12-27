"""Production overlay checks. No client, extra mods or Pillow required."""
import json
from pathlib import Path

import pytest

PACK = Path(__file__).resolve().parents[1] / "game/create-builtin"
ASSETS = PACK / "assets/kubache_drinks"
DATA = PACK / "data/kubache_drinks"
NS = "kubache_drinks:"
PLANTS = [("barley", "barley", 1), ("hops", "hops", 2), ("grape", "grapes", 3)]


def read(path):
    return json.loads(path.read_text(encoding="utf-8"))


@pytest.mark.parametrize("name,product,level", PLANTS)
def test_seed_to_harvest(name, product, level):
    seed = name + "_seeds"
    crop = name + "_crop"
    assert read(DATA / f"sunrise/item/{seed}.json")["block"] == NS + crop
    field = read(DATA / f"sunrise/block/{crop}.json")
    assert field["template"] == "minecraft:wheat" and field["block_item"] == NS + seed
    assert (DATA / f"sunrise/item/{product}.json").is_file()
    assert NS + crop in read(PACK / "data/minecraft/tags/block/crops.json")["values"]
    seeds = read(PACK / "data/minecraft/tags/item/villager_plantable_seeds.json")
    assert NS + seed in seeds["values"]
    for block in (crop, "wild_" + name):
        pools = read(DATA / f"loot_table/blocks/{block}.json")["pools"]
        assert pools[0] == {"entries": [{"type": "minecraft:item", "name": NS + seed}], "rolls": 1}
        if block == crop:
            assert [pool["entries"][0]["name"] for pool in pools[1:]] == [NS + product, NS + seed]
            for pool in pools[1:]:
                assert pool["condition"] == {
                    "type": "minecraft:match_block", "blocks": NS + crop, "state": {"age": "7"},
                }
        variants = read(ASSETS / f"blockstates/{block}.json")["variants"]
        assert set(variants) == ({f"age={n}" for n in range(8)} if block == crop else {""})
        for entry in variants.values():
            model = entry["model"].removeprefix(NS)
            texture, = read(ASSETS / f"models/{model}.json")["textures"].values()
            assert (ASSETS / "textures" / (texture.removeprefix(NS) + ".png")).is_file()
        for lang in ["ru_ru", "en_us"]:
            labels = read(ASSETS / f"lang/{lang}.json")
            assert labels["block.kubache_drinks." + block] and labels["item.kubache_drinks." + seed]


@pytest.mark.parametrize("name,product,level", PLANTS)
def test_new_biomes_and_old_villages(name, product, level):
    wild = "wild_" + name
    modifier = read(DATA / f"neoforge/biome_modifier/{wild}.json")
    assert modifier["type"] == "neoforge:add_features"
    assert modifier["biomes"] and modifier["step"] == "vegetal_decoration"
    assert modifier["features"] == NS + wild
    patch = read(DATA / f"worldgen/placed_feature/{wild}.json")
    assert patch["feature"] == NS + wild
    assert read(DATA / f"worldgen/feature/{wild}.json")["to_place"]["id"] == NS + wild
    assert {"type": "minecraft:biome"} in patch["placement"]
    air, soil = patch["placement"][-1]["predicate"]["predicates"]
    assert air["tag"] == "minecraft:air"
    assert soil["blocks"] == "minecraft:grass_block" and soil["offset"] == [0, -1, 0]
    tag = read(PACK / f"data/minecraft/tags/villager_trade/farmer/level_{level}.json")
    assert tag["values"] == [NS + "farmer/" + name + "_seeds"]
    trade = read(DATA / f"villager_trade/farmer/{name}_seeds.json")
    assert trade["gives"] == {"id": NS + name + "_seeds", "count": 4}
