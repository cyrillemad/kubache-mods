"""Render Kubache's original four-cylinder diesel loop with Python and ffmpeg."""
from array import array
import math
from pathlib import Path
import random
import subprocess
import sys

OUTPUT = (Path(__file__).resolve().parents[1] / "game/create-builtin/assets"
          / "createdieselgenerators/sounds/engine_normal.ogg")
RATE = 48000


def engine():
    """Four uneven cylinders firing in turn at 1440 rpm, 48 impulses per second."""
    rng = random.Random(137)
    period = RATE // 48
    samples = [0.0] * (4 * RATE)
    for i in range(len(samples) // period):
        onset = i * period + rng.randrange(-13, 14)
        gain = (1.0, 0.83, 0.94, 0.76)[i % 4] * rng.uniform(0.94, 1.06)
        hiss = 0.0
        # Wrap each decaying exhaust and injector pulse across the loop boundary.
        for j in range(period * 5):
            t = j / RATE
            hiss = 0.78 * hiss + 0.22 * rng.uniform(-1, 1)
            phase = math.tau * t
            body = math.sin(phase * (91 + 50 * math.exp(-120*t))) * math.exp(-55*t)
            exhaust = math.sin(phase * 49) * math.exp(-33*t)
            rattle = (0.28 * math.sin(phase * 725) + 0.19 * math.sin(phase * 1420)
                      + 1.7 * hiss) * math.exp(-290*t)
            samples[(onset + j) % len(samples)] += gain * (
                body + exhaust * 0.57 + rattle + hiss * 0.46 * math.exp(-60*t)
            ) * min(1, j / 12)
    mean = sum(samples) / len(samples)
    pcm = array('h', (round(17500 * math.tanh((s - mean) * 0.88)) for s in samples))
    if sys.byteorder != "little":
        pcm.byteswap()
    return pcm.tobytes()


if __name__ == "__main__":
    OUTPUT.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "s16le", "-ar", str(RATE),
                    "-ac", "1", "-i", "pipe:0", "-c:a", "libvorbis", "-q:a", "5",
                    "-fflags", "+bitexact", str(OUTPUT)], input=engine(), check=True)
