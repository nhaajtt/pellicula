# Checking a video host

How well a video survives depends on the host's encoder, which differs per
host, per resolution and over time. Check before relying on one.

1. Encode something of the size you care about:

       pellicula encode sample sample.mp4 -r age1...

2. Upload `sample.mp4`. Wait until the host has finished processing every
   quality it offers.
3. Download each quality you might later get back, with a tool of your
   choice.
4. Check each download. This needs no key:

       pellicula verify downloaded.mp4

   `ok` means it decodes and less than half of the protection was used.
   The line `worst group missing X of the Y it can lose` is the margin.

If a quality fails or has little margin, encode again with more room:

| Change | Effect |
|---|---|
| `--hold 5` | lower data rate, survives lower bitrates |
| `--group-parity 64 --group-data 191` | a quarter of every group may be lost |
| `--cell 16` | larger cells, about a fifth of the capacity |

Keep the original until the downloaded copy has been verified, and do not
make a video host the only copy of anything. Check whether the host's terms
allow this use.

## Measured so far

Local re-encodes with FFmpeg 9.0.1 (x264), defaults (`--cell 8 --hold 3`):

| Re-encode | Result |
|---|---|
| 1080p, about 1.5 Mbit/s | decodes; some frames rebuilt |
| 720p round trip, about 2.5 Mbit/s and above | decodes |
| 720p round trip, 1.5 Mbit/s and below | fails |

No real host has been measured yet.
