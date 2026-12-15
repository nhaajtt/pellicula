import json, struct, pyrage, hashlib
from model import *
V = {}
sid = bytes.fromhex("0102030405060708")
# 1. header
h = header(8, sid, 300, 223, 32, 7, 0x01, 1, 0, 123456789)
V["header"] = {"fields": {"version": 2, "profile": 8, "stream_id": sid.hex(), "sequence": 300, "k": 223, "m": 32, "depth": 7, "flags": 1, "hold": 1, "volume": 0, "stream_length": 123456789}, "raw28": h[:28].hex(), "crc32c": h[28:32].hex(), "rs_parity32": h[32:].hex(), "encoded64": h.hex()}
# 2. reed-solomon
V["reed_solomon"] = {"data": bytes(range(32)).hex(), "parity_32": rs_parity(bytes(range(32)), 32).hex(), "data2": b"123456789".hex(), "parity_4_of_data2": rs_parity(b"123456789", 4).hex()}
# 3. frame table
tab = frame_table(25, 3, 2, 7)
V["frame_table"] = {"k": 3, "m": 2, "depth": 7, "data_frames": 25, "p": 4, "order": [("d%d" % t[1]) if t[0] == 'd' else "p(sb%d,g%d,row%d)" % (t[1], t[2], t[3]) for t in tab]}
# 3b. depth 11, k = 3, m = 2, P = 4: N < Q, N = Q, N = Q + 1, N = Q + D - 1 (Q = 33)
V["layout_d11"] = {"k": 3, "m": 2, "depth": 11, "Q": 33}
for n in (1, 3, 4, 10, 33, 34, 43, 44, 66, 70, 71):
    tab = frame_table(n, 3, 2, 11)
    starts, total = superblock_starts(n, 3, 2, 11)
    V["layout_d11"]["N=%d" % n] = {"groups_per_superblock": [groups_in(r, n, 3, 11) for _, _, r in starts], "total_frames": total, "superblock_starts": [[a, b, c] for a, b, c in starts],
      "locate_last_data_frame": list(locate(n - 1, 3, 2, 11, n)),
      "order": [("d%d" % t[1]) if t[0] == 'd' else "p(sb%d,g%d,row%d)" % (t[1], t[2], t[3]) for t in tab]}
# 3c. seconds at each setting: stream of that many bytes, k = 223, m = 32, D = 11, header copy included, leader not
V["seconds"] = {"format1": {}, "format2": {}}
for name, sz, f1, f2 in seconds_table():
    V["seconds"]["format1"].setdefault(name, {})[str(sz)] = f1
    V["seconds"]["format2"].setdefault(name, {})[str(sz)] = f2
# 4. group parity
frames = [bytes([1, 2, 3, 4]), bytes([5, 6, 7, 8]), bytes([250, 251, 252, 253])]
V["group_parity"] = {"data_frames": [f.hex() for f in frames], "m": 2, "parity_frames": [f.hex() for f in group_parity(frames, 2)]}
# 5. container
entries = [("dir", "docs", 1700000000), ("file", "docs/hello.txt", b"hello\n" * 50, True, 1700000001), ("file", "empty", b"", True), ("file", "bytes.bin", bytes(range(256)) * 2, True, -86400, True)]
plain, toc_off, toc_len = container(sid, entries)
V["container"] = {"stream_id": sid.hex(), "plaintext": plain.hex(), "length": len(plain), "toc_offset": toc_off, "toc_length": toc_len, "padme_target": padme_len(len(plain))}
# 6. age: passphrase file around the small container; second: a container big enough for three chunks
pw = "format 2 test vector"
ct = pyrage.passphrase.encrypt(plain, pw)
key, start, hl = age_open_passphrase(ct, pw)
assert chunk_open(key, 0, ct[start:], True) == plain
V["age_small"] = {"passphrase": pw, "stream": ct.hex(), "header_length": hl, "payload_start": start, "plain_length": plain_len(len(ct), start)}
big_entries = [("file", "a.bin", bytes((i * 7) % 251 for i in range(70000)), False), ("file", "b.txt", b"second file\n", True)]
big, boff, blen = container(sid, big_entries)
bct = pyrage.passphrase.encrypt(big, pw)
key, start, hl = age_open_passphrase(bct, pw)
n = plain_len(len(bct), start)
assert n == len(big)
chunks = -(-n // CHUNK)
parts = b"".join(chunk_open(key, i, bct[start + i * (CHUNK + TAG): start + (i + 1) * (CHUNK + TAG)], i == chunks - 1) for i in range(chunks))
assert parts == big
V["age_two_chunks"] = {"passphrase": pw, "stream_base64": base64.b64encode(bct).decode(), "stream_length": len(bct), "header_length": hl, "payload_start": start, "plain_length": n, "chunks": chunks, "toc_offset": boff, "toc_length": blen,
  "last_chunk_index": chunks - 1, "last_chunk_ciphertext_range": [start + (chunks - 1) * (CHUNK + TAG), len(bct)], "sha256_plaintext": hashlib.sha256(big).hexdigest()}
# 7. the description of the leader: the text of crates/pellicula-codec/assets/format-card.txt
card = open("../../crates/pellicula-codec/assets/format-card.txt", "rb").read()
lf = leader_frames(card)
V["leader"] = {"text_length": len(card), "text_crc32c": "%08x" % crc32c(card), "frames": len(lf),
               "header_first": lf[0][0].hex(), "header_parity_first": lf[len(lf) // 2][0].hex(),
               "payload_first": lf[0][1].hex(), "payload_parity_first": lf[len(lf) // 2][1].hex(),
               "payload_parity_last": lf[-1][1].hex()}
json.dump(V, open("vectors.json", "w"), indent=1)
print({k: (len(json.dumps(v))) for k, v in V.items()})
print(V["header"]["encoded64"]); print(V["reed_solomon"]); print(V["frame_table"]["order"]); print(V["group_parity"]);
print(V["container"]["length"], V["container"]["toc_offset"], V["container"]["toc_length"], V["container"]["padme_target"])
