"""Compare the extension profile to its local pinned JARs without extracting game files."""
import argparse
import csv
import hashlib
import json
import tomllib
import zipfile
from collections import Counter, defaultdict
from pathlib import Path

PACK = Path(__file__).resolve().parent / "overlay/game/create-builtin"


def documents(root):
    return {p.relative_to(root).with_suffix("").as_posix(): json.loads(p.read_bytes())
            for p in root.rglob("*.json")}


def outputs(doc):
    values = doc.get("results", doc.get("result", doc.get("fluid", [])))
    for value in values if isinstance(values, list) else [values]:
        if isinstance(value, dict):
            value = value.get("basePredicate", value)
            value = value.get("id", value.get("item"))
        if isinstance(value, dict):
            value = value.get("id")
        if isinstance(value, str):
            yield value


def jar_files(pin, jars):
    path = jars / (pin["sha512"] + ".jar")
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha512").hexdigest() != pin["sha512"]:
            raise ValueError(f"Unexpected digest for {pin['id']}")
    prefix = f"data/{pin['id']}/recipe/"
    with zipfile.ZipFile(path) as archive:
        return {k[len(prefix):-5]: json.loads(archive.read(k)) for k in archive.namelist()
                if k.startswith(prefix) and k.endswith(".json")}


def condition(c):
    if c["type"] == "neoforge:not":
        return "not " + condition(c["value"])
    if c["type"] == "neoforge:mod_loaded":
        return "mod " + c["modid"]
    if c["type"] == "neoforge:tag_empty":
        return "empty " + c["tag"]
    raise ValueError(c["type"])


def audit(engine, jars, out):
    out.mkdir(exist_ok=True, parents=True)
    data = engine / "mods/create-sunrise/create/data"
    pins = tomllib.loads(PACK.with_suffix(".toml").read_text(encoding="utf-8"))["jar"]
    originals = {p["id"]: jar_files(p, jars) for p in pins}
    create = documents(data / "create/recipe")
    extra = PACK / "data/farmersdelight"
    fd = documents(extra / "recipe")
    items = {"farmersdelight:" + key for key in documents(extra / "sunrise/item")}
    items.update("farmersdelight:" + key for key, block in documents(extra / "sunrise/block").items()
                 if block.get("item") is True)
    by_result = defaultdict(list)
    for key, doc in fd.items():
        by_result[frozenset(outputs(doc))].append(key)
    counts = Counter()
    providers = defaultdict(set)
    for folder in (data, PACK / "data"):
        for path in folder.glob("*/tags/item/**/*.json"):
            rel = path.relative_to(folder)
            providers[rel.parts[0] + ":" + "/".join(rel.parts[3:])[:-5]].add("pack")
    for pin in pins:
        if not pin.get("data", True):
            continue
        with zipfile.ZipFile(jars / (pin["sha512"] + ".jar")) as jar:
            for name in jar.namelist():
                parts = name.split("/")
                if name.startswith("data/") and parts[2:4] == ["tags", "item"] and name.endswith(".json"):
                    providers[parts[1] + ":" + "/".join(parts[4:])[:-5]].add(pin["id"])
    active = {pin["id"] for pin in pins} | {"minecraft"}
    with (out / "create-conditions.csv").open("w", encoding="utf-8", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow(["recipe", "conditions", "results", "review"])
        for key, doc in sorted(originals["create"].items()):
            if not any(c.get("modid") == "create_horizon_left_out"
                       for c in create[key].get("neoforge:conditions", [])):
                continue
            conditions = [condition(c) for c in doc["neoforge:conditions"]]
            counts["tag" if any("empty " in c for c in conditions) else "mod"] += 1
            review = []
            for rule in conditions:
                if rule.startswith("not empty "):
                    tag = rule.removeprefix("not empty ")
                    review.append("tag file present" if providers[tag] else "no profile tag file")
                elif rule.startswith("mod "):
                    candidate = "integration/create/" + key.split("/")[0] + "/" + key.split("/")[-1]
                    if (rule == "mod farmersdelight" and candidate in fd
                            and fd[candidate]["type"] == doc["type"]
                            and set(outputs(fd[candidate])) == set(outputs(doc))):
                        review.append("extension candidate " + candidate)
                    else:
                        review.append("check port" if rule[4:] in active else "absent mod")
                else:
                    review.append("manual review")
            writer.writerow([key, " AND ".join(conditions), " ".join(outputs(doc)), " AND ".join(review)])
    with (out / "farmers-delight.csv").open("w", encoding="utf-8", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow(["recipe", "type", "outputs", "unlisted_fd_items", "coverage", "candidate_paths", "same_type_paths"])
        for key, doc in sorted(originals["farmersdelight"].items()):
            ids = set(outputs(doc))
            missing = {i for i in ids if i.startswith("farmersdelight:")} - items
            paths = by_result[frozenset(ids)] if ids else []
            status = ("external_integration" if doc["type"].startswith("immersiveengineering:")
                      else "dynamic" if not ids else "same_path_and_outputs" if key in paths
                      else "other_path" if paths else "no_matching_outputs")
            counts[status] += 1
            writer.writerow([key, doc["type"], " ".join(sorted(ids)), " ".join(sorted(missing)),
                             status, " ".join(sorted(paths)),
                             " ".join(sorted(k for k in paths if fd[k]["type"] == doc["type"]))])
    print("Ported recipe files", len(create), len(fd))
    print(dict(counts))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("engine", "jars", "out"):
        parser.add_argument("--" + name, type=Path, required=True)
    audit(**vars(parser.parse_args()))
