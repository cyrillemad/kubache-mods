"""REF-01. Run isolated reference builds. No player profiles or live worlds."""

import argparse
import hashlib
import json
import math
import os
import shutil
import statistics
import subprocess as sp
import tempfile
import time
import zipfile
from pathlib import Path

from bench_gears import SETTINGS, Ctl, arrive
from benchlock import bench_lock
from jar_pins import create_pin, pins
from PIL import Image
from stage_create import stage_climate

ROOT = Path(__file__).resolve().parents[1]
LAB = ROOT / ".local/ref01"
CACHE = LAB / "cache"
BINS = {
    "base": ROOT / "core/target/release/kubache.exe",
    "preview": ROOT / ".local/preview-dev/debug/kubache.exe",
}
CTL = ROOT / "core/target/release/sunrise-ctl.exe"
MOD = ROOT / "mods/create-sunrise/create"
MANIFEST = ROOT / "game/create-builtin.toml"
RESOURCES = ROOT / ".local/resources"
LOCK = Path(__file__).with_name("ref01") / "versions.json"


def digest(path, algorithm="sha256"):
    with path.open("rb") as f:
        return hashlib.file_digest(f, algorithm).hexdigest()


def verify(path, expected, algorithm="sha256"):
    value = digest(path, algorithm)
    if value != expected:
        raise ValueError(f"{path.name}: {algorithm} {value}, expected {expected}")
    return value


def save(path, data):
    path.write_text(
        json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )


def code_state():
    result = {}
    for rel in (".", "mods/create-sunrise", "core"):

        def git(*args, rel=rel):
            return sp.check_output(["git", *args], cwd=ROOT / rel, stderr=sp.PIPE)

        diff = git(
            "diff", "--no-ext-diff", "--ignore-submodules=all", "--binary", "HEAD"
        )
        result[rel] = {
            "head": git("rev-parse", "HEAD").decode().strip(),
            "tracked_diff_sha256": hashlib.sha256(diff).hexdigest(),
        }
    return result


def stage(job, exe):
    # A private copy prevents a rebuild or stage_create from changing a running reference.
    binary = job / "bin" / "kubache.exe"
    binary.parent.mkdir()
    shutil.copyfile(exe, binary)
    mod = binary.parent / "sunrise-native-mods/create"
    mod.mkdir(parents=True)
    shutil.copyfile(MANIFEST, mod / "sunrise-mod.toml")
    for d in ("assets", "data"):
        shutil.copytree(MOD / d, mod / d)
    # A build with the climate mod exits without its folder; older builds never read it.
    stage_climate(binary.parent)
    return binary


def package_hash(mods):
    """The hash versions.json pins: of the Create package, the climate folder beside it left out."""
    return tree_hash(mods, skip="kubache_climate")


def tree_hash(folder, skip=None):
    h = hashlib.sha256()
    for p in sorted(folder.rglob("*")):
        if p.is_file() and p.relative_to(folder).parts[0] != skip:
            h.update(
                p.relative_to(folder).as_posix().encode()
                + b"\0"
                + bytes.fromhex(digest(p))
            )
    return h.hexdigest()


def native_jars(manifest=MANIFEST, jars_dir=None):
    """Every jar the manifest pins (Create and any addon), each checked: [(pin, path)]."""
    jars_dir = jars_dir or ROOT / ".local/home/jars"
    out = []
    for pin in pins(manifest):
        jar = jars_dir / (pin["sha512"] + ".jar")
        verify(jar, pin["sha512"], "sha512")
        out.append((pin, jar))
    return out


