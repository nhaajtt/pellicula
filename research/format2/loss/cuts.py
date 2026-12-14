"""A run of B consecutive frames is missing (a cut, a lost segment). With groups of depth D and m parity frames, how many of the
lost DATA frames cannot be rebuilt? Positions are random; averaged over 300 placements."""
import numpy as np
K, M = 223, 32
rng = np.random.default_rng(1)
def unrecoverable(B, D, trials=300):
    span = D * K + D * M; T = span * 12
    pos = np.arange(T); b = pos // span; i = pos % span
    isdata = i < D * K
    g = np.where(isdata, i % D, (i - D * K) % D); key = b * D + g
    out = []
    for _ in range(trials):
        s = rng.integers(span, T - span - B)
        lost = np.zeros(T, bool); lost[s:s + B] = True
        cnt = np.bincount(key[lost], minlength=key.max() + 1)
        bad = cnt[key] > M
        out.append((lost & bad & isdata).sum())
    return np.mean(out)
Ds = [1, 3, 7, 11, 13, 15]
print("lost data frames that cannot be rebuilt (m=32, k=223), by burst length B and depth D; fraction of the burst's data frames in brackets")
print("B (frames)".ljust(12), *[f"D={d}".ljust(14) for d in Ds])
for B in (10, 32, 33, 100, 224, 225, 300, 450, 700, 1500):
    row = []
    for D in Ds:
        u = unrecoverable(B, D)
        row.append(f"{u:7.1f} ({100*u/ (B*K/(K+M)):3.0f}%)".ljust(14))
    print(str(B).ljust(12), *row)
