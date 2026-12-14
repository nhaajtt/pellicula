import json, struct, pyrage, hashlib
from model import *
V = {}
sid = bytes.fromhex("0102030405060708")
# 1. header
h = header(8, sid, 300, 223, 32, 8, 0x01, 1, 0, 123456789)
V["header"] = {"fields": {"version": 2, "profile": 8, "stream_id": sid.hex(), "sequence": 300, "k": 223, "m": 32, "depth": 8, "flags": 1, "hold": 1, "volume": 0, "stream_length": 123456789}, "raw28": h[:28].hex(), "crc32c": h[28:32].hex(), "rs_parity32": h[32:].hex(), "encoded64": h.hex()}
# 2. reed-solomon
V["reed_solomon"] = {"data": bytes(range(32)).hex(), "parity_32": rs_parity(bytes(range(32)), 32).hex(), "data2": b"123456789".hex(), "parity_4_of_data2": rs_parity(b"123456789", 4).hex()}
# 3. frame table
tab = frame_table(11, 3, 2, 2)
V["frame_table"] = {"k": 3, "m": 2, "depth": 2, "data_frames": 11, "p": 4, "order": [("d%d" % t[1]) if t[0] == 'd' else "p(sb%d,g%d,row%d)" % (t[1], t[2], t[3]) for t in tab]}
# 4. group parity
frames = [bytes([1, 2, 3, 4]), bytes([5, 6, 7, 8]), bytes([250, 251, 252, 253])]
V["group_parity"] = {"data_frames": [f.hex() for f in frames], "m": 2, "parity_frames": [f.hex() for f in group_parity(frames, 2)]}
# 5. container
entries = [("dir", "docs"), ("file", "docs/hello.txt", b"hello\n" * 50, True), ("file", "empty", b"", True), ("file", "bytes.bin", bytes(range(256)) * 2, True)]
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
json.dump(V, open("vectors.json", "w"), indent=1)
print({k: (len(json.dumps(v))) for k, v in V.items()})
print(V["header"]["encoded64"]); print(V["reed_solomon"]); print(V["frame_table"]["order"]); print(V["group_parity"]);
print(V["container"]["length"], V["container"]["toc_offset"], V["container"]["toc_length"], V["container"]["padme_target"])
