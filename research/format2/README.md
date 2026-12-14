# Experiments behind docs/FORMAT-2.md

Each claim in the specification that has a number comes from one of the
scripts here. Nothing in this folder is needed to build or run Pellicula.
Python 3.11+ with `numpy`, `pyrage`, `cryptography`, `lz4`, `fastcdc`, `blake3`,
`segno`, `zxing-cpp`, `pillow` and `rapidocr-onnxruntime` where noted; FFmpeg
with libx264, libvpx-vp9 and SVT-AV1 on the path; run Python with `python -I` from
inside the folder of the script.

| Folder | What it measures | Result used in the specification |
|---|---|---|
| `model.py`, `vectors.py`, `vectors.json` | a small Python model of the format 2 header, group layout, container, Reed-Solomon parity and age chunk access; the test vectors | the vectors; `check_render.py` draws frames with a version 1 header and the real Rust decoder reads them (profiles 16, 8, 4), which shows the model's parity, CRC and body layout are those of format 1 |
| `check_v2_skipped.py` | version 2 frames (valid CRC and parity) given to the version 1 modem | all three are "no frame"; the version 1 control frames are read: old readers skip the leader and every format 2 frame |
| `loss/` | which frames of a real format 1 video survive a re-encode (`lossmap`, Rust, uses the project's own modem) | loss is a cliff; runs of lost frames are short near it (720p, 15 Mbit/s: 24.5 % lost, longest run 5; 1080p, 9 Mbit/s: 80 %, longest 49); VP9 crf 45 to 63 and AV1 crf 50: 0 lost; AV1 crf 63: every second frame; cuts of 3.4 s and 7 s are single holes of 102 and 210 frames |
| `loss/depth2.py` | lays a measured loss pattern over groups of interleave depth `D`; to get loss rates other than the measured ones each lost frame is kept with probability `q` (an assumption: a slightly higher bitrate with the same structure; the spread between runs is about 2 points) | even depths fail where odd depths do not (at 9.9 % lost, one pattern: D=2 42 % of groups fail, D=4 31 %, D=6 19 %, D=8 11 %; D=3, 5, 7, 9, 11, 13: 3 to 4 %); on a map with real bursts (1080p, 10 Mbit/s) D=1 fails 26 % of the groups at 9.2 % lost, D=11 2 % |
| `loss/cuts.py` | a hole of `B` frames against `D` | a hole is repaired if `B <= D * m`; one frame more and nearly all of it is lost |
| `loss/period.py` | positions modulo a period in a loss map | the lost frames are those at some positions modulo 4 (B-frames) |
| `loss/fpsmap.py` | how well two anchors predict the sequence shown by a video frame after a frame-rate change | off by at most 2.2 frames (30 to 25 fps), 3.0 (30 to 15) |
| `frames_to_read.py` | which frames hold the header, the last chunk, the table and one file | 90 of 85 692 frames (0.105 %) for 1 MB in 1 GB; 352 of 342 682 at profile 8 |
| `ranges/` | bytes fetched through HTTP `Range` to decode a few frames (`server.py` serves a folder on 127.0.0.1 and counts bytes; `run.py` uses ffmpeg; `sample_cost.py` counts the samples a reader needs from the sample table) | mp4, mp4 with the table last, fragmented mp4 and Matroska all seek; the cost is dominated by the keyframe interval (90 frames: 14.8 MB with 7 keyframes, 6.8 MB with a keyframe every 30 frames) |
| `leader/` | the card drawn by `card.py` is re-encoded and read back by OCR (`ocr.py`); `check` the description frames with the real decoder | see below |
| `dedup/` | how much block-level and whole-file deduplication would save on four collections | 19 % to 24 % on many versions of the same crates, 0 % on the others |
| `qr/` | a post-quantum public key (about 1,960 characters) as a QR code, and how far it can be degraded | version 30, 137 modules, only in capitals and alphanumeric mode; read by ZXing down to about 2.6 pixels per module; not by OpenCV at any size |

## Re-encode survival: how it was run

`loss/make.sh` makes two format 1 videos with the built program (`fast` from
15 MB of random bytes, `safe` from 3 MB). `loss/run.sh NAME SOURCE FFMPEG-ARGS`
re-encodes one of them, decodes the result to raw gray frames and pipes it
through `lossmap`, which prints one line per distinct frame: video frame
number, sequence, 1 if the body decoded, and a line with `H` when the header
was unreadable. `batch1.sh`, `batch2.sh` and `batch3.sh` list the encodes
(batch 3 is a finer grid of bitrates around the cliff). `analyze.py` prints
the loss and the run lengths of every map.

Build `lossmap` with `cargo build --release` in `lossmap/`; set `LOSSMAP` to
the executable and `PELLICULA` to the program for the scripts.

## Leader

OCR: the share of the words of the card that were found in a frame of the
re-encoded video, 3 frames each: 720p at 1.5 Mbit/s two-pass twice, 720p at
0.5 Mbit/s and 480p at 0.4 Mbit/s: 100 %; 360p at 0.25 Mbit/s: 87 to 96 %; VP9
720p constant quality 50: 96 to 100 %.

Description frames (profile 16, hold 3, 39 data and 39 parity frames for 25 782
bytes), re-encoded with x264 at a fixed bitrate and read with the program:
720p 800 and 900 kbit/s, 1.0, 1.5 and 2.5 Mbit/s and 480p 700 kbit/s were read in
full; 720p 700 kbit/s and 480p 500 kbit/s were not. At hold 2 nothing below
1.0 Mbit/s at 720p was read.

## What was not measured

* A complete format 2 video: no encoder or decoder for it exists yet.
* Memory of a real writer or reader (the figures in the specification are the
  size of the buffers it describes).
* Hosts that serve byte ranges, other than a local test server.
* The size cost of a short keyframe interval.
* A change of frame rate at hold 3.
