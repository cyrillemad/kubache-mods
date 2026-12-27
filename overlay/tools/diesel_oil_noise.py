"""DIESEL-00: Create Diesel Generators 1.21.1 (commit 150ff6e) OilChunksSavedData.getBaseOilAmount,
noise part, in Python. See docs/create-port/diesel-design.md, section 4.

PerlinNoise.create(RandomSource.create(seed), [-2,-1,0,1]) -> new initialization:
forkPositional() of a LegacyRandomSource, then ImprovedNoise(fromHashOf("octave_" + o)).
getValue(cx*scale, 0, cz*scale). Not checked against Java; numbers are an estimate.
Biomes are not known here: each figure is given for a normal chunk (x1.3) and an oil-biome chunk (x2.0).

Usage: python -I tools/diesel_oil_noise.py [seed] [radius in chunks]
"""
import math, sys

MASK = (1 << 48) - 1
MUL = 0x5DEECE66D

def i32(v):
    v &= 0xFFFFFFFF
    return v - (1 << 32) if v >= 1 << 31 else v

def i64(v):
    v &= (1 << 64) - 1
    return v - (1 << 64) if v >= 1 << 63 else v

class JRandom:
    def __init__(self, seed):
        self.s = (seed ^ MUL) & MASK
    def next(self, bits):
        self.s = (self.s * MUL + 0xB) & MASK
        return i32(self.s >> (48 - bits))
    def next_int(self, bound):
        if bound & (bound - 1) == 0:
            return i32((bound * (self.next(31) & 0xFFFFFFFF)) >> 31)
        while True:
            bits = self.next(31)
            val = bits % bound
            if bits - val + (bound - 1) < (1 << 31):
                return val
    def next_long(self):
        return i64((self.next(32) << 32) + self.next(32))
    def next_double(self):
        return (((self.next(26) & 0x3FFFFFF) << 27) + (self.next(27) & 0x7FFFFFF)) * 2.0 ** -53

def jhash(s):
    h = 0
    for ch in s:
        h = i32(h * 31 + ord(ch))
    return h

GRAD = [(1,1,0),(-1,1,0),(1,-1,0),(-1,-1,0),(1,0,1),(-1,0,1),(1,0,-1),(-1,0,-1),
        (0,1,1),(0,-1,1),(0,1,-1),(0,-1,-1),(1,1,0),(0,-1,1),(-1,1,0),(0,-1,-1)]

def smooth(x):
    return x * x * x * (x * (x * 6.0 - 15.0) + 10.0)

def lerp(d, a, b):
    return a + d * (b - a)

class Improved:
    def __init__(self, r):
        self.xo = r.next_double() * 256.0
        self.yo = r.next_double() * 256.0
        self.zo = r.next_double() * 256.0
        p = list(range(256))
        for k in range(256):
            j = r.next_int(256 - k)
            p[k], p[k + j] = p[k + j], p[k]
        self.p = p
    def P(self, i):
        return self.p[i & 0xFF]
    def noise(self, x, y, z):
        d0, d1, d2 = x + self.xo, y + self.yo, z + self.zo
        i, j, k = math.floor(d0), math.floor(d1), math.floor(d2)
        dx, dy, dz = d0 - i, d1 - j, d2 - k
        a = self.P(i); b = self.P(i + 1)
        aa = self.P(a + j); ab = self.P(a + j + 1)
        ba = self.P(b + j); bb = self.P(b + j + 1)
        def g(h, x, y, z):
            gx, gy, gz = GRAD[h & 15]
            return gx * x + gy * y + gz * z
        c0 = g(self.P(aa + k), dx, dy, dz)
        c1 = g(self.P(ba + k), dx - 1, dy, dz)
        c2 = g(self.P(ab + k), dx, dy - 1, dz)
        c3 = g(self.P(bb + k), dx - 1, dy - 1, dz)
        c4 = g(self.P(aa + k + 1), dx, dy, dz - 1)
        c5 = g(self.P(ba + k + 1), dx - 1, dy, dz - 1)
        c6 = g(self.P(ab + k + 1), dx, dy - 1, dz - 1)
        c7 = g(self.P(bb + k + 1), dx - 1, dy - 1, dz - 1)
        sx, sy, sz = smooth(dx), smooth(dy), smooth(dz)
        return lerp(sz, lerp(sy, lerp(sx, c0, c1), lerp(sx, c2, c3)),
                        lerp(sy, lerp(sx, c4, c5), lerp(sx, c6, c7)))

