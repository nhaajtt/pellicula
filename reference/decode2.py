"""A second, independent decoder for format 2 videos.

Written from docs/FORMAT-2.md and docs/FORMAT.md alone, and sharing no code with the
program or with research/format2/model.py. It reads the headers, rebuilds frames that
are lost from the other frames of their group (erasures only: a frame whose checksum
fails counts as lost), opens the age file, reads the container, checks the table
against the records and writes the files. It is slow; use the real program for real work.

    python decode2.py VIDEO [VIDEO ...] OUTPUT_DIR (--identity KEYFILE | --passphrase-file FILE)

Needs ffmpeg on the path and the packages in requirements.txt.
"""

import argparse
import pathlib
import struct
import subprocess
import sys

import lz4.frame
import numpy as np
import pyrage

WIDTH, HEIGHT, BAND = 1920, 1080, 24
CODEWORD, DATA = 255, 223
PAYLOAD = {4: 13376, 8: 3341, 16: 665}
CHUNK, TAG = 65536, 16

# ---------------------------------------------------------------- GF(2^8), CRC-32C
EXP, LOG = [0] * 512, [0] * 256
_x = 1
for _i in range(255):
    EXP[_i], LOG[_x] = _x, _i
    _x <<= 1
    if _x & 0x100:
        _x ^= 0x11D
for _i in range(255, 512):
    EXP[_i] = EXP[_i - 255]


def mul(a, b):
    return 0 if a == 0 or b == 0 else EXP[LOG[a] + LOG[b]]


def inv(a):
    return EXP[255 - LOG[a]]


def crc32c(data: bytes) -> int:
    crc = 0xFFFFFFFF
    for byte in data:
        crc ^= byte
        for _ in range(8):
            crc = (crc >> 1) ^ (0x82F63B78 if crc & 1 else 0)
    return crc ^ 0xFFFFFFFF


def fill_erasures(word, erased, r):
    """word: codeword with r parity bytes (roots 2^0..2^(r-1)); fill the erased positions."""
    n = len(word)
    xs = [EXP[(n - 1 - p) % 255] for p in erased]            # locators
    synd = []
    for j in range(r):
        s = 0
        for i, c in enumerate(word):
            if c and i not in erased:
                s ^= mul(c, EXP[(j * (n - 1 - i)) % 255])
        synd.append(s)
    gamma = [1]                                               # prod (1 + X x), lowest degree first
    for x in xs:
        nxt = [0] * (len(gamma) + 1)
        for d, c in enumerate(gamma):
            nxt[d] ^= c
            nxt[d + 1] ^= mul(c, x)
        gamma = nxt
    omega = [0] * r
    for d in range(r):
        for e, c in enumerate(gamma):
            if d - e >= 0:
                omega[d] ^= mul(c, synd[d - e])
    for p, x in zip(erased, xs):
        xi = inv(x)
        num = 0
        for d, c in enumerate(omega):
            num ^= mul(c, EXP[(LOG[xi] * d) % 255]) if c else 0
        den = 0
        for d in range(1, len(gamma), 2):                     # formal derivative in characteristic 2
            den ^= mul(gamma[d], EXP[(LOG[xi] * (d - 1)) % 255]) if gamma[d] else 0
        word[p] = mul(x, mul(num, inv(den)))
    return word


def rebuild_group(frames, data_count, r, length):
    """frames: list of data_count + r frames or None. Returns the data frames."""
    missing = [i for i, f in enumerate(frames) if f is None]
    if not [i for i in missing if i < data_count]:
        return frames[:data_count]
    if len(missing) > r:
        return None
    out = [bytearray(length) for _ in frames]
    for i, f in enumerate(frames):
        if f is not None:
            out[i][:] = f
    for x in range(length):
        word = [out[i][x] if frames[i] is not None else 0 for i in range(len(frames))]
        fill_erasures(word, missing, r)
        for i in missing:
            out[i][x] = word[i]
    return [bytes(f) for f in out[:data_count]]


