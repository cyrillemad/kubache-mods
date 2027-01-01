"""Materialize committed source layers into a NEW, local directory. Does not build."""
import argparse
import json
import subprocess
import tarfile
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPLACE = {"Cargo.toml", "Cargo.lock", "crates/create-builtin/Cargo.toml",
           "game/Cargo.toml", "game/src/main.rs", "game/create-builtin.toml",
           "tools/stage_create.py", "tools/launch_factory.py"}
ADMIN = {"distribution/Cargo.toml", "distribution/Cargo.lock"}

def revision(repo):
    def git(*args):
        return subprocess.check_output(["git", "-C", repo, *args], text=True).strip()
    if Path(git("rev-parse","--show-toplevel")).resolve() != repo:
        raise SystemExit("Expected a Git root")
    if git("status","--porcelain","--untracked-files=no"):
        raise SystemExit(f"Uncommitted tracked changes in {repo.name}")
    return git("rev-parse","HEAD")

def layer(repo, commit, dest, kind):
    # A tar reader stops at the end marker. Waiting for git while its pipe
    # still holds unread padding can deadlock on small Windows pipes.
    print(f"Exporting {kind} {commit[:12]}", flush=True)
    with tempfile.TemporaryDirectory(prefix="kubache-compose-") as scratch:
        path = Path(scratch) / "layer.tar"
        subprocess.run(["git", "-C", repo, "archive", "--format=tar",
                        "--output", str(path.resolve()), commit], check=True)
        with tarfile.open(path, mode="r:") as archive:
            for entry in archive:
                if entry.isdir():
                    continue
                if not entry.isfile():
                    raise ValueError("Unexpected link or special file")
                name = entry.name
                if kind != "engine":
                    if name.startswith("overlay/"):
                        name = name[8:]
                    elif kind == "mods" and name.startswith(("climate/","slim-title/","circuits/")):
                        name = "mods/" + name
                    elif kind != "server" or not name.startswith("distribution/"):
                        continue
                target = (dest / name).resolve()
                if not target.is_relative_to(dest) or ".git" in target.parts:
                    raise ValueError("Invalid source path")
                allowed = REPLACE if kind == "mods" else ADMIN if kind == "server" else set()
                if target.exists() and name not in allowed:
                    raise ValueError(f"Unexpected collision at {name}")
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(archive.extractfile(entry).read())
                if entry.mode & 0o111:
                    target.chmod(0o755)
    print(f"Extracted {kind}", flush=True)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, required=True)
    parser.add_argument("--server", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    repos = {"engine": args.engine.resolve(), "mods": HERE}
    if args.server:
        repos["server"] = args.server.resolve()
    out = args.out.resolve()
    if any(out.is_relative_to(r) for r in repos.values()):
        parser.error("Choose a fresh output outside all source repositories")
    revs = {k:revision(v) for k,v in repos.items()}
    if args.server:
        pins = json.loads((repos["server"] / "sources.json").read_text())
        if any(pins[k] != revs[k] for k in ("engine","mods")):
            parser.error("Checkout the pinned engine and mods revisions first")
    out.mkdir(parents=True, exist_ok=False)
    for k,r in repos.items():
        layer(r,revs[k],out,k)
    (out / "revisions.json").write_text(json.dumps(revs,indent=2)+"\n")
    print("Private server workspace" if args.server else "Community workspace", out)

if __name__ == "__main__":
    main()
