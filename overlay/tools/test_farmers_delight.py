"""Validate the native Farmer's Delight pack and its survival recipe chains."""
from collections import Counter
from pathlib import Path
import json
import tomllib
import zipfile

import farmers_delight as fd


def load(path):
    return json.loads((fd.PACK / path).read_text(encoding="utf-8"))


def test_generated_pack_is_current():
    files = fd.resources()
    assert {name: load(name) for name in files} == files
    paths = {p.relative_to(fd.PACK).as_posix() for prefix in (fd.DATA, fd.ASSETS)
             for p in (fd.PACK / prefix).rglob("*.json")}
    # The port also ships independently maintained recipes, items and blocks.
    additional = set(Path(__file__).with_name("fd_additional_files.txt").read_text(encoding="utf-8").splitlines())
    generated = {p for p in files if p.startswith((fd.DATA, fd.ASSETS))}
    assert generated.isdisjoint(additional)
    assert paths == generated | additional
    for name in additional:
        assert isinstance(load(name), dict), name


def test_pinned_models_and_language():
    manifest = tomllib.loads(fd.PACK.with_suffix(".toml").read_text(encoding="utf-8"))
    assert "farmersdelight" in manifest["namespaces"]
    jar, = (entry for entry in manifest["jar"] if entry["id"] == "farmersdelight")
    assert jar["data"] is False
    path = fd.PACK.parents[1] / ".local/home/jars" / (jar["sha512"] + ".jar")
    if not path.is_file():
        import pytest
        pytest.skip("Optional external Farmer's Delight asset jar is not installed")
    with zipfile.ZipFile(path) as assets:
        for name, value in fd.resources().items():
            if name.startswith(fd.ASSETS + "items/"):
                variants = [value["model"]]
            elif name.startswith(fd.ASSETS + "blockstates/"):
                variants = value["variants"].values()
            else:
                continue
            for variant in variants:
                model = variant["model"].removeprefix(fd.NS)
                assert fd.ASSETS + "models/" + model + ".json" in assets.NameToInfo
        for locale in ("en_us", "ru_ru"):
            lang = fd.ASSETS + "lang/" + locale + ".json"
            labels = {**json.loads(assets.read(lang)), **load(lang)}
            for item in playable_items():
                assert any(f"{kind}.farmersdelight.{item}" in labels for kind in ("item", "block")), item


def test_fields_seeds_and_wild_generation():
    fields = load("data/minecraft/tags/block/crops.json")["values"]
    assert "kubache_drinks:grape_crop" in fields
    for seed, field in fd.PLANTS.items():
        assert fd.NS + field in fields
        item = load(fd.DATA + f"sunrise/item/{seed}.json")
        assert item["block"] == fd.NS + field
        crop = load(fd.DATA + f"sunrise/block/{field}.json")
        assert crop["template"] == "minecraft:wheat"
        assert crop["block_item"] == fd.NS + seed
        states = load(fd.ASSETS + f"blockstates/{field}.json")
        assert set(states["variants"]) == {f"age={n}" for n in range(8)}
        pools = load(fd.DATA + f"loot_table/blocks/{field}.json")["pools"]
        assert pools[0]["entries"][0]["name"] == fd.NS + seed
        for pool in pools[1:]:
            assert pool["condition"]["state"] == {"age": "7"}
            assert pool["condition"]["blocks"] == fd.NS + field
        if field in fd.FIELDS:
            wild = "wild_" + field
            modifier = load(fd.DATA + f"neoforge/biome_modifier/{wild}.json")
            placement = load(fd.DATA + f"worldgen/placed_feature/{wild}.json")
            assert modifier["features"] == placement["feature"] == fd.NS + wild
            assert load(fd.DATA + f"worldgen/feature/{wild}.json")["to_place"]["id"] == fd.NS + wild


def playable_items():
    return {path.rsplit("/", 1)[1][:-5] for path in fd.resources()
            if path.startswith(fd.ASSETS + "items/")}


