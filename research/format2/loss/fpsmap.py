"""Frame-rate change: how well do two anchors predict which sequence number a given video frame shows?
usage: fpsmap.py name ... (out/NAME.txt from run.sh: video_index sequence ok)"""
import sys
for name in sys.argv[1:]:
    rows = []
    for line in open(f"out/{name}.txt"):
        p = line.split()
        if len(p) == 3 and p[2] == "1": rows.append((int(p[0]), int(p[1])))
    allrows = len(open(f"out/{name}.txt").read().split("\n")) - 1
    (i0, s0), (i1, s1) = rows[0], rows[-1]
    err = [abs(s - (s0 + (i - i0) * (s1 - s0) / (i1 - i0))) for i, s in rows]
    seqs = sorted({s for _, s in rows}); mx = seqs[-1]
    dup = len(rows) - len(seqs)
    print(f"{name}: {allrows} video frames, {len(seqs)} of {mx+1} sequence numbers read ({100*(mx+1-len(seqs))/(mx+1):.1f}% not seen), {dup} shown twice; "
          f"two-anchor estimate off by at most {max(err):.1f} frames, mean {sum(err)/len(err):.2f}")
