"""A second, independent decoder for Pellicula videos.

Written from docs/FORMAT.md alone, to show that the document is enough to
read the format. It is deliberately simple: it repairs nothing, so it reads
only videos that came through undamaged, and it is slow. Use the real program
for anything else.

    python decode.py VIDEO [VIDEO...] OUTPUT_DIR (--identity KEYFILE | --passphrase-file FILE)

Needs ffmpeg on the path and the packages in requirements.txt. A hybrid\npost-quantum key (AGE-SECRET-KEY-PQ-...) is opened by the official `age`\nprogram (1.3 or later), which must be on the path.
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
FORBIDDEN = set('/\\:<>"|?*')
DEVICES = {"CON", "PRN", "AUX", "NUL"} | {f"{n}{i}" for n in ("COM", "LPT") for i in range(1, 10)}


def crc32c(data: bytes) -> int:
    crc = 0xFFFFFFFF
    for byte in data:
        crc ^= byte
        for _ in range(8):
            crc = (crc >> 1) ^ (0x82F63B78 if crc & 1 else 0)
    return crc ^ 0xFFFFFFFF


assert crc32c(b"123456789") == 0xE3069283


def levels(region: np.ndarray, cell: int) -> np.ndarray:
    """Mean of the inner part of every cell, row by row."""
    rows, cols, edge = region.shape[0] // cell, region.shape[1] // cell, cell // 4
    grid = region[: rows * cell, : cols * cell].reshape(rows, cell, cols, cell)
    return grid[:, edge : cell - edge, :, edge : cell - edge].mean(axis=(1, 3)).ravel()


def to_bytes(bits: np.ndarray) -> bytes:
    return np.packbits(bits[: len(bits) // 8 * 8].astype(np.uint8)).tobytes()


def read_header(frame: np.ndarray):
    """Return (fields, body threshold) or None if this is not a frame."""
    cells = (levels(frame[:BAND], 8)[:512] + levels(frame[HEIGHT - BAND :], 8)[:512]) / 2
    low, high = np.percentile(cells, [10, 90])
    bits = cells > (low + high) / 2
    raw = to_bytes(bits)[:32]
    if raw[:3] != b"PL\x01" or crc32c(raw[:28]) != struct.unpack(">I", raw[28:32])[0]:
        return None
    profile, stream, sequence, k, m, flags, reserved, length = struct.unpack(">B8sIBBBBQ", raw[3:28])
    if profile not in (4, 8, 16) or k < 1 or k + m > 255 or flags > 1 or reserved:
        return None
    threshold = (cells[~bits].mean() + cells[bits].mean()) / 2
    return (profile, stream, sequence, k, m, length if flags else None), threshold


def read_body(frame: np.ndarray, cell: int, threshold: float) -> bytes:
    """The payload of a frame; raises if it is not intact."""
    body_levels = levels(frame[BAND : HEIGHT - BAND], cell)
    n = len(body_levels) // 8 // CODEWORD
    body = np.frombuffer(to_bytes(body_levels[: n * CODEWORD * 8] > threshold), np.uint8)
    block = body.reshape(CODEWORD, n)[:DATA].T.tobytes()  # byte t of codeword i is at t * n + i
    payload, check = block[:-4], block[-4:]
    if crc32c(payload) != struct.unpack(">I", check)[0]:
        raise SystemExit("a frame is damaged; this decoder does not repair")
    return payload


def read_stream(videos: list[str]) -> bytes:
    payloads, shape, total = {}, None, None
    for video in videos:
        pipe = subprocess.Popen(
            ["ffmpeg", "-v", "error", "-i", video, "-vf", f"scale={WIDTH}:{HEIGHT}",
             "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"], stdout=subprocess.PIPE)
        while len(raw := pipe.stdout.read(WIDTH * HEIGHT)) == WIDTH * HEIGHT:
            frame = np.frombuffer(raw, np.uint8).reshape(HEIGHT, WIDTH).astype(np.float32)
            if (found := read_header(frame)) is None:
                continue
            (profile, stream, sequence, k, m, length), threshold = found
            shape = shape or (profile, stream, k, m)
            if shape != (profile, stream, k, m) or sequence in payloads:
                continue
            if sequence % (k + m) < k:  # parity frames are not needed without damage
                payloads[sequence] = read_body(frame, profile, threshold)
            total = length if length is not None else total
        if pipe.wait() != 0:
            raise SystemExit("ffmpeg failed")
    if shape is None or total is None:
        raise SystemExit("no complete stream found")
    _, _, k, m = shape
    out, group = bytearray(), 0
    while len(out) < total:
        for position in range(k):
            if len(out) >= total:
                break
            out += payloads[group * (k + m) + position]
        group += 1
    return bytes(out[:total])


def decompress(data: bytes) -> bytes:
    unpacker = lz4.frame.LZ4FrameDecompressor()
    plain, rest = unpacker.decompress(data), unpacker.unused_data
    if not unpacker.eof:
        raise SystemExit("compressed stream is cut short")
    while rest:  # padding: empty skippable frames
        magic, size = struct.unpack("<II", rest[:8])
        if not 0x184D2A50 <= magic <= 0x184D2A5F or any(rest[8 : 8 + size]) or len(rest) < 8 + size:
            raise SystemExit("unexpected data after the compressed stream")
        rest = rest[8 + size :]
    return plain


def check_path(path: str) -> list[str]:
    parts = path.split("/")
    if len(path.encode()) > 1024 or len(parts) > 64:
        raise SystemExit(f"unsafe path {path!r}")
    for part in parts:
        if (part in ("", ".", "..") or FORBIDDEN & set(part) or any(ord(c) < 32 or ord(c) == 127 for c in part)
                or part[-1] in ". " or len(part.encode()) > 255 or part.split(".")[0].upper() in DEVICES):
            raise SystemExit(f"unsafe path {path!r}")
    return parts


def extract(archive: bytes, out: pathlib.Path) -> int:
    if archive[:5] != b"PLAR\x01":
        raise SystemExit("not an archive")
    out.mkdir()
    at, seen, dirs, files = 5, set(), set(), 0
    while (tag := archive[at]) != 0:
        (size,) = struct.unpack(">H", archive[at + 1 : at + 3])
        path = archive[at + 3 : at + 3 + size].decode()
        at += 3 + size
        parts, folded = check_path(path), path.lower()
        if folded in seen or (len(parts) > 1 and folded.rsplit("/", 1)[0] not in dirs):
            raise SystemExit(f"unsafe entry {path!r}")
        seen.add(folded)
        target = out.joinpath(*parts)
        if tag == 1:
            target.mkdir()
            dirs.add(folded)
        elif tag == 2:
            (length,) = struct.unpack(">Q", archive[at : at + 8])
            with open(target, "xb") as file:
                file.write(archive[at + 8 : at + 8 + length])
            at += 8 + length
            files += 1
        else:
            raise SystemExit("unknown entry type")
    if at + 1 != len(archive):
        raise SystemExit("data after the end of the archive")
    return files


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("videos", nargs="+")
    parser.add_argument("output", type=pathlib.Path)
    key = parser.add_mutually_exclusive_group(required=True)
    key.add_argument("--identity")
    key.add_argument("--passphrase-file")
    args = parser.parse_args()

    sealed = read_stream(args.videos)
    if args.identity:
        lines = pathlib.Path(args.identity).read_text().split()
        secret = next(word for word in lines if word.startswith("AGE-SECRET-KEY-"))
        if secret.startswith("AGE-SECRET-KEY-PQ-"):
            # Hybrid post-quantum keys: pyrage does not read them yet, so use the official program.
            done = subprocess.run(["age", "--decrypt", "--identity", args.identity], input=sealed, capture_output=True)
            if done.returncode:
                raise SystemExit("age could not open the stream: " + done.stderr.decode(errors="replace"))
            packed = done.stdout
        else:
            packed = pyrage.decrypt(sealed, [pyrage.x25519.Identity.from_str(secret)])
    else:
        phrase = pathlib.Path(args.passphrase_file).read_text().splitlines()[0]
        packed = pyrage.passphrase.decrypt(sealed, phrase)
    files = extract(decompress(packed), args.output)
    print(f"{files} files from {len(sealed)} encrypted bytes", file=sys.stderr)


if __name__ == "__main__":
    main()