def wrap(d):
    return d - math.floor(d / 3.3554432E7 + 0.5) * 3.3554432E7

class Perlin:
    OCT = [-2, -1, 0, 1]
    def __init__(self, seed):
        r = JRandom(seed)
        fork = r.next_long()
        self.levels = [Improved(JRandom(i64(jhash("octave_%d" % o) ^ fork))) for o in self.OCT]
        n = len(self.OCT)  # amplitudes all 1, firstOctave -2
        self.in0 = 2.0 ** -2
        self.val0 = 2.0 ** (n - 1) / (2.0 ** n - 1.0)
    def value(self, x, y, z):
        t, fi, fv = 0.0, self.in0, self.val0
        for lv in self.levels:
            t += lv.noise(wrap(x * fi), wrap(y * fi), wrap(z * fi)) * fv
            fi *= 2.0
            fv /= 2.0
        return t

def amount(n, mul):
    a = ((n + 1) / 1.6) ** 2 * int(7_000_000 * mul)
    if a < 4_000_000:
        return 0
    if a > 10_000_000:
        return -1  # infinite
    return int(a)

def fields(g, mul):
    """Connected groups of oil chunks (4-neighbour) in the sampled square: their sizes, sorted."""
    seen, sizes = set(), []
    for k, v in g.items():
        if k in seen or amount(v, mul) == 0:
            continue
        stack, size = [k], 0
        seen.add(k)
        while stack:
            c = stack.pop()
            size += 1
            for d in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                q = (c[0] + d[0], c[1] + d[1])
                if q in g and q not in seen and amount(g[q], mul) != 0:
                    seen.add(q)
                    stack.append(q)
        sizes.append(size)
    return sorted(sizes)


if __name__ == "__main__":
    seed = int(sys.argv[1]) if len(sys.argv) > 1 else 4876218737223884258
    R = int(sys.argv[2]) if len(sys.argv) > 2 else 250
    p = Perlin(seed)
    g = {(cx, cz): p.value(cx * 1.0, 0.0, cz * 1.0) for cx in range(-R, R + 1) for cz in range(-R, R + 1)}
    N = len(g)
    print("seed", seed, "chunks", N, "square +-%d blocks" % (R * 16))
    ns = sorted(g.values())
    print("noise min %.3f p50 %.3f p90 %.3f p99 %.3f max %.3f"
          % (ns[0], ns[N // 2], ns[int(N * .9)], ns[int(N * .99)], ns[-1]))
    for name, mul in (("normal x1.3", 1.3), ("oil biome x2.0", 2.0)):
        am = {k: amount(v, mul) for k, v in g.items()}
        fin = sorted(a for a in am.values() if a > 0)
        inf = sum(1 for a in am.values() if a == -1)
        nofin = sorted(((v + 1) / 1.6) ** 2 * int(7_000_000 * mul) for v in g.values()
                       if ((v + 1) / 1.6) ** 2 * int(7_000_000 * mul) >= 4_000_000)
        n = len(nofin)
        print("%-15s oil chunks %5.2f%% (infinite %4.2f%%); with no infinite threshold p10 %.1fM p50 %.1fM p90 %.1fM"
              " max %.1fM, mean over all chunks %.2fM"
              % (name, 100 * (len(fin) + inf) / N, 100 * inf / N, nofin[n // 10] / 1e6, nofin[n // 2] / 1e6,
                 nofin[9 * n // 10] / 1e6, nofin[-1] / 1e6, sum(nofin) / N / 1e6))
        d2, cx, cz, a = min((cx * cx + cz * cz, cx, cz, a) for (cx, cz), a in am.items() if a != 0)
        print("   nearest to 0,0: chunk (%d,%d) %.0f blocks, %s"
              % (cx, cz, math.sqrt(d2) * 16, "infinite" if a == -1 else "%.2f M mB" % (a / 1e6)))
        near = [a for (cx, cz), a in am.items() if a != 0 and cx * cx + cz * cz <= (1000 / 16) ** 2]
        print("   within 1000 blocks: %d oil chunks (%d infinite)" % (len(near), sum(1 for a in near if a == -1)))
        if R <= 200:
            s = fields(g, mul)
            print("   fields: %d, median %d chunks, p90 %d, max %d" % (len(s), s[len(s) // 2], s[9 * len(s) // 10], s[-1]))
