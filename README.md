# Kubache Mods

Gameplay extensions for the Kubache engine and native Create. This repository contains source overlays for a shared development profile. It is an early extraction from a statically linked game.

| Extension | Source | Current boundary |
| --- | --- | --- |
| [Climate](climate) | Rust rules, hooks and data | Separate built-in crate. Rules can be tested alone |
| [Slim Title](slim-title) | Menus and player list | Optional built-in, enabled with `--features slim-title` in the composed game |
| [Farmer's Delight](overlay/game/create-builtin/data/farmersdelight) | Recipes, items and crop data | Create hooks and a local external JAR |
| [Drinks](overlay/game/create-builtin/assets/kubache_drinks) | Containers, models and recipes | Create hooks. Procedural sprites |
| [Locks](overlay/game/create-builtin/assets/kubache_locks) | Models and item declarations | Create hooks |
| [Printing](overlay/game/create-builtin/assets/kubache_printing) | Item declarations and models | Create hooks |

Diesel and Ore Excavation remain in the base game's registry. This profile enables the existing gameplay feature in Create. Treat the extensions as a group until the remaining hooks are independently selectable.

## Work locally

Clone the engine as `kubache` and this repository as `mods` in the same parent folder. From that parent, use Python 3.11+ and Git.

```sh
python mods/check.py
cargo test --locked --manifest-path mods/climate/rules/Cargo.toml
python mods/compose.py --engine kubache --out community
```

Composition exports committed files from clean checkouts into a new directory. No submodules, build, download or deployment. Local untracked files are excluded. Edit the source repositories and compose again into a fresh directory after committing. The output records revisions in `revisions.json`.

Inside the generated tree use the engine's setup, build and staging instructions. The extended manifest adds Farmer's Delight. The community snapshot includes procedural drink sprites. With Pillow installed, run `python tools/drinks_public.py --check` to compare every generated sprite with the checked-in pixels. The replacement engine sound is excluded. No official world, credentials or balance overrides are included.

## Maintenance

Put extensions with independent code at the top level and mirror shared game paths under [overlay](overlay). The [integration layer](overlay/game/src/links.rs) wires climate to Create. Submit regression tests alongside changes. Record asset provenance in [LICENSE.md](LICENSE.md) before adding media. Keep external JARs outside Git.

Based on [Sunrise](https://github.com/sunrise-org/sunrise) and [Create](https://github.com/Creators-of-Create/Create). This unofficial project is independent of Mojang and Microsoft.
