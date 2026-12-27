#!/usr/bin/env python3
"""Open a fresh, visible Kubache world and build the Create factory from bench_gears.

    python tools/launch_factory.py                   # one module, leave the game open
    python tools/launch_factory.py --side 2          # 2 x 2 x 2 modules
    python tools/launch_factory.py --offscreen       # smoke test, save screenshot and quit
    python tools/launch_factory.py --build           # rebuild and restage after source edits
    python tools/launch_factory.py --profile release # the release build (LTO) instead of the fast one

The game is the fast build (`cargo build --profile fast`, core/target/fast) unless --profile release:
fast is for looking at changes; MSPT/FPS measurements use release (docs/research/build-speed.md).

Requires prepared resources in .local/resources and every pinned jar (Create, addons) in .local/home/jars.
Each run has its own game directory, log and control endpoint under .local/.
"""
import argparse
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bench_gears as bg
from benchlock import run_locked
from jar_pins import pins

ROOT = bg.ROOT
LOCAL = ROOT / ".local"
TARGET = ROOT / "core/target"
# The game to run; callers (bench_icons, icons_session) may point it at their own exe.
GAME = TARGET / "fast/kubache.exe"
CTL = TARGET / "release/sunrise-ctl.exe"
MANIFEST = ROOT / "game/create-builtin.toml"


def is_staged(bin_dir):
    """Whether every package the game beside it asks for at start is there."""
    mods = bin_dir / "sunrise-native-mods"
    return all((mods / name).exists() for name in
               ("create/sunrise-mod.toml", "create/assets", "create/data", "kubache_climate/sunrise-mod.toml"))


def prepare(build):
    if not (LOCAL / "resources/sunrise-resources.json").is_file():
        sys.exit(f"Missing prepared Sunrise resources in {LOCAL / 'resources'}")
    jars = []  # every pinned jar: Create and any addon
    for pin in pins(MANIFEST):
        jar = LOCAL / "home/jars" / f"{pin['sha512']}.jar"
        if not jar.is_file() or hashlib.sha512(jar.read_bytes()).hexdigest() != pin["sha512"]:
            sys.exit(f"Missing or invalid {pin['id']} jar: {jar}")
        jars.append(jar)

    def run(*cmd):
        subprocess.run(cmd, check=True, cwd=ROOT)

    if not CTL.is_file():
        run("cargo", "build", "--release", "--locked", "--manifest-path", "core/Cargo.toml",
            "--bin", "sunrise-ctl")
    bin_dir = GAME.parent
    if build or not GAME.is_file():
        run(sys.executable, "tools/setup_dev.py")
        # <target>/fast/ is the fast profile, <target>/release/ the release one.
        run("cargo", "build", "--profile", bin_dir.name, "--locked", "-p", "kubache")
        build = True
    if build or not is_staged(bin_dir):
        run(sys.executable, "tools/stage_create.py", "--exe-dir", str(bin_dir))
    return jars


def launch(folder, jars, offscreen):
    env = dict(os.environ, SUNRISE_LAUNCHER_NO_SELF_UPDATE="1", SUNRISE_NO_AUDIO="1",
               KUBACHE_CREATE_PROBE="1", CREATE_DEBUG_LOG="factory.log")
    for key in ("SUNRISE_HOME", "SUNRISE_LAUNCHER_HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME"):
        path = folder / key.lower()
        path.mkdir()
        env[key] = str(path)
    home = Path(env["SUNRISE_HOME"])
    # Only the content cache is shared. Sunrise keys and locks its mod-content roots.
    cache = LOCAL / "factory-cache"
    cache.mkdir(exist_ok=True)
    subprocess.run(["cmd", "/d", "/c", "mklink", "/J", ".sunrise-cache", os.path.relpath(cache, home)],
                   cwd=home, stdout=subprocess.DEVNULL, check=True)
    (home / "jars").mkdir()
    for jar in jars:
        shutil.copyfile(jar, home / "jars" / jar.name)
    # The window may lose focus before the control socket is ready.
    (folder / "options.txt").write_text(
        'pauseOnLostFocus:false\nrenderDistance:6\nsimulationDistance:6\n'
        'tutorialStep:none\nrenderClouds:"false"\n', encoding="utf-8")
    ctl = bg.Ctl(CTL, str(folder / "ctl.sock"))
    cmd = ctl.base + ["launch", "--game", GAME, "--world", "kubache-factory", "--seed", "1234",
                      "--creative", "--render-distance", "6", "--resources", LOCAL / "resources",
                      "--game-dir", folder, "--home", home]
    if offscreen:
        cmd.append("--offscreen")
    subprocess.run(cmd, cwd=folder, env=env, check=True)
    return ctl