def check_frame(folder, name, java):
    """A fixed shaft scene only. Fail for a missing ghost or a reversed side."""
    data = json.loads((folder / f"{name}.json").read_text("utf-8"))
    if java:
        state = data
        if state["fov"] != 70:
            raise ValueError(f"Unexpected Java FOV {state['fov']}")
    else:
        block = data["looking_at"]["block"]
        if (
            data["world"] != "ref01"
            or data["gamemode"] != "creative"
            or block["pos"] != [0, 181, 0]
        ):
            raise ValueError("Wrong world, mode or target")
        state = {
            **data["player"],
            "held": data["held"]["item"],
            "block": block["block"],
            "hit": block["point"],
        }
    if (
        state["flying"]
        or state["held"] != "create:shaft"
        or state["block"] != "create:shaft"
    ):
        raise ValueError("Wrong player state")
    west = name == "left"  # label is the lower world X, which appears on screen right
    expected = [0.16652852 if west else 0.83346868, 181.505855, 0.3125]
    if not (
        math.dist(state["eye"], [0.5, 181.62, -3.5]) < 0.001
        and math.dist(state["hit"], expected) < 0.002
    ):
        raise ValueError("Camera or crosshair drift")
    with Image.open(folder / f"{name}.png") as im:
        if im.size != (960, 540):
            raise ValueError(f"Unexpected frame size {im.size}")

        def contrast(x):
            return im.getpixel((x, 230))[2] - im.getpixel((x, 270))[2]

        outline = [x for x in range(330, 630) if contrast(x) > 10]
        bounds = [394, 583] if west else [376, 565]
        if (
            not outline
            or abs(outline[0] - bounds[0]) > 2
            or abs(outline[-1] - bounds[1]) > 2
        ):
            raise ValueError(f"Wrong silhouette {name}: {outline[:1]} {outline[-1:]}")
        left, right = [
            statistics.median(contrast(i) for i in range(x - 12, x + 13))
            for x in (424, 534)
        ]
        ghost, solid = (right, left) if west else (left, right)
        if not 10 < ghost < solid - 15 or solid < 100:
            raise ValueError(
                f"Missing, opaque or reversed ghost {name}: {ghost} vs {solid}"
            )
    return {
        "hit": state["hit"],
        "eye": state["eye"],
        "flying": state["flying"],
        "screen_side": "right" if west else "left",
        "span_px": [outline[0], outline[-1]],
        "ghost_blue_delta": ghost,
        "shaft_blue_delta": solid,
    }


def audit(folder, java=False):
    return {name: check_frame(folder, name, java) for name in ("left", "right")}


def frozen_binary(variant, expected):
    # Freeze the original pair locally so a later build cannot silently replace either.
    dest = CACHE / "windows" / expected / "kubache.exe"
    if not dest.exists():
        verify(BINS[variant], expected)
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(BINS[variant], dest)
    verify(dest, expected)
    return dest


def scene(c, folder):
    c("wait-for", "loaded", "--timeout", 240)
    for cmd in SETTINGS:
        c.cmd(cmd)
    c.cmd("tp @s 0.5 180 -3.5 0 0")
    c("wait", 12)
    c.cmd("fill -6 179 -6 6 179 3 minecraft:smooth_stone")
    c.cmd("gamemode creative")
    arrive(c, 0.5, 180, -3.5)
    c.cmd("give @s create:shaft 16")
    c("select", 1)
    c.cmd("setblock 0 181 0 create:shaft[axis=x]")
    c("wait", 15)
    block = c("block", 0, 181, 0)
    if block.get("block") != "create:shaft":
        raise RuntimeError(f"Create shaft was not placed: {block}")
    save(folder / "block.json", block)
    for name, x in (("left", 0.15), ("right", 0.85)):
        c("look-at", x, 181.5, 0.5)
        c("wait", 18)
        state = c("state")
        save(folder / f"{name}.json", state)
        c("screenshot", folder / f"{name}.png")
        print(name, str(c("looking-at"))[:240], flush=True)


