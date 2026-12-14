"""Bytes a reader that knows the sample table must fetch to decode video frames [a, b): the samples from the keyframe at or before a
through b, plus the moov (sample table). usage: sample_cost.py FILE"""
import subprocess, sys, json, struct, os
f = sys.argv[1]
out = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "packet=pos,size,flags", "-of", "json", f], capture_output=True, text=True).stdout
pk = json.loads(out)["packets"]
n = len(pk); sizes = [int(p["size"]) for p in pk]; key = [("K" in p["flags"]) for p in pk]
data = open(f, "rb").read(); i = 0; moov = 0
while i + 8 <= len(data):
    sz, name = struct.unpack(">I4s", data[i:i + 8])
    if sz == 1: sz = struct.unpack(">Q", data[i + 8:i + 16])[0]
    if name == b"moov": moov = sz
    if sz < 8: break
    i += sz
def cost(a, b):
    s = a
    while s > 0 and not key[s]: s -= 1
    return sum(sizes[s:b])
total = sum(sizes)
print(f"{os.path.basename(f)}: {n} frames, {total/1e6:.1f} MB of samples, moov {moov/1e3:.1f} KB, keyframes {sum(key)}")
for w in (2, 12, 90, 360):
    cs = [cost(a, a + w) for a in range(0, n - w, 7)]
    print(f"  {w:4d} frames: mean {sum(cs)/len(cs)/1e6:6.2f} MB ({100*sum(cs)/len(cs)/total:4.1f}% of the file), worst {max(cs)/1e6:6.2f} MB; wanted only {w/n*100:4.1f}%")
