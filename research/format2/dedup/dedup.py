import sys, os, hashlib, time
import lz4.frame, blake3
from fastcdc import fastcdc
root, cap, avg = sys.argv[1], int(sys.argv[2]) << 20, int(sys.argv[3])
files, total = [], 0
for d, _, fs in os.walk(root):
    for f in sorted(fs):
        p = os.path.join(d, f)
        try:
            n = os.path.getsize(p)
        except OSError:
            continue
        if total + n > cap: continue
        files.append(p); total += n
print(f"{root}: {len(files)} files, {total/1e6:.1f} MB (capped at {cap>>20} MB)")
def lz(b): return len(lz4.frame.compress(b))
raw = sum(os.path.getsize(p) for p in files)
whole, seen_f = 0, set()
cdc, seen_c = 0, set()
plain_lz = 0
t = time.time()
for p in files:
    b = open(p, 'rb').read()
    plain_lz += lz(b)
    h = blake3.blake3(b).digest()
    if h not in seen_f:
        seen_f.add(h); whole += lz(b)
    if not b: continue
    for c in fastcdc(b, min_size=avg//4, avg_size=avg, max_size=avg*4, fat=True):
        d = blake3.blake3(b[c.offset:c.offset+c.length]).digest()
        if d not in seen_c:
            seen_c.add(d); cdc += lz(b[c.offset:c.offset+c.length])
print(f"raw {raw/1e6:.1f} MB | LZ4 {plain_lz/1e6:.1f} | LZ4+whole-file dedup {whole/1e6:.1f} ({100*(1-whole/plain_lz):.1f}% saved) | LZ4+CDC({avg>>10}KiB) dedup {cdc/1e6:.1f} ({100*(1-cdc/plain_lz):.1f}% saved) [{time.time()-t:.0f}s]")
