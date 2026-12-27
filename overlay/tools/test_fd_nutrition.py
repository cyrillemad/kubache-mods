"""Only prepared Farmer's Delight meals grant these two native effects."""
import tomllib
import zipfile

import pytest

import farmers_delight as fd
import fd_nutrition as nutrition


@pytest.mark.parametrize("name,effect,seconds", [
    ("cooked_rice", "comfort", 30),
    ("onion_soup", "comfort", 180),
    ("noodle_soup", "comfort", 300),
    ("ratatouille", "nourishment", 60),
    ("pasta_with_meatballs", "nourishment", 180),
    ("vegetable_noodles", "nourishment", 300),
])
def test_meal_applies_one_effect_and_returns_one_bowl(name, effect, seconds):
    parts = {"minecraft:consumable": {"animation": "eat"},
             "minecraft:use_remainder": {"id": "minecraft:bowl", "count": 1}}
    nutrition.apply(name, parts)
    assert parts["minecraft:use_remainder"] == {"id": "minecraft:bowl", "count": 1}
    consume = parts["minecraft:consumable"]
    assert consume["animation"] == "eat"
    action, = consume["on_consume_effects"]
    assert action["type"] == "minecraft:apply_effects" and action["probability"] == 1
    entry, = action["effects"]
    assert entry == {
        "id": "farmersdelight:" + effect, "duration": seconds * 20,
        "amplifier": 0, "ambient": False, "show_icon": True, "show_particles": False,
    }


def test_only_meals_receive_effects_and_never_both():
    assert not nutrition.COMFORT.keys() & nutrition.NOURISHMENT.keys()
    foods = nutrition.COMFORT.keys() | nutrition.NOURISHMENT.keys()
    assert foods <= fd.FOOD.keys()
    assert foods <= fd.BOWLS
    for name in fd.ITEMS - foods:
        parts = {}
        nutrition.apply(name, parts)
        assert not parts


def test_native_effect_resource_and_translations():
    resources = nutrition.resources()
    for name in ("comfort", "nourishment"):
        effect = resources[f"data/farmersdelight/sunrise/mob_effect/{name}.json"]
        assert effect["category"] == "beneficial" and 0 <= effect["color"] <= 0xFFFFFF
    ru, en = nutrition.labels("ru_ru"), nutrition.labels("en_us")
    assert ru.keys() == en.keys()
    assert ru["effect.farmersdelight.comfort"] == "Комфорт"
    assert ru["effect.farmersdelight.nourishment"] == "Питательность"
    for prefix in ("comfort", "nourishment"):
        assert sum(k.startswith(f"effect.farmersdelight.{prefix}.") for k in ru) == 2


def test_effect_icons_are_supplied_by_the_pinned_jar():
    manifest = tomllib.loads(fd.PACK.with_suffix(".toml").read_text(encoding="utf-8"))
    jar, = (j for j in manifest["jar"] if j["id"] == "farmersdelight")
    path = fd.PACK.parents[1] / ".local/home/jars" / (jar["sha512"] + ".jar")
    if not path.is_file():
        pytest.skip("External Farmer's Delight jar unavailable")
    with zipfile.ZipFile(path) as assets:
        for name in nutrition.EFFECTS:
            assert f"assets/farmersdelight/textures/mob_effect/{name}.png" in assets.NameToInfo


def test_generated_items_reference_registered_native_effects():
    pack = fd.resources()
    for path, value in nutrition.resources().items():
        assert pack[path] == value
    for name, durations in nutrition.EFFECTS.items():
        for meal, seconds in durations.items():
            item = pack[f"data/farmersdelight/sunrise/item/{meal}.json"]
            parts = item["components"]
            action, = parts["minecraft:consumable"]["on_consume_effects"]
            entry, = action["effects"]
            assert entry["id"] == "farmersdelight:" + name
            assert entry["duration"] == seconds * 20
            assert parts["minecraft:use_remainder"] == {"id": "minecraft:bowl", "count": 1}
            assert parts["minecraft:food"]["nutrition"] == fd.FOOD[meal][0]
    for locale in ("en_us", "ru_ru"):
        lang = pack[f"assets/farmersdelight/lang/{locale}.json"]
        assert nutrition.labels(locale).items() <= lang.items()