def native(job, variant, lock, *, play=scene, inspect=audit, frames=2):
    folder = job / variant
    folder.mkdir()
    started = time.monotonic()
    windows = lock["windows"]
    exe = frozen_binary(variant, windows[variant])
    jars = native_jars()
    pin = create_pin([p for p, _ in jars])
    if windows["base"] == windows["preview"]:
        raise RuntimeError("Both native paths point to the same build")
    if (
        pin["sha512"] != windows["jar_sha512"]
        or pin["version"] != windows["create_assets"]
    ):
        raise ValueError("Native Create JAR changed")
    binary = stage(folder, exe)
    exe_hash = verify(binary, lock["windows"][variant])
    home = folder / "home"
    (home / "jars").mkdir(parents=True)
    for _, jar in jars:
        shutil.copyfile(jar, home / "jars" / jar.name)
    env = dict(
        os.environ,
        SUNRISE_LAUNCHER_NO_SELF_UPDATE="1",
        SUNRISE_NO_AUDIO="1",
        SUNRISE_HOME=str(home),
        SUNRISE_LAUNCHER_HOME=str(folder / "launcher"),
        XDG_DATA_HOME=str(folder / "data"),
        XDG_CONFIG_HOME=str(folder / "config"),
    )
    sock = folder / "ctl.sock"
    c = Ctl(CTL, str(sock))
    (folder / "options.txt").write_text(
        "pauseOnLostFocus:false\nrenderDistance:4\nsimulationDistance:3\n"
        'tutorialStep:none\nrenderClouds:"false"\nmaxFps:60\n',
        encoding="utf-8",
    )
    args = [
        binary,
        "--offscreen",
        "--control",
        "--control-socket",
        sock,
        "--game-dir",
        folder,
        "--home",
        home,
        "--resources",
        RESOURCES,
        "--test-terrain",
        "--world",
        "ref01",
        "--seed",
        "1234",
        "--creative",
        "--render-distance",
        "4",
        "--width",
        "960",
        "--height",
        "540",
    ]
    record = {
        "variant": variant,
        "exe_sha256": exe_hash,
        "ctl_sha256": verify(CTL, windows["ctl"]),
        "mod_sha256": package_hash(binary.parent / "sunrise-native-mods"),
        "resource_manifest_sha256": verify(
            RESOURCES / "sunrise-resources.json", windows["resources"]
        ),
        "create": pin,
        "args": [str(a).replace(str(ROOT), ".") for a in args[1:]],
        "ok": False,
    }
    if record["mod_sha256"] != windows["mod"]:
        raise ValueError("Native package differs from reference")
    save(folder / "run.json", record)
    print("Launching", variant, exe_hash[:12], folder, flush=True)
    with (folder / "client.log").open("wb") as stream:
        process = sp.Popen(args, cwd=folder, env=env, stdout=stream, stderr=sp.STDOUT)
        record["pid"] = process.pid
        ready = False
        try:
            deadline = time.monotonic() + 420
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise RuntimeError(f"Startup failed: see {folder / 'client.log'}")
                try:
                    probe = sp.run(
                        c.base + ["status"],
                        capture_output=True,
                        check=False,
                        timeout=90,
                    )
                except sp.TimeoutExpired:
                    # The socket exists before a cold debug renderer answers.
                    continue
                if probe.returncode == 0:
                    ready = True
                    break
                time.sleep(0.5)
            if not ready:
                raise TimeoutError("Control endpoint unavailable")
            play(c, folder)
            record["scene"] = inspect(folder)
            record["captures"] = {p.name: digest(p) for p in folder.glob("*.png")}
            if len(record["captures"]) != frames:
                raise RuntimeError("Missing frames")
            record["ok"] = True
        finally:
            if ready and process.poll() is None:
                try:
                    sp.run(
                        c.base + ["quit"], capture_output=True, check=False, timeout=25
                    )
                except sp.TimeoutExpired:
                    pass
            try:
                process.wait(timeout=45)
            except sp.TimeoutExpired:
                process.terminate()
                process.wait(timeout=15)
            record["exit"] = process.returncode
            record["ok"] = record["ok"] and not process.returncode
            record["elapsed_s"] = round(time.monotonic() - started, 2)
            save(folder / "run.json", record)
    if not record["ok"]:
        raise RuntimeError(
            f"Client exit {process.returncode}, see {folder / 'client.log'}"
        )
    return record


def prepare_java(lock):
    CACHE.mkdir(parents=True, exist_ok=True)
    for name, (url, sha) in lock["files"].items():
        dest = CACHE / name
        if not dest.exists():
            part = dest.with_suffix(".part")
            sp.run(
                [
                    "curl.exe",
                    "--proto",
                    "=https",
                    "--proto-redir",
                    "=https",
                    "-fsSL",
                    "--max-time",
                    "300",
                    "--retry",
                    "2",
                    url,
                    "-o",
                    part,
                ],
                check=True,
            )
            verify(part, sha)
            part.replace(dest)
        verify(dest, sha)
    with zipfile.ZipFile(CACHE / "create.jar") as z:
        if (
            f"Git-Hash: {lock['revision']}"
            not in z.read("META-INF/MANIFEST.MF").decode().splitlines()
        ):
            raise ValueError("Create source revision mismatch")
        if (
            sorted(Path(n).name for n in z.namelist() if n.endswith(".jar"))
            != lock["embedded"]
        ):
            raise ValueError("Unexpected embedded dependencies")
    for archive, folder in (("jdk21.zip", "jdk"), ("gradle.zip", "gradle")):
        dest = CACHE / folder
        if not dest.exists():
            with zipfile.ZipFile(CACHE / archive) as z:
                z.extractall(dest)
    adapter = LOCK.parent / "adapter"
    stand = CACHE / ("stand-" + tree_hash(adapter)[:12])
    shutil.copytree(adapter, stand, dirs_exist_ok=True)
    return stand


