# Channel measurements

`measure.py` draws random data as a grid of grey cells in 1080p video, pushes
it through a lossy encoder and counts how many bits come back wrong.

    python measure.py          # full matrix, a few minutes
    python measure.py --quick  # two encodes, a smoke test

Needs Python 3 with NumPy and an `ffmpeg` with libx264, libvpx-vp9 and
libsvtav1.

## Findings (2026-12-06, FFmpeg 9.0.1, 3-second clips)

Columns: cell edge in pixels, grey levels, how many video frames each data
frame is held for. Bitrates are what x264 actually produced, not the target.

| Cell | Levels | Hold | Payload kbit/s | Lowest x264 bitrate with zero errors |
|---|---|---|---|---|
| 8 | 2 | 3 | 324 | about 1 100 kbit/s |
| 8 | 4 | 3 | 648 | about 2 500 kbit/s |
| 8 | 2 | 1 | 972 | about 2 800 kbit/s |
| 4 | 2 | 3 | 1 296 | about 3 900 kbit/s |
| 4 | 2 | 1 | 3 888 | about 12 800 kbit/s |

1. **The channel carries roughly 0.3 payload bits per video bit.** This held
   for every layout that worked, so the layout decides the payload rate and
   the host's bitrate decides whether that rate is reachable.
2. **Failure is a cliff, not a slope.** Below the needed bitrate whole frames
   come back at 30 to 50 % bit errors while others are clean. Error
   correction therefore has to recover whole lost frames, not only scattered
   bits.
3. **Two grey levels beat four.** At equal payload rate, four levels needed
   more video bitrate and failed earlier after a 720p round trip.
4. **Holding each data frame for several video frames** lowers the payload
   rate and the needed bitrate by the same factor, and lets the decoder
   average the copies.
5. **A 720p round trip** roughly doubles the bitrate needed by 8-pixel cells
   and breaks 4-pixel cells.

## Limits of these numbers

- libvpx-vp9 and SVT-AV1 ignored the target bitrate on clips this short and
  produced 2 to 9 times more, so their rows say little about a real host.
  Only the x264 rows are used above.
- Three seconds is too short for steady rate control. Real hosts also choose
  bitrate per video. The numbers set the starting profiles; the profiles are
  confirmed only by uploading test videos to the host and decoding what
  comes back.

## A real host sample

`cell_margin.py` reads any video of two-level cells on a fixed grid and
counts cells that came back neither clearly dark nor clearly bright. On a
1080p video of 4-pixel cells downloaded from YouTube (H.264, 10.7 Mbit/s,
65 frames) it found none among 8.4 million. That is far more bitrate than the
1.5 to 6 Mbit/s assumed above, and it is what the `fast` preset relies on.
