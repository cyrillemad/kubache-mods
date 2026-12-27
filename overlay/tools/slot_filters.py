"""Filter regression scenes for a funnel, a smart chute and a basin."""

import argparse
import json
import tempfile
from pathlib import Path

import ref01 as ref
import slot_crate

CASES = {
    "funnel": ("brass_funnel[facing=north,extracting=false]", 0.7625, 0.465625),
    "chute": ("smart_chute", 0.6875, 0.03125),
    "basin": ("basin", 0.75, -0.003125),
}
STEPS = ("outside", "empty", "iron", "passive", "cleared")
BEFORE = "e625255d7cef5ce939ca7e4da036118aa2eedc44c8408664863ac68fa43549e7"


def scene(c, folder):
    c("wait-for", "loaded", "--timeout", 240)
    for cmd in ref.SETTINGS:
        c.cmd(cmd)
    c.cmd("tp @s 0.5 180 -1.5 0 0")
    c("wait", 12)
    c.cmd("fill -6 179 -6 6 179 3 minecraft:smooth_stone")
    c.cmd("gamemode creative")
    ref.arrive(c, 0.5, 180, -1.5)
    c.cmd("give @s minecraft:iron_ingot 16")
    c.cmd("setblock 0 180 0 minecraft:smooth_stone")
    c.cmd("setblock 0 181 1 minecraft:barrel")
    for key, (kind, y, z) in CASES.items():
        c("select", 1)
        c.cmd(f"setblock 0 181 0 create:{kind}")
        c("wait", 15)
        for step in STEPS:
            name = key + "-" + step
            off = step in ("outside", "passive")
            c("look-at", 0.18 if off else 0.5, 181 + y, z)
            c("wait", 15)
            if step in ("iron", "cleared"):
                if step == "cleared":
                    c("select", 2)
                    c("wait", 6)
                c("mouse", "right", "click")
                c("wait", 18)
            hit = c("looking-at")["block"]
            ref.save(folder / (name + ".json"), {"hit": hit, "state": c("state")})
            print(name, hit and [hit["state"], hit["face"], hit["point"]], flush=True)
            c("screenshot", folder / (name + ".png"))
        if key == "chute":
            c.cmd("setblock 0 182 0 minecraft:barrel")
            c("wait", 15)
            c("mouse", "right", "down")
            try:
                c("wait", 16)
                c("screenshot", folder / "amount.png")
            finally:
                c("mouse", "right", "up")
            c("wait", 12)
            c("screenshot", folder / "released.png")
            c.cmd("setblock 0 182 0 air")
        c.cmd("setblock 0 181 0 air")
        c("wait", 5)


def audit(folder):
    for key, (kind, y, z) in CASES.items():
        for step in STEPS:
            name = key + "-" + step
            data = json.loads((folder / (name + ".json")).read_text())
            h = data["hit"]
            x = 0.18 if step in ("outside", "passive") else 0.5
            if (
                not h
                or h["block"] != "create:" + kind.split("[")[0]
                or h["pos"] != [0, 181, 0]
                or h["face"] != "north"
                or abs(h["point"][0] - x) > 0.02
                or abs(h["point"][1] - (181 + y)) > 0.02
                or abs(h["point"][2] - z) > 0.06
                or data["state"]["world"] != "ref01"
            ):
                raise ValueError(f"{name}: wrong target {h}")
            if (data["state"]["held"] or {}).get("item") != (
                None if step == "cleared" else "minecraft:iron_ingot"
            ):
                raise ValueError(f"{name}: wrong item")
    return "filters"


def with_crate(c, folder):
    scene(c, folder)
    c.cmd("clear @s")
    c.cmd("setblock 0 181 1 air")
    c.cmd("setblock 0 180 0 air")
    c.cmd("setblock 0 179 0 air")
    c("wait", 8)
    slot_crate.scene(c, folder)
    slot_crate.audit(folder)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=["java", "before", "after"])
    parser.add_argument(
        "--crate",
        action="store_true",
        help="Also replay the crate in the same native process",
    )
    args = parser.parse_args()
    target = args.target
    if args.crate and target == "java":
        parser.error("Use slot_crate.py java for the independent Java reference")
    lock = json.loads(ref.LOCK.read_text("utf-8"))
    folder = Path(tempfile.mkdtemp(prefix="filters-", dir=ref.LAB))
    print(folder, flush=True)
    with ref.bench_lock("filters " + target, mode="shared", game=True):
        if target == "java":
            ref.java_reference(folder, lock, filters=True)
        else:
            ref.BINS[target] = ref.BINS["preview"]
            lock["windows"][target] = (
                BEFORE if target == "before" else ref.digest(ref.BINS[target])
            )
            ref.native(
                folder,
                target,
                lock,
                play=with_crate if args.crate else scene,
                inspect=audit,
                frames=len(STEPS) * len(CASES)
                + 2
                + (len(slot_crate.FRAMES) if args.crate else 0),
            )


if __name__ == "__main__":
    main()