def test_pot_and_mixer_share_all_recipes():
    for name in fd.COOK:
        pot = load(fd.DATA + f"recipe/cooking/{name}.json")
        mixer = load(fd.DATA + f"recipe/mixing/{name}.json")
        assert pot == dict(mixer, type=fd.NS + "cooking")
        expected = {"id": fd.NS + name}
        if name == "dumplings":
            expected["count"] = 2
        assert pot["results"] == [expected]
        assert 0 < pot["processing_time"] <= 32767
        assert pot["ingredients"].count("minecraft:bowl") == int(name in fd.BOWLS)
    for name, slots, inputs, data in [("cooking_pot", 8, 7, 4), ("stove", 12, 6, 6)]:
        menu = load(fd.DATA + f"sunrise/menu/{name}.json")
        assert menu["slots"] == slots and menu["data_slots"] == data
        assert menu["inputs"] == list(range(inputs))
        assert menu["results"] == list(range(inputs, slots))


def test_survival_reachability_and_container_balance():
    have = set()
    steps = [([fd.NS + "organic_compost"], [fd.NS + "rich_soil"])]
    for path, data in fd.resources().items():
        if "/loot_table/" in path:
            block = path.split("/")[-1][:-5]
            if block.startswith("wild_"):
                entry = data["pools"][0]["entries"][0]
                assert entry["type"] == "minecraft:alternatives"
                sheared, normal = entry["children"]
                assert sheared["name"] == fd.NS + block
                assert sheared["condition"]["predicate"]["items"] == "minecraft:shears"
                have.add(normal["name"])
            elif block in fd.PLANTS.values():
                outputs = [pool["entries"][0]["name"] for pool in data["pools"]]
                seed = load(fd.DATA + f"sunrise/block/{block}.json")["block_item"]
                steps.append(([seed], outputs))
        if "/recipe/" not in path:
            continue
        kind = data["type"]
        if kind == "minecraft:crafting_shaped":
            args = list(data["key"].values())
        elif kind == "minecraft:smithing_transform":
            args = [data[k] for k in ("template", "base", "addition")]
        else:
            args = data.get("ingredients", [data.get("ingredient")])
        results = [v["id"] for v in data.get("results", [data.get("result")])]
        if kind in ("create:mixing", fd.NS + "cooking"):
            assert data["heat_requirement"] == "heated"
            assert len(args) <= 6
        if kind == fd.NS + "cooking":
            args = args + [fd.NS + "cooking_pot", fd.NS + "stove"]
        if kind == fd.NS + "cutting":
            args = args + [fd.NS + "cutting_board", fd.NS + "iron_knife"]
        if kind != "create:deploying":
            steps.append((args, results))
        for item in results:
            if not item.startswith(fd.NS) or item.removeprefix(fd.NS) not in fd.FOOD:
                continue
            parts = load(fd.DATA + "sunrise/item/" + item.split(":")[1] + ".json").get("components", {})
            if "minecraft:bowl" in args:
                assert args.count("minecraft:bowl") == 1
                assert parts["minecraft:use_remainder"] == {"id": "minecraft:bowl", "count": 1}
            else:
                assert "minecraft:use_remainder" not in parts
    for plate in fd.fd_feasts.PLATES:
        steps.append(([fd.NS + plate + "_block", "minecraft:bowl"], [fd.NS + plate]))
    items = playable_items()
    for _ in items:
        for args, results in steps:
            if all(key in have or key.startswith(("minecraft:", "#minecraft:", "kubache_drinks:")) for key in args):
                have.update(results)
    assert {i for i in have if i.startswith(fd.NS)} == {fd.NS + i for i in items}
    recipes = [tuple(sorted(Counter(fd.ingredients(row)).items())) for row in fd.COOK.values()]
    assert len(set(recipes)) == len(recipes)
