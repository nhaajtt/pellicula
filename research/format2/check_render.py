import os
# Draw a few frames with the model (version-1 header), hand them to the real decoder (lossmap), expect 3 x "1".
import sys, os, subprocess, random
from model import *
random.seed(3)
raw = bytearray()
for prof in (16, 8, 4):
    for seq in range(2):
        payload = random.randbytes(P[prof])
        h = header_v1(prof, b"\x01\x02\x03\x04\x05\x06\x07\x08", seq, 10, 2)
        raw += render(prof, h, payload).tobytes()
out = subprocess.run([os.environ.get("LOSSMAP", "lossmap/target/release/lossmap")], input=bytes(raw), capture_output=True).stdout.decode()
print(out)
