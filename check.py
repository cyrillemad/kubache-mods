"""Offline consistency checks for the extensions profile."""
import subprocess
import tomllib
from pathlib import Path

root = Path(__file__).resolve().parent
game = root / "overlay/game"
def manifest(path):
    return tomllib.loads(path.read_text(encoding="utf-8"))

for path in (root / "climate/src/lib.rs", root / "circuits/src/lib.rs", root / "circuits/scenes/lib.rs", root / "slim-title/src/lib.rs", game / "src/links.rs"):
    if not path.is_file():
        raise SystemExit(f"Missing {path.name}")
for part in ("climate", "circuits", "slim-title"):
    if not manifest(game / f"{part}-builtin.toml")["builtin"]:
        raise SystemExit(f"Expected a built-in manifest for {part}")
config = manifest(game / "create-builtin.toml")
if [j["id"] for j in config["jar"]] != ["create","createoreexcavation","createdieselgenerators","farmersdelight"]:
    raise SystemExit("Incorrect profile dependencies")
for part in ("kubache_drinks","kubache_locks","kubache_printing","farmersdelight"):
    if part not in config["namespaces"] or not (game / "create-builtin/assets" / part).is_dir():
        raise SystemExit(f"Missing namespace {part}")
for rules in ("climate/rules","circuits/rules"):
    subprocess.run(["cargo","metadata","--offline","--no-deps","--format-version","1","--locked"],
                   cwd=root/rules,stdout=subprocess.DEVNULL,check=True)
if "circuits/scenes/lib.rs" not in manifest(root / "overlay/crates/circuit-scenes-builtin/Cargo.toml")["lib"]["path"]:
    raise SystemExit("The Ponder scenes are not built from circuits/scenes")
features = manifest(root / "overlay/crates/create-builtin/Cargo.toml")["features"]
if not {"kubache", "addons"}.issubset(features["default"]):
    raise SystemExit("Extensions require gameplay and add-on registration")
print("Extension manifests and rule workspace OK")
