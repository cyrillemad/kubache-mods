"""Pot, stove and recipes shared with the industrial kitchen."""
NS = "farmersdelight:"
DATA = "data/farmersdelight/"
ASSETS = "assets/farmersdelight/"


def labels(locale):
    ru = locale == "ru_ru"
    return {
        "kubache.browser.fd_cooking": "Варка в кастрюле" if ru else "Cooking pot",
        "kubache.browser.fd_frying": "Жарка на плите" if ru else "Stove",
        "kubache.browser.fd_cutting": "Разделка" if ru else "Cutting board",
        "kubache.kitchen.bowl": "Поставьте миску" if ru else "Insert a bowl",
        "kubache.kitchen.heat": "Нужен нагрев снизу" if ru else "Heat from below",
        "kubache.kitchen.full": "Заберите блюдо" if ru else "Take the meal",
        "kubache.kitchen.ready": "Блюдо готово" if ru else "Ready to serve",
        "kubache.kitchen.cooking": "Готовится" if ru else "Cooking",
        "kubache.kitchen.empty": "До 6 ингредиентов" if ru else "Up to 6 ingredients",
    }


def resources(meals, cuts):
    out = {}
    for name in ("cooking_pot", "stove"):
        pot = name == "cooking_pot"
        block = NS + name
        declaration = {
            "template": "minecraft:gray_glazed_terracotta",
            "item": True,
            "properties": {"hardness": 2.0, "explosion_resistance": 3.5,
                           "sounds": "minecraft:iron_block" if pot else "minecraft:bricks"},
        }
        if pot:
            declaration["shapes"] = {"default": [[.125, 0, .125, .875, .625, .875]]}
            declaration["properties"]["occludes"] = False
        else:
            declaration["properties"]["light"] = 13
        out[DATA + f"sunrise/block/{name}.json"] = declaration
        out[ASSETS + f"items/{name}.json"] = {"model": {"type": "minecraft:model", "model": NS + "item/" + name}}
        out[ASSETS + f"blockstates/{name}.json"] = {"variants": {
            "facing=" + face: {"model": NS + "block/" + ("cooking_pot_tray" if pot else "stove_on"), "y": i * 90}
            for i, face in enumerate(("north", "east", "south", "west"))
        }}
        out[DATA + f"loot_table/blocks/{name}.json"] = {
            "type": "minecraft:block", "modifier": {"type": "minecraft:explosion_decay"},
            "pools": [{"rolls": 1, "entries": [{"type": "minecraft:item", "name": block}]}],
        }
        out[DATA + f"sunrise/menu/{name}.json"] = {
            "slots": 8 if pot else 12, "player_inventory": True,
            "inputs": list(range(7 if pot else 6)),
            "results": [7] if pot else list(range(6, 12)), "data_slots": 4 if pot else 6,
        }
        out[DATA + f"recipe/crafting/{name}.json"] = {
            "type": "minecraft:crafting_shaped", "category": "misc",
            "pattern": ["bSb", "iWi", "iii"] if pot else ["iii", "B B", "BCB"],
            "key": {"i": "minecraft:iron_ingot", **(
                {"S": "minecraft:wooden_shovel", "W": "minecraft:water_bucket", "b": "minecraft:brick"} if pot else
                {"B": "minecraft:bricks", "C": "minecraft:campfire"}
            )},
            "result": {"id": block, "count": 1},
        }
    for name, recipe in meals.items():
        out[DATA + f"recipe/cooking/{name}.json"] = {**recipe, "type": NS + "cooking"}
    # A deployer uses the same inputs and yields. It wears its knife normally.
    for source, drops in cuts.items():
        name = source.split(":")[1]
        out[DATA + f"recipe/deploying/cut_{name}.json"] = {
            "type": "create:deploying", "ingredients": [source, "#farmersdelight:knives"],
            "results": [{"id": item, "count": count} for item, count in drops],
        }
    return out
