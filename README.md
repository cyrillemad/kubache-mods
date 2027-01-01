# Kubache Mods

<p align="center">
  <a href="https://github.com/cyrillemad/kubache-mods/actions/workflows/build.yml"><img src="https://github.com/cyrillemad/kubache-mods/actions/workflows/build.yml/badge.svg?branch=main" alt="Kubache Mods build"></a>
  <a href="https://github.com/cyrillemad/kubache-mods/actions/workflows/source.yml"><img src="https://github.com/cyrillemad/kubache-mods/actions/workflows/source.yml/badge.svg?branch=main" alt="Kubache Mods tests"></a>
  <a href="https://github.com/cyrillemad/kubache/actions/workflows/build.yml"><img src="https://github.com/cyrillemad/kubache/actions/workflows/build.yml/badge.svg?branch=main" alt="Kubache build"></a>
</p>

Gameplay extensions for the [Kubache engine](https://github.com/cyrillemad/kubache) and native Create. This repository contains source overlays for a shared development profile. It is an early extraction from a statically linked game.

| Extension | Source | Current boundary |
| --- | --- | --- |
| [Climate](climate) | Rust rules, hooks and data | Separate built-in crate. Rules can be tested alone |
| [Circuits](circuits) | Rust rules, hooks and data: red alloy and insulated wires, 11 logic gates, 10 Ponder scenes | Separate built-in crate. Rules can be tested alone. No recipes yet |
| [Slim Title](slim-title) | Menus and player list | Optional built-in, enabled with `--features slim-title` in the composed game |
| [Farmer's Delight](overlay/game/create-builtin/data/farmersdelight) | Recipes, items and crop data | Create hooks and a local external JAR |
| [Drinks](overlay/game/create-builtin/assets/kubache_drinks) | Containers, models and recipes | Create hooks. Procedural sprites |
| [Locks](overlay/game/create-builtin/assets/kubache_locks) | Models and item declarations | Create hooks |
| [Printing](overlay/game/create-builtin/assets/kubache_printing) | Item declarations and models | Create hooks |

This profile enables Diesel Generators and Ore Excavation together using the Create wrapper’s `addons` feature and supplies their JAR pins. Both still share the engine source tables with Create. Treat the extensions as a group until the remaining hooks are independently selectable.

[Download all required Minecraft and mod assets](ASSETS.md) · [Contributing](CONTRIBUTING.md)

## Work locally

Clone the engine as `kubache` and this repository as `mods` in the same parent folder. From that parent, use Python 3.11+ and Git.

```sh
python mods/check.py
cargo test --locked --manifest-path mods/climate/rules/Cargo.toml
cargo test --locked --manifest-path mods/circuits/rules/Cargo.toml
python mods/compose.py --engine kubache --out community
```

Composition exports committed files from clean checkouts into a new directory. No submodules, build, download or deployment. Local untracked files are excluded. Edit the source repositories and compose again into a fresh directory after committing. The output records revisions in `revisions.json`.

Inside the generated tree use the engine's setup, build and staging instructions. The extended manifest adds Farmer's Delight. The community snapshot includes procedural drink sprites. With Pillow installed, run `python tools/drinks_public.py --check` to compare every generated sprite with the checked-in pixels. The replacement engine sound is excluded. No official world, credentials or balance overrides are included.

## Checking upstream recipes

Run `python mods/audit_recipes.py --engine kubache --jars community/.local/home/jars --out audit`
from the parent directory. The tool verifies the four local digests and writes two CSV files.
A matching output ID only identifies a candidate. Check ingredients, quantities, machines and
conditions separately. The tag check looks for files in the profile and data-enabled jars.
It cannot see dynamic registrations or world packs. No JAR contents are installed.

## Native kitchen and cutting board

Run `python test_delight.py` for item, portion, tool and integration checks.
The CSV column `same_type_paths` narrows candidates to the same recipe type
and output ID set. It still ignores counts, chances and input alternatives.

The board accepts a single ingredient or a list of alternatives in its one
ingredient slot. The tool is an item ID or a tag prefixed with `#`. Omitting
the tool retains the knife requirement. Each optional drop rolls independently.
The pot accepts explicit item IDs. Some upstream tag alternatives are expanded
as distinct recipes, others support only a subset. A meal must fit in full.
The extension provides its own milk filling, emptying and tomato haunting
recipes. The base Create compatibility stubs remain disabled.

The port is partial. Cabinets, canvas signs, pies, baskets and other content
still need native block or UI behavior. Registration of a food item does not
imply all special interactions are implemented. Keep worlds backed up when
moving between revisions, especially worlds containing native crop blocks.

## Maintenance

Put extensions with independent code at the top level and mirror shared game paths under [overlay](overlay). The [integration layer](overlay/game/src/links.rs) wires climate to Create. Submit regression tests alongside changes. Record asset provenance in [LICENSE.md](LICENSE.md) before adding media. Keep external JARs outside Git.

Based on [Sunrise](https://github.com/sunrise-org/sunrise) and [Create](https://github.com/Creators-of-Create/Create). This unofficial project is independent of Mojang and Microsoft.
