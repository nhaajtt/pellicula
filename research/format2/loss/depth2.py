"""Groups that fail (more than m of their frames lost) when the loss pattern of a real encode is laid over
format 2 groups of depth D. The pattern is the loss map of one measured re-encode, tiled, with each lost frame
kept with probability q (q < 1 stands for a slightly higher bitrate, with the same structure).
usage: depth2.py m name q [name q ...]"""
import sys, numpy as np
from analyze import load
K = 223
def pattern(name, q, length, rng):
    seen, mx, _ = load(f"out/{name}.txt")
    n0 = mx + 1
    base = np.array([not seen.get(s, False) for s in range(n0)], bool)
    t = np.tile(base, length // n0 + 1)[:length]
    keep = rng.random(length) < q
    return t & keep
def failing(lost, D, m, k=K):
    T = len(lost); span = D * k + D * m
    pos = np.arange(T); b = pos // span; i = pos % span
    g = np.where(i < D * k, i % D, (i - D * k) % D)
    key = b * D + g
    cnt = np.bincount(key[lost], minlength=key.max() + 1)
    full = (np.arange(len(cnt)) // D) < (T // span)           # ignore the partial last superblock
    c = cnt[full]
    return (c > m).mean(), c.max(), c.mean()
if __name__ == "__main__":
    m = int(sys.argv[1]); args = sys.argv[2:]
    rng = np.random.default_rng(7)
    Ds = [1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 16]
    print(f"m={m}: share of groups that fail / worst group missing, by depth D")
    print("pattern".ljust(34), "lost%", *[f"D={d:<2}   " for d in Ds])
    for name, q in zip(args[::2], args[1::2]):
        q = float(q)
        lost = pattern(name, q, 255 * 16 * 40, rng)
        row = []
        for D in Ds:
            f, mx, mean = failing(lost, D, m)
            row.append(f"{100*f:4.0f}%/{mx:<3d}")
        print(f"{name} q={q}".ljust(34), f"{100*lost.mean():5.1f}", *row)