def java_reference(job, lock, *, crate=False, filters=False):
    cfg = lock["java"]
    stand = prepare_java(cfg)
    d = job / "java"
    d.mkdir()
    (d / ".ref01-temporary").touch()
    if crate:
        (d / ".slot-crate").touch()
    if filters:
        (d / ".slot-filters").touch()
    (d / "mods").mkdir()
    shutil.copyfile(CACHE / "create.jar", d / "mods/create-1.21.1-6.0.11-338.jar")
    (d / "options.txt").write_text(
        "version:3955\nonboardAccessibility:false\nskipMultiplayerWarning:true\n"
        'pauseOnLostFocus:false\nrenderDistance:4\nsimulationDistance:5\nrenderClouds:"false"\n'
        "tutorialStep:none\nmaxFps:60\nsoundCategory_master:0.0\nguiScale:2\nenableVsync:false\n"
    )
    home = CACHE / "jdk/jdk-21.0.13.1+2"
    gradle = CACHE / "gradle/gradle-8.14.3/bin/gradle.bat"
    env = dict(
        os.environ,
        JAVA_HOME=str(home),
        GRADLE_USER_HOME=str(CACHE / "g"),
        PATH=str(home / "bin") + os.pathsep + os.environ["PATH"],
    )
    rec = {
        "variant": "java",
        "ok": False,
        "revision": cfg["revision"],
        "neoforge": cfg["neoforge"],
        "embedded": cfg["embedded"],
        "fixture_sha256": tree_hash(LOCK.parent / "adapter"),
        "create_sha256": digest(CACHE / "create.jar"),
    }
    save(d / "run.json", rec)
    print("Launching Java", d, flush=True)
    with (d / "gradle.log").open("wb") as stream:
        r = sp.run(
            [
                gradle,
                "--no-daemon",
                "--max-workers=4",
                "--console=plain",
                f"-PrefDir={d}",
                "runClient",
            ],
            cwd=stand,
            check=False,
            env=env,
            stdout=stream,
            stderr=sp.STDOUT,
            timeout=900,
        )
    rec["exit"] = r.returncode
    rec["captures"] = {p.name: digest(p) for p in d.glob("*.png")}
    if (d / "passed.txt").exists():
        if filters:
            rec["scene"] = "filters"
        else:
            rec["scene"] = "crate" if crate else audit(d, True)
        if cfg["revision"] not in (d / "gradle.log").read_text(
            encoding="utf-8", errors="replace"
        ):
            raise RuntimeError("Create revision not confirmed by the running mod")
    rec["ok"] = (
        not r.returncode
        and (d / "passed.txt").exists()
        and not (d / "failed.txt").exists()
        and len(rec["captures"]) == (15 if filters else 5 if crate else 2)
    )
    save(d / "run.json", rec)
    if not rec["ok"]:
        raise RuntimeError(f"Java test failed: {d / 'gradle.log'}")
    return rec


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("target", choices=["java", "all", "base", "preview", "native"])
    opts = parser.parse_args()
    lock = json.loads(LOCK.read_text("utf-8"))
    LAB.mkdir(parents=True, exist_ok=True)
    job = Path(tempfile.mkdtemp(prefix="run-", dir=LAB))
    print(job, flush=True)
    save(
        job / "source.json",
        {
            "checkout": code_state(),
            "runner_sha256": digest(Path(__file__)),
            "lock_sha256": digest(LOCK),
            "launcher_sha256": digest(ROOT / "tools/bench_gears.py"),
        },
    )
    shutil.copyfile(LOCK, job / "versions.json")
    results = []
    with bench_lock("REF-01 " + opts.target, mode="shared", game=True):
        if opts.target in ("java", "all"):
            results.append(java_reference(job, lock))
        if opts.target != "java":
            for kind in (
                ["base", "preview"]
                if opts.target in ("native", "all")
                else [opts.target]
            ):
                results.append(native(job, kind, lock))
    if len({r["mod_sha256"] for r in results if "mod_sha256" in r}) > 1:
        raise RuntimeError("Native packages differ")
    save(job / "summary.json", {r["variant"]: r["scene"] for r in results})
    print(
        json.dumps(
            {r["variant"]: [s["span_px"] for s in r["scene"].values()] for r in results}
        )
    )
    print("OK", opts.target, flush=True)


if __name__ == "__main__":
    main()
