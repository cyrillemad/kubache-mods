"""Placed feasts use the models in the external Farmer's Delight jar."""
NS = "farmersdelight:"
DATA = "data/farmersdelight/"
ASSETS = "assets/farmersdelight/"
MEDLEY = "rice_roll_medley"
PUMPKIN = "stuffed_pumpkin"
PLATES = ("roast_chicken", "shepherds_pie", "honey_glazed_ham", "gleaming_salad", PUMPKIN)
CRAFT = {
    "roast_chicken_block": (1, "onion egg bread carrot cooked_chicken baked_potato carrot bowl baked_potato"),
    "shepherds_pie_block": (1, "baked_potato milk_bucket baked_potato cooked_mutton cooked_mutton cooked_mutton onion bowl onion"),
    "honey_glazed_ham_block": (1, "sweet_berries honey_bottle sweet_berries sweet_berries cooked_porkchop sweet_berries cooked_rice bowl cooked_rice"),
    "gleaming_salad_block": (1, "glow_berries honey_bottle glow_berries tomato golden_carrot beetroot cabbage bowl cabbage"),
    "rice_roll_medley_block": (1, "kelp_roll_slice kelp_roll_slice kelp_roll_slice salmon_roll salmon_roll salmon_roll cod_roll bowl cod_roll"),
}
COOK = {"stuffed_pumpkin_block": "pumpkin rice onion brown_mushroom sweet_berries carrot"}


def labels(locale):
    if locale == "ru_ru":
        return {"kubache.feast.bowl": "Возьмите пустую миску",
                "kubache.browser.fd_serving": "Раздача порций",
                "block.farmersdelight.roast_chicken_block": "Запечённая курица",
                "item.farmersdelight.roast_chicken": "Порция запечённой курицы"}
    return {"kubache.feast.bowl": "Hold an empty bowl",
            "kubache.browser.fd_serving": "Serving a feast"}


def resources():
    out = {}
    blocks = []
    for name in (*PLATES, MEDLEY):
        block = name + "_block"
        blocks.append(NS + block)
        count = 8 if name == MEDLEY else 4
        low = 1 if name == PUMPKIN else 0
        levels = [str(n) for n in range(low, count + 1)]
        out[DATA + f"sunrise/block/{block}.json"] = {
            "template": "minecraft:gray_glazed_terracotta", "item": True,
            "properties": {"hardness": .5, "explosion_resistance": .5,
                           "sounds": "minecraft:oak_planks",
                           "occludes": False},
            "state_properties": {"servings": {"type": "enum", "values": levels}},
            "default_state": {"servings": str(count)},
            "shapes": {"default": [[.0625, 0, .0625, .9375, .8125 if name == PUMPKIN else .5, .9375]]},
        }
        out[ASSETS + f"items/{block}.json"] = {"model": {"type": "minecraft:model", "model": NS + "item/" + block}}
        variants = {}
        pools = []
        for n in range(low, count + 1):
            suffix = f"stage{count - n}" if n else "leftovers"
            for i, face in enumerate(("north", "east", "south", "west")):
                variants[f"facing={face},servings={n}"] = {"model": NS + "block/" + block + "_" + suffix, "y": i * 90}
            # Only a completely untouched feast can be placed again.
            if n == count or name != PUMPKIN:
                drop = NS + block if n == count else "minecraft:bowl"
                pools.append({"rolls": 1, "entries": [{"type": "minecraft:item", "name": drop}],
                              "condition": {"type": "minecraft:match_block", "blocks": NS + block,
                                            "state": {"servings": str(n)}}})
        out[ASSETS + f"blockstates/{block}.json"] = {"variants": variants}
        out[DATA + f"loot_table/blocks/{block}.json"] = {
            "type": "minecraft:block", "modifier": {"type": "minecraft:explosion_decay"}, "pools": pools,
        }
    for kind in ("item", "block"):
        out[DATA + f"tags/{kind}/feasts.json"] = {"values": blocks}
    out[DATA + "recipe/crafting/kelp_roll.json"] = {
        "type": "minecraft:crafting_shaped", "category": "food", "pattern": ["RXR", "###"],
        "key": {"R": NS + "cooked_rice", "X": "minecraft:carrot", "#": "minecraft:dried_kelp"},
        "result": {"id": NS + "kelp_roll", "count": 1},
    }
    return out
