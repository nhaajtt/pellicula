"""Measure how well grids of luma cells survive lossy video transcoding.

For every combination of cell size, number of grey levels and frame hold,
random data is drawn as a 1080p luma grid, pushed through a lossy encoder
at a target bitrate (optionally with a 720p round trip), decoded again and
compared with what was sent.

Output: results.csv next to this file, and a ranked table on stdout.

Usage: python measure.py [--quick]
"""

from __future__ import annotations

import argparse
import csv
import itertools
import math
import os
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path

import numpy as np

W, H, FPS = 1920, 1080, 30
TOTAL_FRAMES = 90
LO, HI = 24, 232  # grey range used for data, inside the 16..235 video range


@dataclass(frozen=True)
class Source:
    cell: int  # cell edge in pixels
    levels: int  # grey levels per cell (2 -> 1 bit, 4 -> 2 bits)
    hold: int  # how many video frames each data frame is repeated for

    @property
    def bits_per_cell(self) -> int:
        return int(math.log2(self.levels))

    @property
    def cols(self) -> int:
        return W // self.cell

    @property
    def rows(self) -> int:
        return H // self.cell

    @property
    def raw_bps(self) -> float:
        return self.cols * self.rows * self.bits_per_cell * FPS / self.hold


@dataclass(frozen=True)
class Channel:
    codec: str  # x264 | vp9 | av1
    kbps: int
    height: int  # 1080, or 720 for a down/up-scale round trip


def level_values(levels: int) -> np.ndarray:
    return np.round(np.linspace(LO, HI, levels)).astype(np.uint8)


def gray_code(n: np.ndarray) -> np.ndarray:
    return n ^ (n >> 1)


def make_frames(src: Source, rng: np.random.Generator) -> tuple[np.ndarray, np.ndarray]:
    """Return (symbols[n, rows, cols], video[frames, H, W])."""
    n_data = TOTAL_FRAMES // src.hold
    symbols = rng.integers(0, src.levels, size=(n_data, src.rows, src.cols), dtype=np.uint8)
    values = level_values(src.levels)[symbols]
    cells = np.repeat(np.repeat(values, src.cell, axis=1), src.cell, axis=2)
    video = np.full((n_data, H, W), 128, dtype=np.uint8)
    video[:, : cells.shape[1], : cells.shape[2]] = cells
    return symbols, np.repeat(video, src.hold, axis=0)


def encoder_args(ch: Channel) -> list[str]:
    rate = f"{ch.kbps}k"
    if ch.codec == "x264":
        return ["-c:v", "libx264", "-preset", "medium", "-b:v", rate,
                "-maxrate", f"{int(ch.kbps * 1.5)}k", "-bufsize", f"{ch.kbps * 2}k"]
    if ch.codec == "vp9":
        return ["-c:v", "libvpx-vp9", "-b:v", rate, "-deadline", "good",
                "-cpu-used", "5", "-row-mt", "1", "-threads", "4"]
    if ch.codec == "av1":
        return ["-c:v", "libsvtav1", "-preset", "9", "-b:v", rate]
    raise ValueError(ch.codec)


def transcode(video: np.ndarray, ch: Channel, workdir: Path, tag: str) -> tuple[np.ndarray, float]:
    """Encode and decode; return (decoded video, actual kbit/s)."""
    out = workdir / f"{tag}.mkv"
    scale = [] if ch.height == H else ["-vf", f"scale=-2:{ch.height}:flags=bicubic"]
    enc = ["ffmpeg", "-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "gray",
           "-s", f"{W}x{H}", "-r", str(FPS), "-i", "pipe:0", *scale,
           "-pix_fmt", "yuv420p", *encoder_args(ch), "-an", str(out)]
    subprocess.run(enc, input=video.tobytes(), check=True)
    kbps = out.stat().st_size * 8 / (len(video) / FPS) / 1000

    dec = ["ffmpeg", "-v", "error", "-i", str(out), "-vf", f"scale={W}:{H}:flags=bicubic",
           "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1"]
    raw = subprocess.run(dec, capture_output=True, check=True).stdout
    out.unlink()
    frames = np.frombuffer(raw, dtype=np.uint8).reshape(-1, H, W)
    return frames, kbps


def demodulate(frames: np.ndarray, src: Source) -> np.ndarray:
    """Average repeated frames, then the inner part of every cell, then slice."""
    n_data = len(frames) // src.hold
    held = frames[: n_data * src.hold].reshape(n_data, src.hold, H, W).mean(axis=1)
    c = src.cell
    grid = held[:, : src.rows * c, : src.cols * c].reshape(n_data, src.rows, c, src.cols, c)
    margin = c // 4  # drop the outer ring where neighbours bleed in
    inner = grid[:, :, margin : c - margin, :, margin : c - margin]
    means = inner.mean(axis=(2, 4))
    values = level_values(src.levels).astype(np.float64)
    return np.abs(means[..., None] - values).argmin(axis=-1).astype(np.uint8)


