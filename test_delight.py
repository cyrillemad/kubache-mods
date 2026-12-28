"""Regression checks for the native kitchen, board, and Create integrations."""
import unittest

from audit_recipes import PACK, documents


class Delight(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = PACK / "data/farmersdelight"
        cls.items = documents(root / "sunrise/item")
        cls.recipes = documents(root / "recipe")
        cls.models = documents(PACK / "assets/farmersdelight/items")
        cls.block_items = {key for key, block in documents(root / "sunrise/block").items()
                           if block.get("item") is True}

    def test_native_ingredients_have_items(self):
        for key, doc in self.recipes.items():
            if doc["type"] not in ("farmersdelight:cooking", "farmersdelight:cutting"):
                continue
            with self.subTest(key=key):
                for arg in doc["ingredients"] + [r["id"] for r in doc["results"]]:
                    for value in arg if isinstance(arg, list) else [arg]:
                        if value.startswith("farmersdelight:"):
                            name = value.split(":")[1]
                            if name not in self.block_items:
                                self.assertIn(name, self.items)
                                self.assertIn(name, self.models)

    def test_board(self):
        for key, doc in self.recipes.items():
            if doc["type"] != "farmersdelight:cutting":
                continue
            with self.subTest(key=key):
                self.assertEqual(len(doc["ingredients"]), 1)
                self.assertTrue(doc["results"])
                for result in doc["results"]:
                    self.assertTrue(1 <= result["count"] <= 64)
                    self.assertTrue(0 <= result.get("chance", 1) <= 1)
        self.assertEqual(self.recipes["cutting/oak_log"]["tool"], "#minecraft:axes")
        self.assertEqual(self.recipes["cutting/gravel"]["results"][1]["chance"], 0.1)
        self.assertEqual(self.recipes["salvaging/oak_furniture"]["results"][0]["chance"], 0.75)
        self.assertEqual(self.recipes["cutting/beef"]["results"][0]["count"], 2)

    def test_storage_round_trips(self):
        for crop, container, unpack in [
            ("tomato", "tomato_crate", "tomato"),
            ("cabbage", "cabbage_crate", "cabbage"),
            ("onion", "onion_crate", "onion"),
            ("rice", "rice_bag", "rice_from_bag"),
            ("straw", "straw_bale", "straw"),
            ("rice_panicle", "rice_bale", "rice_panicle"),
        ]:
            with self.subTest(container=container):
                pack = self.recipes[container]
                self.assertIn(container, self.block_items)
                self.assertEqual(pack["key"]["#"], "farmersdelight:" + crop)
                count = "".join(pack["pattern"]).count("#")
                self.assertEqual(self.recipes[unpack]["ingredients"], [pack["result"]["id"]])
                self.assertEqual(self.recipes[unpack]["result"],
                                 {"id": "farmersdelight:" + crop, "count": count})

    def test_pot(self):
        self.assertEqual(self.recipes["cooking/tomato_sauce"]["ingredients"],
                         ["farmersdelight:tomato"] * 2 + ["minecraft:bowl"])
        self.assertEqual(self.recipes["cooking/dumplings"]["results"][0]["count"], 2)
        for key, doc in self.recipes.items():
            if doc["type"] == "farmersdelight:cooking":
                with self.subTest(key=key):
                    self.assertEqual(len(doc["results"]), 1)
                    self.assertLessEqual(len(doc["ingredients"]), 6)
                    self.assertGreater(doc["processing_time"], 0)
                    self.assertTrue(all(isinstance(i, str) for i in doc["ingredients"]))

    def test_milk_conservation_and_haunting(self):
        key = "integration/create/"
        fill = self.recipes[key + "filling/milk_bottle"]
        drain = self.recipes[key + "emptying/milk_bottle"]
        self.assertEqual(fill["ingredients"][1]["amount"], 250)
        self.assertEqual(drain["results"][1], {"id": "minecraft:milk", "amount": 250})
        self.assertEqual(drain["ingredients"], [fill["results"][0]["id"]])
        self.assertEqual(drain["results"][0]["id"], fill["ingredients"][0])
        self.assertEqual(self.recipes["milk_bottle"]["result"]["count"], 4)
        self.assertEqual(self.recipes[key + "haunting/rotten_tomato"]["results"][0]["id"],
                         "farmersdelight:rotten_tomato")


if __name__ == "__main__":
    unittest.main()
