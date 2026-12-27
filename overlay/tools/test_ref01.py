"""Replay REF-01 assertions and negative controls without launching a game."""

import argparse
import json
import shutil
import tempfile
from pathlib import Path

from ref01 import LOCK, audit, check_frame, verify


def check_run(job):
    lock = json.loads(LOCK.read_text(encoding="utf-8"))
    src = json.loads((job / "source.json").read_text(encoding="utf-8"))
    verify(job / "versions.json", src["lock_sha256"])
    if json.loads((job / "versions.json").read_text(encoding="utf-8")) != lock:
        raise ValueError("This runner expects a different reference lock")
    summary = json.loads((job / "summary.json").read_text(encoding="utf-8"))
    for name in ("java", "base", "preview"):
        path = job / name
        record = json.loads((path / "run.json").read_text(encoding="utf-8"))
        if record["variant"] != name or record["exit"] != 0 or not record["ok"]:
            raise ValueError(f"{name}: unsuccessful run")
        if name == "java":
            if (
                record["revision"] != lock["java"]["revision"]
                or record["create_sha256"] != lock["java"]["files"]["create.jar"][1]
            ):
                raise ValueError("Wrong Java build")
        else:
            for field, key in (
                ("exe_sha256", name),
                ("mod_sha256", "mod"),
                ("ctl_sha256", "ctl"),
                ("resource_manifest_sha256", "resources"),
            ):
                if record[field] != lock["windows"][key]:
                    raise ValueError(f"{name}: wrong {key}")
        for label in ("left", "right"):
            verify(path / f"{label}.png", record["captures"][f"{label}.png"])
        measured = audit(path, name == "java")
        if measured != summary[name] or measured != record["scene"]:
            raise ValueError(f"{name}: inconsistent measurement")
        print(name, "PASS", [v["span_px"] for v in measured.values()])
    negative_controls(job / "java")


def negative_controls(reference):
    with tempfile.TemporaryDirectory() as temp:
        path = Path(temp)

        def rejects(error):
            try:
                check_frame(path, "left", True)
            except ValueError as ex:
                if error in str(ex):
                    print("Rejected", error)
                    return
                raise
            raise AssertionError(f"Missed negative control: {error}")

        shutil.copyfile(reference / "left.json", path / "left.json")
        shutil.copyfile(reference / "right.png", path / "left.png")
        rejects("Wrong silhouette")
        shutil.copyfile(reference / "left.png", path / "left.png")
        state = json.loads((path / "left.json").read_text())
        state["flying"] = True
        (path / "left.json").write_text(json.dumps(state))
        rejects("Wrong player state")
        state.update(flying=False, hit=[0.5, 181.5, 0.3125])
        (path / "left.json").write_text(json.dumps(state))
        rejects("Camera or crosshair drift")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("job", type=Path)
    check_run(parser.parse_args().job)
