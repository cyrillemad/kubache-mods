"""Native declarations for Farmer's Delight compost, rich soil and tilled soil.

The main Farmer's Delight generator owns writing and verifying this overlay.
"""

NS = "farmersdelight:"
DATA = "data/farmersdelight/"
ASSETS = "assets/farmersdelight/"
COMPOST = "organic_compost"
SOIL = "rich_soil"
FIELD = "rich_soil_farmland"


def resources():
    files = {}
    for name in (COMPOST, SOIL, FIELD):
        item = SOIL if name == FIELD else name
        # A path has the 15/16 surface of farmland and no vanilla fall/trample
        # callback. The moisture states and their random ticks belong to us.
        block = {
            "template": "minecraft:dirt_path" if name == FIELD else "minecraft:dirt",
            "item": False,
            "block_item": NS + item,
            "properties": {"random_ticks": True},
        }
        if name != FIELD:
            files[DATA + f"sunrise/item/{name}.json"] = {
                "template": "minecraft:dirt", "block": NS + name,
            }
            files[ASSETS + f"items/{name}.json"] = {
                "model": {"type": "minecraft:model", "model": NS + "item/" + name},
            }
        if name == SOIL:
            variants = {"": {"model": NS + "block/" + SOIL}}
        else:
            prop = "composting" if name == COMPOST else "moisture"
            levels = [str(n) for n in range(8)]
            block["state_properties"] = {prop: {"type": "enum", "values": levels}}
            block["default_state"] = {prop: "0"}
            variants = {}
            for n in range(8):
                if name == COMPOST:
                    model = f"{COMPOST}_stage{n // 2}"
                else:
                    model = FIELD + ("_moist" if n == 7 else "")
                variants[f"{prop}={n}"] = {"model": NS + "block/" + model}
        files[DATA + f"sunrise/block/{name}.json"] = block
        files[ASSETS + f"blockstates/{name}.json"] = {"variants": variants}
        files[DATA + f"loot_table/blocks/{name}.json"] = {
            "type": "minecraft:block", "modifier": {"type": "minecraft:explosion_decay"},
            "pools": [{"rolls": 1, "entries": [{"type": "minecraft:item", "name": NS + item}]}],
        }
    files[DATA + "recipe/crafting/organic_compost_from_rotten_flesh.json"] = {
        "type": "minecraft:crafting_shapeless", "category": "building",
        "ingredients": ["minecraft:dirt"] + ["minecraft:rotten_flesh"] * 2
                       + [NS + "straw"] * 2 + ["minecraft:bone_meal"] * 4,
        "result": {"id": NS + COMPOST, "count": 1},
    }
    for tag, names in {
        "dirt": [SOIL], "supports_crops": [FIELD], "grows_crops": [FIELD],
        "mineable/shovel": [COMPOST, SOIL, FIELD],
    }.items():
        files[f"data/minecraft/tags/block/{tag}.json"] = {"values": [NS + n for n in names]}
    return files
