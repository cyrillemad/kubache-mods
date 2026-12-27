"""Replay SLOT-01 visuals on fixed 960 x 540 captures, including the broken control."""

import argparse
import json
from pathlib import Path

import slot_crate as fixture
from PIL import Image


def pixels(path):
    with Image.open(path) as image:
        if image.size != (960, 540):
            raise ValueError(f"{path}: wrong resolution")
        return image.convert("RGB").load()


def changed(a, b, x0, x1, y0, y1):
    return sum(
        max(abs(i - j) for i, j in zip(a[x, y], b[x, y], strict=True)) > 28
        for y in range(y0, y1)
        for x in range(x0, x1)
    )


def measure(folder):
    run = json.loads((folder / "run.json").read_text())
    if not run["ok"] or run["exit"] != 0:
        raise ValueError(f"{folder}: incomplete run")
    if run["variant"] != "java":
        fixture.audit(folder)
    frames = {}
    tips = {}
    for key in fixture.FRAMES:
        path = folder / f"{key}.png"
        fixture.ref.verify(path, run["captures"][path.name])
        frames[key] = p = pixels(path)
        # Gold title in the two-line tooltip, excluding chat, hotbar and toasts.
        tips[key] = sum(
            r > 227 and 165 < g < 240 and 85 < b < 150
            for y in range(330, 405)
            for x in range(360, 600)
            for r, g, b in [p[x, y]]
        )
    empty = frames["empty"]
    corners = sum(
        min(empty[x, y]) > 210 for y in range(242, 300) for x in range(440, 520)
    )
    return {
        "tips": tips,
        "corners": corners,
        "set": changed(empty, frames["iron"], 460, 500, 254, 286),
        "away": changed(frames["outside"], frames["passive"], 401, 462, 251, 297),
        "reset": changed(empty, frames["cleared"], 440, 520, 242, 300),
    }


def check(result):
    for name, count in result["tips"].items():
        if (count > 100) != (name in {"empty", "iron", "cleared"}):
            raise ValueError(f"Unexpected hover tip in {name}")
    if result["corners"] < 60:
        raise ValueError("Missing slot outline")
    if result["set"] < 100 or result["away"] < 100:
        raise ValueError("Missing item on the lid")
    if result["reset"] > 25:
        raise ValueError("Item still visible after clear")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("java", "before", "after"):
        parser.add_argument(key, type=Path)
    args = parser.parse_args()
    for name, folder in vars(args).items():
        result = measure(folder)
        print(name, result)
        if name == "before":
            try:
                check(result)
            except ValueError as exc:
                print("Negative control rejected:", exc)
                continue
            raise ValueError("The negative control unexpectedly passed")
        check(result)


if __name__ == "__main__":
    main()
