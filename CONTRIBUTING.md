# Contributing to Kubache Mods

Thanks for your interest in Kubache Mods! All kinds of work are welcome: code, recipes, bug reports, tests, documentation, translations, textures and models, playtesting and ideas. Small fixes matter as much as new mods.

## Pick the right repository

Kubache lives in two repositories. Please check this before you start a large change, so you don't have to move it later.

| Your change | Where it goes |
| --- | --- |
| New mods and gameplay extensions, and existing ones such as climate, Farmer's Delight, drinks, locks, printing and Slim Title | This repository |
| Engine, Create port, Diesel Generators and Ore Excavation rules, launcher and build tools | [Kubache](https://github.com/cyrillemad/kubache) |

**Please don't send engine or Create changes here.** If your mod needs something new from the engine, send that part to Kubache as a small separate pull request and link the two. Not sure where something belongs? Ask first in an issue in either repository or on [Discord](https://discord.gg/CaGkWHPpbw).

The [overlay](overlay) folder replaces a few engine files to connect the mods. Change those copies only for mod wiring. Fix engine problems in Kubache.

## Issues are optional

You don't need an issue to open a pull request. If you already have a change, send it.

We do encourage [issues](https://github.com/cyrillemad/kubache-mods/issues), because they help organize the work and bring other contributors in. An issue lets people see what is in progress, share what they know, join in or pick up a part of it. A couple of sentences is enough.

For a new mod or another large change, talking early can save you from redoing work. Open an issue or a draft pull request, or ask on [Discord](https://discord.gg/CaGkWHPpbw) or [Telegram](https://t.me/kubache_app).

## Pull requests

Tell us what changed and why, and how you checked it. Unfinished work is fine as a draft, and you can ask for help with any part of it.

These things make a review easier. If you can't do some of them, send the pull request anyway and say what is missing:

- **Layout.** Put a mod with its own code in a top-level folder, and shared game files under `overlay`.
- **Tests.** A regression test is very helpful for a bug fix or a new rule. The [README](README.md#work-locally) lists the checks and shows how to compose the full game.
- **Ported mods.** If your change differs from the original mod on purpose, explain why.

## What we do need

A few rules protect you, other authors and players:

- Only submit work you have the right to share under the affected component's [license](LICENSE.md). For third-party work, include its license and origin. Record where media comes from in LICENSE.md.
- Sign off your commits with `git commit -s`. This confirms the [Developer Certificate of Origin](https://developercertificate.org/).
- Don't attach game archives, mod JARs, saves, private logs, credentials or decompiled game source.
- Don't commit textures, models or sounds from other mods unless their license allows it. Create's assets are All Rights Reserved.
- Send security and other sensitive reports privately to the maintainers, not in a public issue.
