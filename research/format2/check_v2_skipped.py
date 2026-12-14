import os
# Frames of format 2 (version byte 2, valid CRC and parity) handed to the version 1 modem (0.6.x): it must treat them as "no frame", not as data.
import sys, random
sys.path.insert(0, ".")
from model import *
import subprocess
random.seed(5)
raw = bytearray(); kinds = []
for prof in (16, 8, 4):
    payload = random.randbytes(P[prof])
    raw += render(prof, header(prof, b"\x01\x02\x03\x04\x05\x06\x07\x08", 0, 10, 2, 3, 0x02, 3, 0, 0), payload).tobytes(); kinds.append(f"v2 kind-1 profile {prof}")
    raw += render(prof, header_v1(prof, b"\x01\x02\x03\x04\x05\x06\x07\x08", 0, 10, 2), payload).tobytes(); kinds.append(f"v1 profile {prof} (control)")
out = subprocess.run([os.environ.get("LOSSMAP", "lossmap/target/release/lossmap")], input=bytes(raw), capture_output=True).stdout.decode().split("\n")
print(out)
