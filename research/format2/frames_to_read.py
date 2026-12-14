"""Frames needed to read one file, from the model's layout (docs/FORMAT-2.md, section on reading one file)."""
import math, sys
from model import *
CH, CT = 65536, 65536 + 16
def plan(stream_len, hdr_len, P, file_off, file_len, toc_off, toc_len, plain_len, k, m, depth):
    """Set of data-frame numbers that must be fetched to read one file, plus the header and the table of contents."""
    base = hdr_len + 16                               # age header, then the 16-byte payload nonce
    def chunks(a, b):                                 # plaintext [a,b) -> ciphertext byte ranges, whole chunks
        i0, i1 = a // CH, (b - 1) // CH
        return [(base + i * CT, min(base + (i + 1) * CT, stream_len)) for i in range(i0, i1 + 1)]
    ranges = [(0, base)] + chunks(plain_len - 16, plain_len) + chunks(toc_off, toc_off + toc_len) + chunks(file_off, file_off + file_len)
    need = set()
    for a, b in ranges:
        need.update(range(a // P, (b - 1) // P + 1))
    return need
def trial(total_bytes, file_len, P=13376, k=223, m=32, depth=8, hdr_len=1700, toc_per_file=70, files=1000, where=0.5, stored_ratio=1.0):
    plain = int(total_bytes)
    toc_len = files * toc_per_file + 20
    toc_off = plain - 16 - toc_len
    file_off = int(where * (toc_off - file_len))
    stream_len = hdr_len + 16 + (plain // CH) * CT + (plain % CH + 16 if plain % CH else 0)
    n_data = data_frames(stream_len, P)
    need = plan(stream_len, hdr_len, P, file_off, file_len, toc_off, toc_len, plain, k, m, depth)
    q = depth * k
    total_frames = n_data + m * (-(-n_data // q)) * depth      # approximate: parity rows of every superblock
    return len(need), n_data, total_frames
if __name__ == "__main__":
    for total, label in ((1e9, "1 GB"), (10e9, "10 GB")):
        for fl in (1e6,):
            for P, name in ((13376, "fast (cell 4)"), (3341, "balanced/safe (cell 8)")):
                need, nd, tot = trial(total, int(fl), P=P)
                print(f"{label}, file 1 MB, {name}: {need} frames of {tot} = {100*need/tot:.3f}% ({100*need/nd:.3f}% of data frames)")
