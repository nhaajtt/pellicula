"""A small model of Format 2, written from docs/FORMAT-2.md and docs/FORMAT.md.
It makes the test vectors and the numbers quoted in the specification. Not a decoder."""
import struct, math, hashlib

# ---------- GF(256), Reed-Solomon, CRC-32C (FORMAT.md) ----------
EXP, LOG = [0] * 512, [0] * 256
x = 1
for i in range(255):
    EXP[i] = x; LOG[x] = i
    x <<= 1
    if x & 0x100: x ^= 0x11D
for i in range(255, 512): EXP[i] = EXP[i - 255]
def gmul(a, b): return 0 if a == 0 or b == 0 else EXP[LOG[a] + LOG[b]]

def rs_parity(data: bytes, r: int) -> bytes:
    """Parity of a systematic code with generator (x-2^0)...(x-2^(r-1)): remainder of data*x^r."""
    g = [1]
    for i in range(r):
        ng = [0] * (len(g) + 1)
        for j, c in enumerate(g):
            ng[j] ^= c
            ng[j + 1] ^= gmul(c, EXP[i])
        g = ng            # highest degree first; leading coefficient 1
    rem = [0] * r
    for b in data:
        f = b ^ rem[0]
        rem = rem[1:] + [0]
        if f:
            for j in range(r): rem[j] ^= gmul(g[j + 1], f)
    return bytes(rem)

def crc32c(data: bytes) -> int:
    crc = 0xFFFFFFFF
    for byte in data:
        crc ^= byte
        for _ in range(8): crc = (crc >> 1) ^ (0x82F63B78 if crc & 1 else 0)
    return crc ^ 0xFFFFFFFF
assert crc32c(b"123456789") == 0xE3069283

# ---------- frame header, version 2 ----------
FINAL, KIND_SHIFT = 0x01, 1
def header(profile, stream_id, seq, k, m, depth, flags, hold, volume, stream_len=0, version=2):
    body = (b"PL" + bytes([version, profile]) + stream_id + struct.pack(">I", seq) +
            bytes([k, m, depth, flags, hold]) + struct.pack(">H", volume) + stream_len.to_bytes(5, "big"))
    assert len(body) == 28
    raw = body + struct.pack(">I", crc32c(body))
    return raw + rs_parity(raw, 32)