def binary_entropy(p: float) -> float:
    if p <= 0.0 or p >= 1.0:
        return 0.0
    return -p * math.log2(p) - (1 - p) * math.log2(1 - p)


def measure(src: Source, symbols: np.ndarray, video: np.ndarray, ch: Channel, workdir: Path) -> dict:
    tag = f"c{src.cell}l{src.levels}h{src.hold}-{ch.codec}-{ch.kbps}-{ch.height}"
    try:
        frames, kbps = transcode(video, ch, workdir, tag)
    except subprocess.CalledProcessError as err:
        return {"error": f"{tag}: ffmpeg failed ({err.returncode})"}
    if len(frames) != len(video):
        return {"error": f"{tag}: frame count {len(frames)} != {len(video)}"}
    got = demodulate(frames, src)
    diff = gray_code(got) ^ gray_code(symbols)
    bit_errors = int(np.unpackbits(diff).sum())
    total_bits = symbols.size * src.bits_per_cell
    ber = bit_errors / total_bits
    # Worst data frame matters more than the mean: one bad frame is one lost frame.
    per_frame = np.unpackbits(diff.reshape(len(diff), -1), axis=1).sum(axis=1)
    worst = float(per_frame.max()) / (symbols[0].size * src.bits_per_cell)
    return {
        "cell": src.cell, "levels": src.levels, "hold": src.hold,
        "codec": ch.codec, "target_kbps": ch.kbps, "height": ch.height,
        "actual_kbps": round(kbps), "raw_kbps": round(src.raw_bps / 1000),
        "ber": ber, "worst_frame_ber": worst,
        "usable_kbps": round(src.raw_bps * (1 - binary_entropy(ber)) / 1000),
    }


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--quick", action="store_true", help="small matrix for a smoke test")
    parser.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 4) // 4))
    args = parser.parse_args()

    if args.quick:
        sources = [Source(4, 2, 1), Source(8, 4, 1)]
        channels = [Channel("x264", 3000, 1080)]
    else:
        sources = [Source(c, l, h) for c, l, h in itertools.product((2, 4, 8), (2, 4), (1, 3))]
        channels = [Channel(codec, kbps, height)
                    for codec, kbps, height in itertools.product(
                        ("x264", "vp9", "av1"), (1500, 3000, 6000), (1080, 720))]

    rng = np.random.default_rng(20261206)
    rows: list[dict] = []
    errors: list[str] = []
    with tempfile.TemporaryDirectory(prefix="channel-sim-") as tmp:
        workdir = Path(tmp)
        for src in sources:
            symbols, video = make_frames(src, rng)
            with ThreadPoolExecutor(max_workers=args.jobs) as pool:
                for result in pool.map(lambda ch: measure(src, symbols, video, ch, workdir), channels):
                    if "error" in result:
                        errors.append(result["error"])
                    else:
                        rows.append(result)
            print(f"done cell={src.cell} levels={src.levels} hold={src.hold}", file=sys.stderr)

    if not rows:
        print("no results", *errors, sep="\n", file=sys.stderr)
        return 1

    out = Path(__file__).with_name("results.csv")
    with out.open("w", newline="") as f:
        writer = csv.DictWriter(f, fieldnames=list(rows[0]))
        writer.writeheader()
        writer.writerows(rows)

    # Rank each source by its worst case across all channels.
    print(f"\n{'cell':>4} {'lvl':>3} {'hold':>4} {'raw kbps':>9} {'worst BER':>10} "
          f"{'worst frame':>11} {'min usable kbps':>15}  worst channel")
    summary = []
    for key, group in itertools.groupby(
            sorted(rows, key=lambda r: (r["cell"], r["levels"], r["hold"])),
            key=lambda r: (r["cell"], r["levels"], r["hold"])):
        group = list(group)
        worst = max(group, key=lambda r: r["ber"])
        summary.append((min(r["usable_kbps"] for r in group), key, worst, group))
    for usable, (cell, levels, hold), worst, group in sorted(summary, key=lambda s: -s[0]):
        print(f"{cell:>4} {levels:>3} {hold:>4} {group[0]['raw_kbps']:>9} {worst['ber']:>10.2e} "
              f"{max(r['worst_frame_ber'] for r in group):>11.2e} {usable:>15}  "
              f"{worst['codec']} {worst['target_kbps']}k {worst['height']}p")
    for e in errors:
        print("ERROR", e, file=sys.stderr)
    print(f"\n{len(rows)} measurements -> {out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
