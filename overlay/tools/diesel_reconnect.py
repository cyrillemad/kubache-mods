"""Break and replace a running huge diesel engine's shaft in a disposable world.

Run under benchlock --game after staging the fast build. Requires the standard jars.
The guest clicks through the normal player controls. Read rotation on the server.
"""
import argparse
import re
import tempfile
from pathlib import Path

from motion_link import guest_link
from motion_yard import ROOT, Rider, start

SHAFT = (8, 182, 8)
POWERED = "createdieselgenerators:powered_engine_shaft"
PLAIN = "create:shaft"
AIR = "minecraft:air"


def run(host, guest, name, folder):
    host.commands(f"gamemode creative {name}", f"tp {name} 5.5 180 7.3 -65 -12",
                  f"item replace entity {name} hotbar.0 with {PLAIN} 64")
    guest("wait", 40)
    guest("select", 1)
    guest("key", "f1", "tap")
    failures = []

    def click(target, point, button):
        guest("look-at", *point)
        guest("wait", 6)
        hit = guest("state")["looking_at"]["block"]
        print(button, hit["pos"], hit["face"], flush=True)
        assert hit["pos"] == list(target), hit
        guest("mouse", button, "click")
        guest("wait", 15)

    def verify(label, expected, rpm, x=8):
        guest("look-at", 8.5, 181.5, 8.5)
        guest("wait", 6)
        guest("screenshot", folder / f"{label}.png")
        blocks = [c("block", *SHAFT)["block"] for c in (host, guest)]
        result = host.say(f"create_debug speed {x} 182 8")
        print(label, blocks, result, flush=True)
        speed = re.search(r"(-?[0-9.]+) rpm", result)
        if blocks != [expected, expected] or (rpm is not None and
                (speed is None or abs(float(speed[1])) != rpm)):
            failures.append(label)

    def remove(label, output=False):
        click(SHAFT, (8.5, 182.5, 8.5), "left")
        verify(label, AIR, 0 if output else None, 9 if output else 8)

    # Start with the engine's own placement helper.
    click((8, 180, 8), (8.5, 180.8, 8.5), "right")
    verify("original", POWERED, 224)
    remove("removed")
    # Place against a wall, then replace again by extending a kinetic shaft.
    for label, support in [("ordinary", "minecraft:stone"), ("extend", PLAIN + "[axis=x]")]:
        host.cmd(f"setblock 9 182 8 {support}")
        guest("wait", 15)
        click((9, 182, 8), (9, 182.5, 8.5), "right")
        verify(label, POWERED, 224, 8 if label == "ordinary" else 9)
        remove(label + "-removed", label == "extend")
    # Allow the engine to sleep before the last reconnection.
    guest("wait", 60)
    click((9, 182, 8), (9, 182.5, 8.5), "right")
    verify("again", POWERED, 224, 9)
    assert not failures, failures


def main():
    folder = Path(tempfile.mkdtemp(prefix="diesel-", dir=ROOT / ".local"))
    print(folder, flush=True)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe-dir", type=Path, default=ROOT / "core/target/fast")
    build = parser.parse_args().exe_dir.resolve()
    args = argparse.Namespace(exe=build / "kubache.exe", trace=False)
    a, b = folder / "host", folder / "guest"
    host, guest = (Rider(build / "sunrise-ctl.exe", d / "ctl.sock") for d in (a, b))
    try:
        start(host, a, args, "--world", "DieselReconnect", "--creative", "--seed", "1234")
        host("wait-for", "loaded", "--timeout", 240)
        if host("state").get("paused"):
            host("key", "esc", "tap")
        host.commands("gamerule advance_time false", "time set 6000", "weather clear",
                      "gamemode spectator", "tp @s 12.5 181 12.5")
        host("wait", 25)
        host.cmd("fill 0 179 0 20 179 20 minecraft:smooth_stone")
        host.cmd("setblock 8 180 8 createdieselgenerators:huge_diesel_engine[facing=up]")
        host("wait", 10)
        host.cmd('data merge block 8 180 8 {TankContent:{Amount:1000,FluidName:"createdieselgenerators:diesel"}}')
        host("wait", 10)
        print(host.say("data get block 8 180 8 TankContent"), flush=True)
        lan = host("lan", "open", "0", "commands")
        start(guest, b, args)
        with guest_link(lan["port"], 3, 0) as port:
            guest("connect", f"localhost:{port}")
            guest("wait-for", "loaded", "--timeout", 160)
            name = guest("state").get("server", {}).get("name") or guest("status")["server"]["name"]
            run(host, guest, name, folder)
    finally:
        for client in (guest, host):
            client("quit", check=False)


if __name__ == "__main__":
    main()
