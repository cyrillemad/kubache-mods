"""Isolated Creative Crate comparison. Reuses REF-01 assets and launcher."""

import argparse
import json
import tempfile
from pathlib import Path

import ref01 as ref

FRAMES = ("outside", "empty", "iron", "passive", "cleared")


def scene(c, folder):
    c("wait-for", "loaded", "--timeout", 240)
    for cmd in ref.SETTINGS:
        c.cmd(cmd)
    c.cmd("tp @s 0.5 181 -1.5 0 0")
    c("wait", 12)
    c.cmd("fill -6 179 -6 6 179 3 minecraft:smooth_stone")
    c.cmd("gamemode creative")
    c.cmd("setblock 0 180 -2 minecraft:smooth_stone")
    ref.arrive(c, 0.5, 181, -1.5)
    c.cmd("give @s minecraft:iron_ingot 16")
    c("select", 1)
    c.cmd("setblock 0 180 0 create:creative_crate")
    c("wait", 20)
    for name in FRAMES:
        off = name in ("outside", "passive")
        c("look-at", 0.15 if off else 0.5, 180.875, 0.5)
        c("wait", 12)
        if name in ("iron", "cleared"):
            if name == "cleared":
                c("select", 2)
                c("wait", 8)
            c("mouse", "right", "click")
            c("wait", 20)
        state = {
            "hit": c("looking-at"),
            "block": c("block", 0, 180, 0),
            "state": c("state"),
        }
        ref.save(folder / (name + ".json"), state)
        print(name, str(state["hit"])[:200], flush=True)
        c("screenshot", folder / (name + ".png"))


def audit(folder):
    for frame in FRAMES:
        data = json.loads((folder / (frame + ".json")).read_text())
        hit = data["hit"]["block"]
        target_x = 0.15 if frame in ("outside", "passive") else 0.5
        held = (data["state"]["held"] or {}).get("item")
        if (
            data["block"]["block"] != "create:creative_crate"
            or hit["pos"] != [0, 180, 0]
            or hit["face"] != "up"
            or abs(hit["point"][0] - target_x) > 0.01
            or abs(hit["point"][2] - 0.5) > 0.01
            or data["state"]["world"] != "ref01"
            or held != (None if frame == "cleared" else "minecraft:iron_ingot")
        ):
            raise ValueError(f"{frame}: wrong block, aim or held item")
    return "crate"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=["java", "base", "preview", "candidate"])
    target = parser.parse_args().target
    lock = json.loads(ref.LOCK.read_text("utf-8"))
    folder = Path(tempfile.mkdtemp(prefix="crate-", dir=ref.LAB))
    print(folder, flush=True)
    with ref.bench_lock("crate " + target, mode="shared", game=True):
        if target == "java":
            ref.java_reference(folder, lock, crate=True)
        else:
            if target == "candidate":
                ref.BINS[target] = ref.BINS["preview"]
                lock["windows"][target] = ref.digest(ref.BINS[target])
            ref.native(
                folder, target, lock, play=scene, inspect=audit, frames=len(FRAMES)
            )


if __name__ == "__main__":
    main()
