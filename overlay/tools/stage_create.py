#!/usr/bin/env python3
"""Stage create-sunrise's built-in package folder beside the kubache executable.

A statically linked built-in mod still reads its package folder at start:
`<exe dir>/sunrise-native-mods/<id>/` with sunrise-mod.toml (`builtin = true`), assets/ and data/
(the same files `cargo xtask stage-builtins` copies in core: BUILTIN_PACKAGE_FILES/DIRS).

    python tools/stage_create.py                      # next to core/target/release/kubache.exe
    python tools/stage_create.py --exe-dir core/target/fast

Kubache's own data for the Create package (game/create-builtin/: no diamond ore in the overworld
and no ancient debris in the Nether, both only from Ore Excavation veins; the diamond drill on
netherite veins) is copied over it. Six verified recipes replace upstream data.
tools/package_preview_server.py packs the same files (`overlay_files`).

The slim_title mod (game feature `slim-title`: Kubache's title screen and player list) is staged
too, with its assets (lang files): an executable built without the feature ignores its folder.

The kubache_climate mod (mods/climate, always built in) is staged with its assets and data.
"""
import argparse
import json
import shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MOD = ROOT / "mods" / "create-sunrise" / "create"
MANIFEST = ROOT / "game" / "create-builtin.toml"
OVERLAY = ROOT / "game" / "create-builtin"
SLIM_TITLE = ROOT / "game" / "slim-title-builtin.toml"
SLIM_TITLE_MOD = ROOT / "mods" / "slim-title"
CLIMATE = ROOT / "game" / "climate-builtin.toml"
CLIMATE_MOD = ROOT / "mods" / "climate"
VEIN_FINDER = "data/createoreexcavation/recipe/vein_finder.json"
COPPER_BACKTANK = "data/create/recipe/crafting/appliances/copper_backtank.json"
NUGGET_DROPS = {
    "data/create/recipe/splashing/gravel.json": {"minecraft:iron_nugget"},
    "data/create/recipe/splashing/red_sand.json": {"minecraft:gold_nugget"},
    "data/create/recipe/splashing/soul_sand.json": {"minecraft:gold_nugget"},
    "data/create/recipe/crushing/tuff.json": {
        "minecraft:iron_nugget", "minecraft:gold_nugget", "create:copper_nugget", "create:zinc_nugget",
    },
}


def overlay_files(mod=MOD, overlay=OVERLAY):
    """Kubache's files for the Create package: (source, path in the package), sorted.

    Only the finder and backtank ingredients and the listed nugget drops may change."""
    files = []
    for sub in ("data", "assets"):
        for path in sorted((overlay / sub).rglob("*")):
            if not path.is_file():
                continue
            name = path.relative_to(overlay).as_posix()
            if name == VEIN_FINDER:
                # Keep the original ID so unlocks and the browser see exactly one recipe.
                recipe = json.loads((mod / name).read_text(encoding="utf-8"))
                if recipe["key"].get("r") != "#c:ores/redstone":
                    raise SystemExit(f"{path}: upstream vein finder ingredient changed")
                recipe["key"]["r"] = "create:golden_sheet"
                if recipe != json.loads(path.read_text(encoding="utf-8")):
                    raise SystemExit(f"{path}: only the vein finder's ore may be replaced")
            elif name == COPPER_BACKTANK:
                # Only this recipe may use waxed copper. Keep the shared copper tag intact.
                recipe = json.loads((mod / name).read_text(encoding="utf-8"))
                if recipe["key"].get("B") != "#c:storage_blocks/copper":
                    raise SystemExit(f"{path}: upstream backtank ingredient changed")
                recipe["key"]["B"] = "#create:kubache/backtank_copper"
                if recipe != json.loads(path.read_text(encoding="utf-8")):
                    raise SystemExit(f"{path}: only the backtank's copper block may be replaced")
            elif name in NUGGET_DROPS:
                recipe = json.loads((mod / name).read_text(encoding="utf-8"))
                drops = NUGGET_DROPS[name]
                if {r["id"] for r in recipe["results"] if r["id"].endswith("_nugget")} != drops:
                    raise SystemExit(f"{path}: upstream nugget drops changed")
                recipe["results"] = [r for r in recipe["results"] if r["id"] not in drops]
                if recipe != json.loads(path.read_text(encoding="utf-8")):
                    raise SystemExit(f"{path}: only the listed nugget drops may be removed")
            elif (mod / name).exists():
                raise SystemExit(f"{path}: the Create package already has {name}")
            files.append((path, name))
    return files


def stage_climate(exe_dir):
    """A fresh copy of the kubache_climate package beside the executable in `exe_dir`."""
    climate = Path(exe_dir) / "sunrise-native-mods" / "kubache_climate"
    if climate.exists():
        shutil.rmtree(climate)
    for sub in ("assets", "data"):
        shutil.copytree(CLIMATE_MOD / sub, climate / sub)
    shutil.copyfile(CLIMATE, climate / "sunrise-mod.toml")
    return climate


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--exe-dir", type=Path, default=ROOT / "core" / "target" / "release")
    args = ap.parse_args()

    dest = args.exe_dir.resolve() / "sunrise-native-mods" / "create"
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    shutil.copyfile(MANIFEST, dest / "sunrise-mod.toml")
    for sub in ("assets", "data"):
        shutil.copytree(MOD / sub, dest / sub)
    for path, name in overlay_files():
        (dest / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(path, dest / name)
    files = sum(1 for p in dest.rglob("*") if p.is_file())
    print(f"staged {files} files in {dest}")

    slim = args.exe_dir.resolve() / "sunrise-native-mods" / "slim_title"
    if slim.exists():
        shutil.rmtree(slim)
    shutil.copytree(SLIM_TITLE_MOD / "assets", slim / "assets")
    shutil.copyfile(SLIM_TITLE, slim / "sunrise-mod.toml")
    print(f"staged {slim}")

    print(f"staged {stage_climate(args.exe_dir.resolve())}")


if __name__ == "__main__":
    main()