# ---------- layout of a stream (superblocks, groups) ----------
P = {4: 13376, 8: 3341, 16: 665}
def data_frames(stream_len, payload): return max(1, -(-stream_len // payload))

def frame_table(n_data, k, m, depth):
    """List over body frames in order: ('d', n) data frame n, or ('p', b, g, t) parity row t of group g
    in superblock b. Data frame n is bytes [n*P, (n+1)*P) of the stream."""
    out, q, b, n = [], depth * k, 0, 0
    while n < n_data:
        r = min(q, n_data - n)                       # data frames in this superblock
        out += [('d', n + i) for i in range(r)]
        df = min(depth, r)                            # groups that have data
        out += [('p', b, g, t) for t in range(m) for g in range(df)]
        n += r; b += 1
    return out

def locate(n, k, m, depth, n_data):
    """Where data frame n sits: (superblock b, position i, group g, index j in group, seq)."""
    q = depth * k
    b, i = divmod(n, q)
    r = min(q, n_data - b * q)
    df = min(depth, r)
    seq = b * (q + depth * m) + i                    # earlier superblocks are full
    return b, i, i % df, i // df, seq

def superblock_starts(n_data, k, m, depth):
    q, starts, seq, n = depth * k, [], 0, 0
    while n < n_data:
        r = min(q, n_data - n); starts.append((seq, n, r))
        seq += r + m * min(depth, r); n += r
    return starts, seq                                # seq now = total body frames

# ---------- container inside the encryption ----------
def padme_len(L):
    if L < 2: return L
    e = L.bit_length() - 1
    s = e.bit_length()
    z = e - s
    return ((L + (1 << z) - 1) >> z) << z
# FORMAT.md: e = floor(log2 L), s = floor(log2 e) + 1, round up to a multiple of 2^(e - s)

def container(stream_id, entries, pad=True):
    """entries: list of ('dir', path) or ('file', path, content, compress_bool). Returns (plaintext, toc_offset, toc_len)."""
    import lz4.frame
    out = bytearray(b"PLC2" + bytes(4) + stream_id)
    toc = []
    for e in entries:
        path = e[1].encode()
        if e[0] == 'dir':
            toc.append((1, 0, path, 0, 0, len(out)))
            out += bytes([1]) + struct.pack(">H", len(path)) + path
        else:
            content, packed = e[2], False
            if e[3]:
                z = lz4.frame.compress(content, block_linked=False, content_checksum=False)
                if len(z) < len(content): content, packed = z, True
            toc.append((2, 1 if packed else 0, path, len(e[2]), len(content), len(out)))
            out += bytes([2, 1 if packed else 0]) + struct.pack(">H", len(path)) + path + struct.pack(">QQ", len(e[2]), len(content)) + content
    tocb = bytearray(b"PLT2" + struct.pack(">I", len(toc)))
    for typ, flags, path, size, stored, off in toc:
        tocb += bytes([typ, flags]) + struct.pack(">H", len(path)) + path + struct.pack(">QQQ", size, stored, off)
    toc_offset = len(out)
    out += tocb
    total = len(out) + 16
    target = padme_len(total) if pad else total
    out += bytes(target - total)
    out += b"PLE2" + struct.pack(">QI", toc_offset, len(tocb))
    return bytes(out), toc_offset, len(tocb)

# ---------- frame body and picture (FORMAT.md; unchanged in format 2) ----------
import numpy as np
LAYOUT = {4: (480, 258, 60), 8: (240, 129, 15), 16: (120, 64, 3)}      # cols, rows, codewords n

def body_bytes(profile, payload: bytes) -> bytes:
    cols, rows, n = LAYOUT[profile]
    assert len(payload) == P[profile]
    block = payload + struct.pack(">I", crc32c(payload))
    assert len(block) == n * 223
    cws = [block[i * 223:(i + 1) * 223] + rs_parity(block[i * 223:(i + 1) * 223], 32) for i in range(n)]
    out = bytearray(n * 255)
    for i, cw in enumerate(cws):
        for t, b in enumerate(cw): out[t * n + i] = b
    return bytes(out)

def render(profile, header64: bytes, payload: bytes) -> np.ndarray:
    """1920x1080 luma: dark cells 24, bright cells 232, everything else 128."""
    img = np.full((1080, 1920), 128, np.uint8)
    def draw(top, cell, cols, rows, data):
        bits = np.unpackbits(np.frombuffer(data, np.uint8))
        total = cols * rows
        fill = np.arange(len(bits), total) % 2            # 0,1,0,1 by cell index after the data
        allb = np.concatenate([bits, fill]).astype(np.uint8)[:total]
        grid = np.where(allb.reshape(rows, cols) == 1, 232, 24).astype(np.uint8)
        img[top:top + rows * cell, :cols * cell] = np.kron(grid, np.ones((cell, cell), np.uint8))
    draw(0, 8, 240, 3, header64)
    draw(1056, 8, 240, 3, header64)
    cols, rows, _ = LAYOUT[profile]
    draw(24, 1920 // cols, cols, rows, body_bytes(profile, payload))
    return img

def header_v1(profile, stream_id, seq, k, m, final_len=None):
    body = (b"PL\x01" + bytes([profile]) + stream_id + struct.pack(">I", seq) + bytes([k, m, 1 if final_len is not None else 0, 0]) +
            struct.pack(">Q", final_len or 0))
    raw = body + struct.pack(">I", crc32c(body))
    return raw + rs_parity(raw, 32)

def group_parity(frames, m):
    """frames: list of equal-length byte strings (the k data frames of a group). Returns the m parity frames."""
    L = len(frames[0])
    cols = [rs_parity(bytes(f[j] for f in frames), m) for j in range(L)]
    return [bytes(cols[j][t] for j in range(L)) for t in range(m)]

# ---------- age v1, just enough to read a chunk without reading the others ----------
import base64, hashlib
from cryptography.hazmat.primitives.ciphers.aead import ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.hkdf import HKDF
from cryptography.hazmat.primitives import hashes, hmac as chmac
CHUNK, TAG = 65536, 16

def b64d(s): return base64.b64decode(s + "=" * (-len(s) % 4))

def age_open_passphrase(data: bytes, passphrase: str):
    """Returns (payload_key, payload_start). payload_start = header length + 16-byte nonce."""
    end = data.index(b"\n--- ") + 1
    mac_line_end = data.index(b"\n", end)
    header_len = mac_line_end + 1
    lines = data[:end].split(b"\n")
    assert lines[0] == b"age-encryption.org/v1"
    _, kind, salt, logn = lines[1].split(b" ")
    assert kind == b"scrypt"
    body = b64d(lines[2].decode())
    wrap = hashlib.scrypt(passphrase.encode(), salt=b"age-encryption.org/v1/scrypt" + b64d(salt.decode()), n=1 << int(logn), r=8, p=1, maxmem=2**31 - 1, dklen=32)
    file_key = ChaCha20Poly1305(wrap).decrypt(bytes(12), body, None)
    mac_key = HKDF(hashes.SHA256(), 32, None, b"header").derive(file_key)
    h = chmac.HMAC(mac_key, hashes.SHA256()); h.update(data[:end + 3]); h.verify(b64d(data[end + 4:mac_line_end].decode()))
    nonce = data[header_len:header_len + 16]
    payload_key = HKDF(hashes.SHA256(), 32, nonce, b"payload").derive(file_key)
    return payload_key, header_len + 16, header_len

def chunk_open(key, i, ct, last):
    return ChaCha20Poly1305(key).decrypt(i.to_bytes(11, "big") + bytes([1 if last else 0]), ct, None)

def plain_len(stream_len, payload_start):
    n, rem = divmod(stream_len - payload_start, CHUNK + TAG)
    return n * CHUNK + (rem - TAG if rem else 0)
