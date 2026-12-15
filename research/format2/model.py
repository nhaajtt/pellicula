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

def groups_in(r, n_data, k, depth):
    """Number of groups e of a superblock with r data frames (FORMAT-2.md 4): 1 when r <= k, r when
    r < 7, else one of 7, 11, 13 (no factor in common with a frame rate): the largest that is at most
    min(D, r) when the stream has a full superblock, in a shorter stream (N < Q) the smallest that is
    at least c = ceil(r/k) (the largest that fits if none)."""
    if r <= k: return 1
    if r < 7: return r
    fit = max(x for x in (7, 11, 13) if x <= min(depth, r))
    if n_data >= depth * k: return fit
    c = -(-r // k)
    return next((x for x in (7, 11, 13) if c <= x <= fit), fit)

def frame_table(n_data, k, m, depth):
    """List over body frames in order: ('d', n) data frame n, or ('p', b, g, t) parity row t of group g
    in superblock b. Data frame n is bytes [n*P, (n+1)*P) of the stream."""
    out, q, b, n = [], depth * k, 0, 0
    while n < n_data:
        r = min(q, n_data - n)                       # data frames in this superblock
        out += [('d', n + i) for i in range(r)]
        df = groups_in(r, n_data, k, depth)          # groups that have data
        out += [('p', b, (r + j) % df, j // df) for j in range(m * df)]
        n += r; b += 1
    return out

def locate(n, k, m, depth, n_data):
    """Where data frame n sits: (superblock b, position i, group g, index j in group, seq)."""
    q = depth * k
    b, i = divmod(n, q)
    r = min(q, n_data - b * q)
    df = groups_in(r, n_data, k, depth)
    seq = b * (q + depth * m) + i                    # earlier superblocks are full
    return b, i, i % df, i // df, seq

def superblock_starts(n_data, k, m, depth):
    q, starts, seq, n = depth * k, [], 0, 0
    while n < n_data:
        r = min(q, n_data - n); starts.append((seq, n, r))
        seq += r + m * groups_in(r, n_data, k, depth); n += r
    return starts, seq                                # seq now = total body frames

# ---------- container inside the encryption ----------
def padme_len(L):
    if L < 2: return L
    e = L.bit_length() - 1
    s = e.bit_length()
    z = e - s
    return ((L + (1 << z) - 1) >> z) << z
# FORMAT.md: e = floor(log2 L), s = floor(log2 e) + 1, round up to a multiple of 2^(e - s)

def extra_bytes(mtime=None, exe=False):
    """extra = length:u16 (type:u8 length:u16 value)*, types ascending (FORMAT-2.md 5)."""
    items = b""
    if mtime is not None: items += bytes([1]) + struct.pack(">Hq", 8, mtime)
    if exe: items += bytes([2]) + struct.pack(">H", 0)
    return struct.pack(">H", len(items)) + items

def container(stream_id, entries, pad=True):
    """entries: ('dir', path[, mtime]) or ('file', path, content, compress_bool[, mtime[, exe]]). Returns (plaintext, toc_offset, toc_len)."""
    import lz4.frame
    out = bytearray(b"PLC2" + bytes(4) + stream_id)
    toc = []
    for e in entries:
        path = e[1].encode()
        if e[0] == 'dir':
            ex = extra_bytes(e[2] if len(e) > 2 else None)
            toc.append((1, 0, path, ex, 0, 0, len(out)))
            out += bytes([1]) + struct.pack(">H", len(path)) + path + ex
        else:
            content, packed = e[2], False
            if e[3]:
                z = lz4.frame.compress(content, block_linked=False, content_checksum=False)
                if len(z) < len(content): content, packed = z, True
            ex = extra_bytes(e[4] if len(e) > 4 else None, e[5] if len(e) > 5 else False)
            toc.append((2, 1 if packed else 0, path, ex, len(e[2]), len(content), len(out)))
            out += bytes([2, 1 if packed else 0]) + struct.pack(">H", len(path)) + path + ex + struct.pack(">QQ", len(e[2]), len(content)) + content
    tocb = bytearray(b"PLT2" + struct.pack(">I", len(toc)))
    for typ, flags, path, ex, size, stored, off in toc:
        tocb += bytes([typ, flags]) + struct.pack(">H", len(path)) + path + ex + struct.pack(">QQQ", size, stored, off)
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

def leader_frames(text: bytes):
    """The frames of the description in the leader (FORMAT-2.md, 8): (header64, payload) for k data frames
    and then k parity frames; kind 1, profile 16, stream id zero, hold 3, one group, every frame FINAL."""
    p = P[16]
    k = -(-len(text) // p)
    data = [text[i * p:(i + 1) * p].ljust(p, b"\0") for i in range(k)]
    out = []
    for i, payload in enumerate(data + group_parity(data, k)):
        out.append((header(16, bytes(8), i, k, k, 1, 0x03, 3, 0, len(text)), payload))
    return out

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

# ---------- cost of a small stream (FORMAT-2.md 4) ----------
SETTINGS = {"fast": (4, 1, 30), "balanced": (8, 1, 30), "safe": (8, 3, 30), "max": (4, 1, 60)}   # profile, hold, fps

def frames_format1(stream_len, payload, k, m):
    n = data_frames(stream_len, payload)
    return n + m * -(-n // k)

def frames_format2(stream_len, payload, k, m, depth, header_copy=True):
    """Body frames T plus the header copy (kh + 8), without the leader."""
    n = data_frames(stream_len, payload)
    _, total = superblock_starts(n, k, m, depth)
    kh = -(-(1700 + 16) // payload)
    return total + ((kh + 8) if header_copy else 0)

def seconds_table(k=223, m=32, depth=11, sizes=(10_000, 100_000, 1_000_000, 5_000_000, 20_000_000)):
    rows = []
    for name, (prof, hold, fps) in SETTINGS.items():
        for sz in sizes:
            p = P[prof]
            f1 = frames_format1(sz, p, k, m) * hold / fps
            f2 = frames_format2(sz, p, k, m, depth) * hold / fps
            old = frames_format2(sz, p, k, m, depth) if False else None
            rows.append((name, sz, round(f1, 1), round(f2, 1)))
    return rows

def padded_ok(L):
    """FORMAT-2.md 5: with the padding rule, the last 16 bytes of the container lie in the last age chunk."""
    t = padme_len(L)
    last = t % CHUNK or CHUNK
    return t <= CHUNK or last >= 16


def volume_of(seq, volume_len):
    """FORMAT-2.md 4, volumes: body frame `seq` lies in volume seq // L, L the volume length in
    video frames divided by hold, at least 1. The header copy stays in the last volume."""
    return seq // max(1, volume_len)


def volume_sizes(total_body, volume_len, copy_frames):
    """Body frames in each volume, the header copy counted in the last one."""
    n = max(1, volume_len)
    sizes = [min(n, total_body - v * n) for v in range(-(-total_body // n))]
    sizes[-1] += copy_frames
    return sizes