# ---------------------------------------------------------------- frames
def levels(region, cell):
    rows, cols, edge = region.shape[0] // cell, region.shape[1] // cell, cell // 4
    grid = region[: rows * cell, : cols * cell].reshape(rows, cell, cols, cell)
    return grid[:, edge: cell - edge, :, edge: cell - edge].mean(axis=(1, 3)).ravel()


def to_bytes(bits):
    return np.packbits(bits[: len(bits) // 8 * 8].astype(np.uint8)).tobytes()


def read_header(frame):
    """(fields, threshold) of a version 2 frame whose envelope checks, else None."""
    cells = (levels(frame[:BAND], 8)[:512] + levels(frame[HEIGHT - BAND:], 8)[:512]) / 2
    low, high = np.percentile(cells, [10, 90])
    bits = cells > (low + high) / 2
    raw = to_bytes(bits)[:32]
    if raw[:2] != b"PL" or crc32c(raw[:28]) != struct.unpack(">I", raw[28:32])[0]:
        return None
    if raw[2] != 2:
        raise SystemExit(f"This video was made in format {raw[2]}.")
    profile, stream, seq, k, m, depth, flags, hold, volume = struct.unpack(">B8sIBBBBBH", raw[3:23])
    length = int.from_bytes(raw[23:28], "big")
    if flags & 0x08:
        raise SystemExit("unknown frame kind or flag")
    kind = (flags >> 1) & 3
    if kind == 3 or profile not in PAYLOAD:
        raise SystemExit("unknown frame kind")
    if depth not in (1, 7, 11, 13):
        raise SystemExit("unknown group depth")
    threshold = (cells[~bits].mean() + cells[bits].mean()) / 2
    return dict(profile=profile, stream=stream, seq=seq, k=k, m=m, depth=depth, kind=kind,
                length=length if flags & 1 else None), threshold


def read_body(frame, cell, threshold):
    body_levels = levels(frame[BAND: HEIGHT - BAND], cell)
    n = len(body_levels) // 8 // CODEWORD
    body = np.frombuffer(to_bytes(body_levels[: n * CODEWORD * 8] > threshold), np.uint8)
    block = body.reshape(CODEWORD, n)[:DATA].T.tobytes()
    payload, check = block[:-4], block[-4:]
    return payload if crc32c(payload) == struct.unpack(">I", check)[0] else None


def read_one(path, body, copy, lock, final):
    pipe = subprocess.Popen(["ffmpeg", "-v", "error", "-i", path, "-vf", f"scale={WIDTH}:{HEIGHT}",
                             "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"], stdout=subprocess.PIPE)
    while len(raw := pipe.stdout.read(WIDTH * HEIGHT)) == WIDTH * HEIGHT:
        frame = np.frombuffer(raw, np.uint8).reshape(HEIGHT, WIDTH).astype(np.float32)
        found = read_header(frame)
        if found is None:
            continue
        h, threshold = found
        if h["kind"] == 1:
            continue                                          # the leader: nothing to read
        if h["kind"] == 0 and lock is None:
            lock = (h["profile"], h["stream"], h["k"], h["m"], h["depth"])
        if lock is None or (h["profile"], h["stream"]) != lock[:2]:
            continue
        if h["length"] is not None:
            final = h["length"]
        store = body if h["kind"] == 0 else copy
        if h["kind"] == 0 and (h["profile"], h["stream"], h["k"], h["m"], h["depth"]) != lock:
            continue
        if h["kind"] == 2:
            store["k"] = h["k"]
        if h["seq"] not in store:
            payload = read_body(frame, h["profile"], threshold)
            if payload is not None:
                store[h["seq"]] = payload
    if pipe.wait() != 0:
        raise SystemExit("ffmpeg failed")
    return lock, final


def read_video(paths):
    """Read the frames of one video, or of the volumes of one stream (any order: the sequence
    number in each header says where a frame belongs). Frames of another stream are ignored."""
    body, copy, lock, final = {}, {}, None, None
    for path in ([paths] if isinstance(paths, str) else paths):
        lock, final = read_one(path, body, copy, lock, final)
    if lock is None or final is None:
        raise SystemExit("no complete stream found: the end of the video is missing")
    return lock, final, body, copy


# ---------------------------------------------------------------- layout and repair (FORMAT-2.md 4)
def group_count(r, n, k, depth):
    """Groups of a superblock with r data frames in a stream of n (FORMAT-2.md 4): 1 when r <= k,
    r when r < 7, else 7, 11 or 13: the largest that is at most min(depth, r) when the stream has a
    full superblock, in a shorter one the smallest that is at least ceil(r / k) (the largest that fits
    if none)."""
    if r <= k:
        return 1
    if r < 7:
        return r
    fit = max(x for x in (7, 11, 13) if x <= min(depth, r))
    if n >= depth * k:
        return fit
    c = -(-r // k)
    return next((x for x in (7, 11, 13) if c <= x <= fit), fit)


def stream_bytes(lock, length, body, copy):
    profile, _, k, m, depth = lock
    p = PAYLOAD[profile]
    n = max(1, -(-length // p))
    q = depth * k
    data = {}
    b = 0
    while b * q < n:
        first, r = b * q, min(q, n - b * q)
        e = group_count(r, n, k, depth)
        start = b * (q + depth * m)
        for g in range(e):
            members = [first + g + j * e for j in range(-(-(r - g) // e))]
            frames = [body.get(start + (x - first)) for x in members]
            frames += [body.get(start + r + t * e + (g - r) % e) for t in range(m)]
            fixed = rebuild_group(frames, len(members), m, p)
            for x, f in zip(members, fixed or [None] * len(members)):
                data[x] = f
        b += 1
    out = bytearray()
    kh = copy.get("k")
    for x in range(n):
        f = data.get(x)
        if f is None and kh and x < kh:
            frames = [copy.get(i) for i in range(kh + 8)]
            fixed = rebuild_group(frames, kh, 8, p)
            f = fixed[x] if fixed else None
        if f is None:
            raise SystemExit(f"data frame {x} is lost beyond repair")
        out += f
    return bytes(out[:length])


# ---------------------------------------------------------------- container (FORMAT-2.md 5)
def padme(length):
    if length < 2:
        return length
    e = length.bit_length() - 1
    z = e - e.bit_length()
    return ((length + (1 << z) - 1) >> z) << z


def read_extra(buf, at, directory):
    (n,) = struct.unpack_from(">H", buf, at)
    raw = buf[at: at + 2 + n]
    items, pos, last, mtime, exe = raw[2:], 0, -1, None, False
    while pos < len(items):
        kind, ln = struct.unpack_from(">BH", items, pos)
        value = items[pos + 3: pos + 3 + ln]
        if kind <= last or len(value) != ln:
            raise SystemExit("bad extra")
        last = kind
        if kind == 1 and ln == 8:
            (mtime,) = struct.unpack(">q", value)
        elif kind == 2 and ln == 0 and not directory:
            exe = True
        elif kind in (1, 2) or kind >= 128:
            raise SystemExit("bad or newer extra")
        pos += 3 + ln
    return raw, mtime, exe, at + 2 + n


def check_path(path):
    parts = path.split("/")
    if len(path.encode()) > 1024 or len(parts) > 64:
        raise SystemExit("bad path")
    for part in parts:
        if not part or part in (".", "..") or len(part.encode()) > 255 or part[-1] in ". " or \
                any(c in '/\\:<>"|?*' or ord(c) < 32 for c in part) or \
                part.split(".")[0].rstrip(" ").upper() in {"CON", "PRN", "AUX", "NUL"} | {f"{a}{i}" for a in ("COM", "LPT") for i in range(1, 10)}:
            raise SystemExit(f"unsafe name {path!r}")


def extract(plain, stream_id, out):
    if plain[:8] != b"PLC2\0\0\0\0" or plain[8:16] != stream_id:
        raise SystemExit("not this video's container")
    toc_off, toc_len = struct.unpack(">QI", plain[-12:])
    if plain[-16:-12] != b"PLE2" or padme(toc_off + toc_len + 16) != len(plain) or any(plain[toc_off + toc_len: -16]):
        raise SystemExit("bad trailer or padding")
    if len(plain) > CHUNK and len(plain) % CHUNK and len(plain) % CHUNK < 16:
        raise SystemExit("trailer would straddle two chunks")
    records, at = [], 16
    while at < toc_off:
        start, tag = at, plain[at]
        at += 1
        flags = plain[at] if tag == 2 else 0
        at += 1 if tag == 2 else 0
        (ln,) = struct.unpack_from(">H", plain, at)
        path = plain[at + 2: at + 2 + ln].decode()
        raw, mtime, exe, at = read_extra(plain, at + 2 + ln, tag == 1)
        size = stored = 0
        data = b""
        if tag == 2:
            size, stored = struct.unpack_from(">QQ", plain, at)
            data = plain[at + 16: at + 16 + stored]
            at += 16 + stored
        records.append((tag, flags, path, raw, size, stored, start, data, mtime, exe))
    if at != toc_off or plain[toc_off: toc_off + 4] != b"PLT2":
        raise SystemExit("records do not end at the table")
    (count,) = struct.unpack_from(">I", plain, toc_off + 4)
    pos = toc_off + 8
    if count != len(records):
        raise SystemExit("table and records differ in number")
    for tag, flags, path, raw, size, stored, start, _, _, _ in records:
        t, f, ln = struct.unpack_from(">BBH", plain, pos)
        tpath = plain[pos + 4: pos + 4 + ln].decode()
        traw, _, _, pos = read_extra(plain, pos + 4 + ln, tag == 1)
        tsize, tstored, toff = struct.unpack_from(">QQQ", plain, pos)
        pos += 24
        if (t, f, tpath, traw, tsize, tstored, toff) != (tag, flags, path, raw, size, stored, start):
            raise SystemExit(f"table differs from the record of {path}")
    if pos != toc_off + toc_len:
        raise SystemExit("table length")
    out.mkdir()
    seen = set()
    for tag, flags, path, _, size, stored, _, data, mtime, exe in records:
        check_path(path)
        if path.lower() in seen:
            raise SystemExit("duplicate")
        seen.add(path.lower())
        target = out / path
        if tag == 1:
            target.mkdir()
            continue
        content = lz4.frame.decompress(data) if flags & 1 else data
        if len(content) != size:
            raise SystemExit(f"{path}: wrong size")
        target.write_bytes(content)
        if mtime is not None:
            import os
            os.utime(target, (mtime, mtime))
    return len(records)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("paths", nargs="+", help="VIDEO [VIDEO ...] OUTPUT_DIR (all volumes of one stream)")
    ap.add_argument("--identity")
    ap.add_argument("--passphrase-file")
    ap.add_argument("--selftest", action="store_true")
    a = ap.parse_args()
    lock, length, body, copy = read_video(a.paths[:-1])
    sealed = stream_bytes(lock, length, body, copy)
    if a.passphrase_file:
        plain = pyrage.passphrase.decrypt(sealed, pathlib.Path(a.passphrase_file).read_text().strip())
    else:
        key = [l for l in pathlib.Path(a.identity).read_text().splitlines() if l.startswith("AGE-SECRET-KEY")][0]
        if key.startswith("AGE-SECRET-KEY-PQ"):
            plain = subprocess.run(["age", "-d", "-i", a.identity], input=sealed, capture_output=True, check=True).stdout
        else:
            plain = pyrage.decrypt(sealed, [pyrage.x25519.Identity.from_str(key)])
    print(extract(plain, lock[1], pathlib.Path(a.paths[-1])), "entries")


if __name__ == "__main__":
    main()