def verify_factory(ctl, side):
    ctl("wait", 5)
    for x, y, z in bg.factory_modules(side):
        for pos, expected in [((x + 3, y, z + 1), "create:belt"),
                              ((x + 4, y + 2, z + 1), "create:mechanical_press")]:
            block = ctl("block", *pos)
            if block.get("block") != expected:
                sys.exit(f"Expected {expected} at {pos}, got {block}")

    # A placed press alone does not prove that the belt actually feeds it.
    x, y, z = next(bg.factory_modules(side))
    chest = f"{x + 9} {y} {z + 1}"
    print(f"Waiting for the first iron sheet at {chest}...", flush=True)
    for _ in range(120):
        ctl("wait", 20)
        # A failed /execute condition puts red "Test failed" lines on screen.
        # Query the list length first while the press and belt are still running.
        reply = ctl("command", f"data get block {chest} Items")
        if reply.get("result") == 0:
            continue
        reply = ctl("command", f"execute if items block {chest} container.* create:iron_sheet")
        if reply.get("success") and (reply.get("result") or 0) > 0:
            return reply["result"]
    sys.exit(f"No iron sheets in output chest {chest} after 2400 ticks: {reply}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--side", type=int, default=1, choices=range(1, 6), help="modules per axis")
    parser.add_argument("--build", action="store_true", help="rebuild Kubache and stage Create")
    parser.add_argument("--profile", choices=("fast", "release"), default="fast",
                        help="which build to run: fast (default) or release")
    parser.add_argument("--offscreen", action="store_true", help="run without a window and quit after testing")
    args = parser.parse_args()
    global GAME
    GAME = TARGET / args.profile / "kubache.exe"
    jars = prepare(args.build)
    folder = Path(tempfile.mkdtemp(prefix="factory-", dir=LOCAL))
    print(f"Game directory: {folder}\nLog: {folder / 'ctl.log'}", flush=True)
    ctl = launch(folder, jars, args.offscreen)
    try:
        ctl("wait-for", "loaded", "--timeout", 120)
        ctl("options-set", "pauseOnLostFocus", "false")
        if ctl("state").get("paused"):
            ctl("key", "esc", "tap")
        for command in bg.SETTINGS:
            ctl.cmd(command)
        print(f"Building {args.side ** 3} Create module(s)...", flush=True)
        bg.factory_build(ctl, args.side)
        # Keep the entire front row in view, including the two outside motors.
        side = args.side
        x, y, _ = bg.camera(5 * side)
        z = bg.ORIGIN_Z + bg.GAP + 1.5 - 6 * side
        ctl.cmd(f"tp @s {x + 1.2 * side:.2f} {y + 4.3 * side:.2f} {z} 9 31")
        sheets = verify_factory(ctl, args.side)
        ctl("screenshot", folder / "factory.png")
        print(f"OK: {args.side ** 3} belts and presses verified, {sheets} iron sheet(s) in first chest.")
        print(f"Screenshot: {folder / 'factory.png'}")
    finally:
        if args.offscreen:
            ctl("quit", check=False)


if __name__ == "__main__":
    run_locked(main, "launch_factory", mode="shared", game=True)
