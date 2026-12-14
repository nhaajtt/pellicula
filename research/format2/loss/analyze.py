import sys, glob, os, collections
def load(path):
    seen = {}; hdr_bad = 0; maxseq = -1
    for line in open(path):
        p = line.split()
        if len(p) == 2: hdr_bad += 1; continue
        _, seq, ok = p; seq = int(seq); maxseq = max(maxseq, seq)
        seen[seq] = seen.get(seq, False) or ok == '1'
    return seen, maxseq, hdr_bad
def runs(lost, total):
    out, cur = [], 0
    for s in range(total):
        if s in lost: cur += 1
        elif cur: out.append(cur); cur = 0
    if cur: out.append(cur)
    return out
if __name__ == "__main__":
    for path in sorted(glob.glob("out/*.txt")):
        if path.endswith("_sizes.txt"): continue
        seen, maxseq, hb = load(path)
        total = maxseq + 1
        lost = {s for s in range(total) if not seen.get(s, False)}
        r = runs(lost, total)
        hist = collections.Counter(r)
        print(f"{os.path.basename(path)[:-4]:28s} frames {total:5d} lost {len(lost):5d} ({100*len(lost)/max(total,1):5.1f}%) runs {len(r):4d} longest {max(r) if r else 0:5d}  run-length histogram {dict(sorted(hist.items())[:8])}")
