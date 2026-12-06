"""Measure how clearly dark and bright cells are separated in a video.

Works on any video made of square two-level cells on a fixed grid, without
knowing what data it carries: it reports how many cells came back with a
level that is neither clearly dark nor clearly bright.

    python cell_margin.py video.mp4 [cell-size-in-pixels]
"""

import subprocess
import sys

import numpy as np

video, cell = sys.argv[1], int(sys.argv[2]) if len(sys.argv) > 2 else 4
raw = subprocess.run(
    ["ffmpeg", "-v", "error", "-i", video, "-vf", "scale=1920:1080", "-f", "rawvideo",
     "-pix_fmt", "gray", "pipe:1"], capture_output=True, check=True).stdout
frames = np.frombuffer(raw, np.uint8).reshape(-1, 1080, 1920)
rows, cols, margin = 1080 // cell, 1920 // cell, cell // 4
grid = frames[:, : rows * cell, : cols * cell].reshape(len(frames), rows, cell, cols, cell)
levels = grid[:, :, margin : cell - margin, :, margin : cell - margin].mean(axis=(2, 4)).ravel()
unclear = ((levels >= 64) & (levels <= 192)).mean()
close = ((levels > 108) & (levels < 148)).mean()
print(f"{len(frames)} frames, {levels.size} cells of {cell} px")
print(f"neither dark nor bright (64..192): {unclear:.7f}")
print(f"within 20 of the midpoint:         {close:.7f}")
