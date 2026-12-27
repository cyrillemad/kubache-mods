"""Replay the three filter scenes. A success needs both a clickable slot and visible corners."""

import argparse
import json
from pathlib import Path

import slot_filters as fixture
from test_slot_crate import changed, pixels


def signature(folder, key):
    frames = {step: pixels(folder / f"{key}-{step}.png") for step in fixture.STEPS}

    def title(frame):
        return sum(
            r > 225 and 165 < g < 240 and 85 < b < 150
            for x in range(355, 605)
            for y in range(337, 360)
            for r, g, b in [frame[x, y]]
        )

    def corners(frame):
        return [
            sum(min(frame[x, y]) > 199 for x in xs for y in ys)
            for xs in (range(420, 469), range(491, 540))
            for ys in (range(210, 260), range(280, 330))
        ]

    def bounds(frame):
        dots = [
            (x, y)
            for x in range(415, 545)
            for y in range(205, 335)
            if min(frame[x, y]) > 199
        ]
        if not dots:
            return None
        xs, ys = zip(*dots, strict=True)
        return min(xs), max(xs), min(ys), max(ys)

    empty = frames["empty"]
    return {
        "corners": corners(empty),
        "outline": [bounds(empty), bounds(frames["iron"])],
        "tips": [title(frames[s]) for s in fixture.STEPS],
        "set": changed(empty, frames["iron"], 458, 502, 251, 289),
        "passive": changed(frames["outside"], frames["passive"], 340, 450, 238, 306),
        "reset": changed(empty, frames["cleared"], 423, 537, 216, 320),
    }


def audit(folder):
    run = json.loads((folder / "run.json").read_text())
    if not run["ok"] or run["exit"] != 0:
        raise ValueError(f"{folder} incomplete")
    for filename, digest in run["captures"].items():
        fixture.ref.verify(folder / filename, digest)
    if run["variant"] != "java":
        fixture.audit(folder)
    return {key: signature(folder, key) for key in fixture.CASES}


def check(stats):
    if min(stats["corners"]) < 25:
        raise ValueError("Missing filter corner")
    empty, full = stats["outline"]
    if not full or full[1] - full[0] < 1.35 * (empty[1] - empty[0]):
        raise ValueError("Missing expansion for filled slot")
    if [n > 75 for n in stats["tips"]] != [False, True, True, False, True]:
        raise ValueError("Wrong tooltip visibility")
    if min(stats["set"], stats["passive"]) < 90 or stats["reset"] > 25:
        raise ValueError("Filter selection, passive display or clearing failed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for variant in ["java", "before", "after"]:
        parser.add_argument(variant, type=Path)
    args = parser.parse_args()
    reference = {}
    for name, folder in vars(args).items():
        stats = audit(folder)
        for block, result in stats.items():
            print(name, block, result)
            if name == "before":
                if max(result["corners"]) >= 25:
                    raise ValueError("Unexpected corners on the old build")
                continue
            check(result)
            if name == "java":
                reference[block] = result["outline"]
            else:
                for actual, expected in zip(
                    result["outline"], reference[block], strict=True
                ):
                    if any(
                        abs(a - b) > 2 for a, b in zip(actual, expected, strict=True)
                    ):
                        raise ValueError(f"{block} outline differs from Java")
    # The same control inputs must open and dismiss the extraction board.
    before, after = args.before, args.after
    for name in ("amount", "released"):
        a, b = (pixels(f / (name + ".png")) for f in (before, after))
        if changed(a, b, 251, 356, 238, 302) > 100:
            raise ValueError(f"Amount board changed in {name}")
    if (
        changed(
            pixels(after / "amount.png"),
            pixels(after / "released.png"),
            251,
            356,
            238,
            302,
        )
        < 2000
    ):
        raise ValueError("Amount board did not open or close")


if __name__ == "__main__":
    main()
