"""Package a staged fast build. Run from the CI workspace, never archive target wholesale."""
import os
import platform
import sys
import tarfile
import tomllib
import zipfile
from pathlib import Path

COMMUNITY = True
EDITION = "community" if COMMUNITY else "native"
ROOT = Path("community") if COMMUNITY else Path(".")
BUILD = ROOT / "core/target/fast"
MODS = BUILD / "sunrise-native-mods"


def files(binary):
    yield BUILD / binary, binary
    expected = {"create", "kubache_climate", "slim_title"} if COMMUNITY else {"create"}
    if MODS.is_symlink() or {p.name for p in MODS.iterdir()} != expected:
        raise ValueError("Unexpected staged packages")
    for mod in sorted(expected):
        package = MODS / mod
        manifest = tomllib.loads((package / "sunrise-mod.toml").read_text(encoding="utf-8"))
        if manifest["id"] != mod or not manifest["builtin"]:
            raise ValueError(mod)
        if package.is_symlink():
            raise ValueError(package)
        for path in sorted(package.rglob("*")):
            if path.is_symlink() or not path.resolve().is_relative_to(MODS.resolve()):
                raise ValueError(path)
            if path.is_dir() or path.name == ".kubache-staged":
                continue
            if path != package / "sunrise-mod.toml" and (
                path.relative_to(package).parts[0] not in ("assets", "data")
                or path.suffix not in (".json", ".png", ".fsh")
            ):
                raise ValueError(path)
            yield path, path.relative_to(BUILD).as_posix()
    for name in ("LICENSE.md", "LICENSE-APACHE", "core/LICENSE", "core/THIRD_PARTY_NOTICES.md",
                 "mods/create-sunrise/LICENSE", "mods/create-sunrise/THIRD_PARTY_NOTICES.md",
                 "mods/create-sunrise/create/LICENSE", "mods/create-sunrise/create/NOTICE.md"):
        yield ROOT / name, "licenses/" + name
    for pattern in ("core/LICENSES/*", "core/third_party/**/LICENSE*"):
        for path in sorted(ROOT.glob(pattern)):
            if path.is_file():
                yield path, "licenses/" + path.relative_to(ROOT).as_posix()
    if COMMUNITY:
        for name in ("LICENSE.md", "LICENSE-APACHE", "LICENSES/Farmers-Delight.txt"):
            yield Path("extensions") / name, "licenses/extensions/" + name
        yield ROOT / "revisions.json", "revisions.json"


def pack():
    windows = sys.platform == "win32"
    binary = "kubache.exe" if windows else "kubache"
    system = {"win32": "windows", "darwin": "macos", "linux": "linux"}[sys.platform]
    arch = {"amd64": "x64", "x86_64": "x64", "arm64": "arm64"}[platform.machine().lower()]
    stem = f"kubache-{EDITION}-{system}-{arch}"
    out = Path("nightly")
    out.mkdir()
    target = out / (stem + (".zip" if windows else ".tar.gz"))
    jars = tomllib.loads((MODS / "create/sunrise-mod.toml").read_text(encoding="utf-8"))["jar"]
    if [j["id"] for j in jars] != (["create", "createoreexcavation", "createdieselgenerators",
                                   "farmersdelight"] if COMMUNITY else ["create"]):
        raise ValueError("Unexpected external dependencies")
    pins = "\n".join(f"{j['id']} {j['version']} -> .local/home/jars/{j['sha512']}.jar" for j in jars)
    source = f"https://github.com/{os.environ['GITHUB_REPOSITORY']}/tree/{os.environ['GITHUB_SHA']}"
    engine = os.environ.get("ENGINE_SOURCE", source)
    info = Path("NIGHTLY.txt")
    info.write_text(f"""Kubache {EDITION.title()} Nightly (fast profile)
Based on Sunrise https://github.com/sunrise-org/sunrise
Required Notice: Copyright The Sunrise contributors (https://github.com/sunrise-org/sunrise)
Source: {source}
Engine: {engine}
See licenses/ for distribution terms. Back up your worlds before testing.

Use your own Minecraft Java Edition 26.3 files. No game or mod JARs are bundled.
Asset downloads: {source.replace('/tree/', '/blob/')}/ASSETS.md
Prepare .local/resources in the engine checkout with JDK 25 as described in
{engine.replace('/tree/', '/blob/')}/README.md#3-prepare-game-files
Copy the following asset JARs to the indicated paths relative to that checkout.
{pins}

Extract this entire archive into a fresh nightly/ directory in that checkout, with
sunrise-native-mods beside {binary}. Run from the checkout root:
./nightly/{binary} --game-dir .local/game --home .local/home --resources .local/resources --world Workshop --creative
""", encoding="utf-8")
    entries = [(info, "README.txt"), *files(binary)]
    if windows:
        with zipfile.ZipFile(target, "x", zipfile.ZIP_DEFLATED) as archive:
            for path, name in entries:
                archive.write(path, name)
    else:
        with tarfile.open(target, "x:gz", compresslevel=5) as archive:
            for path, name in entries:
                archive.add(path, name, recursive=False)
    print(target)


if __name__ == "__main__":
    pack()
