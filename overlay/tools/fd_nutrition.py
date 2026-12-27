"""Meal effects for the native Farmer's Delight overlay.

Preserve the two meal groups of Farmer's Delight 1.19, with 1.21 FoodValues
durations. Onion soup joins the other soups. The pinned jar supplies icons.
"""

# Seconds. Only complete dishes grant effects, never their cooking inputs.
COMFORT = {
    "cooked_rice": 30,
    "beef_stew": 180, "vegetable_soup": 180, "fish_stew": 180, "onion_soup": 180,
    "chicken_soup": 180, "fried_rice": 180,
    "pumpkin_soup": 300, "baked_cod_stew": 300, "noodle_soup": 300,
}
NOURISHMENT = {
    "roast_chicken": 300, "stuffed_pumpkin": 300, "shepherds_pie": 300,
    "honey_glazed_ham": 300, "gleaming_salad": 300,
    "ratatouille": 60,
    "mushroom_rice": 180, "grilled_salmon": 180, "pasta_with_meatballs": 180,
    "pasta_with_mutton_chop": 180, "vegetable_noodles": 300,
}
EFFECTS = {"comfort": COMFORT, "nourishment": NOURISHMENT}


def resources():
    return {
        f"data/farmersdelight/sunrise/mob_effect/{key}.json": {
            "category": "beneficial", "color": color,
        }
        for key, color in (("comfort", 14545909), ("nourishment", 0xF3B300))
    }


def labels(locale):
    text = {
        "en_us": {
            "comfort": "Comfort", "nourishment": "Nourishment",
            "comfort.heal": "Heals half a heart every 4 s without saturation.",
            "comfort.pause": "Pauses during Regeneration.",
            "nourishment.save": "Prevents hunger loss except during fast healing.",
            "nourishment.eat": "You can eat even when full.",
        },
        "ru_ru": {
            "comfort": "Комфорт", "nourishment": "Питательность",
            "comfort.heal": "Без насыщения возвращает полсердца за 4 с.",
            "comfort.pause": "Во время регенерации не действует.",
            "nourishment.save": "Голод расходуется только при быстром лечении.",
            "nourishment.eat": "Можно есть даже при полной сытости.",
        },
    }
    return {"effect.farmersdelight." + key: value for key, value in text[locale].items()}


def apply(name, parts):
    """Attach the effect to the completed consumption, preserving the bowl."""
    for effect, foods in EFFECTS.items():
        if name in foods:
            action = parts["minecraft:consumable"]
            action.setdefault("on_consume_effects", []).append({
                "type": "minecraft:apply_effects",
                "effects": [{
                    "id": "farmersdelight:" + effect, "duration": foods[name] * 20,
                    "amplifier": 0, "ambient": False, "show_particles": False, "show_icon": True,
                }],
                "probability": 1.0,
            })
