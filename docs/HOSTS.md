# Checking a video host

How well a video survives depends on the host's encoder, which differs per
host, per resolution and over time. Check before relying on one.

1. Encode something of the size you care about:

       pellicula encode sample sample.mp4 -R my.key.pub

2. Upload `sample.mp4`. Wait until the host has finished processing every
   quality it offers.
3. Download each quality you might later get back:

       pellicula fetch https://... back-1080.mp4
       pellicula fetch https://... back-720.mp4 --height 720

4. Check each download. This needs no key:

       pellicula verify back-1080.mp4

   `ok` means it decodes and less than half of the protection was used.
   The line `worst group missing X of the Y it can lose` is the margin.

If a quality fails or has little margin, encode again with more room:

| Change | Effect |
|---|---|
| `--preset balanced` | a quarter of the data rate, a quarter of the bitrate needed |
| `--preset safe` | a twelfth of the data rate; survived 1.1 Mbit/s locally |
| `--group-parity 64 --group-data 191` | a quarter of every group may be lost |

Keep the original until the downloaded copy has been verified, and do not
make a video host the only copy of anything. Check whether the host's terms
allow this use.

## Measured so far

**YouTube, one sample (2026-12-06).** A public 1080p, 24 frames per second
video of 4-pixel black and white cells, made by another tool, was downloaded
with `pellicula fetch`. YouTube served H.264 at 10.7 Mbit/s. Of its
8.4 million cells none came back between dark and bright
(`research/channel-sim/cell_margin.py`). The video is three seconds long and
a single sample; a longer upload may be treated differently, so run the steps
above on your own upload.

**Local re-encodes** with FFmpeg 9.0.1 (x264), 18-second clips:

| Preset | Re-encode | Result |
|---|---|---|
| `fast` | 1080p, 10.5 Mbit/s | decodes, nothing lost |
| `fast` | 1080p, 8.4 Mbit/s and below | fails |
| `balanced` | 1080p, 2.7 Mbit/s | decodes, nothing lost |
| `safe` | 1080p, about 1.5 Mbit/s | decodes; some frames rebuilt |
| `safe` | 720p round trip, 2.5 Mbit/s and above | decodes |
| `safe` | 720p round trip, 1.5 Mbit/s and below | fails |

No video made by Pellicula has been uploaded to a real host yet.
