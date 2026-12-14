# Checking a video host

How well a video survives depends on the host's encoder, which differs per
host, per resolution and over time. Check before relying on one.

## The quick way: calibrate

    pellicula calibrate make probe.mp4
    # upload probe.mp4, wait for processing, then:
    pellicula fetch https://... back.mp4
    pellicula calibrate read back.mp4

The probe holds 20 seconds of every setting. The report says which survived
and names the fastest safe one. Repeat with `--height 720` on `fetch` for
each quality you might get back, and with `--fps 60` on both commands to
judge `--preset max`.

A host that gives a whole video one bitrate budget shares it between the
probe's easy and hard parts, which can flatter the dense settings. Treat the
answer as a starting point and confirm it on a real upload as below.

## Confirming with real data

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

## Survival matrix

Every preset, re-encoded the way a host does it, with the video then read by
`pellicula verify`. Made by `tools/survival.py full`; the raw numbers are in
[survival.json](survival.json) and `tools/survival.py check` re-tests the
promises below in CI.

How a cell is measured: a sample of about ten seconds is encoded with the
preset, re-encoded once (or twice in a row, for the cliff and the rung above
it) to the picture size in the table, and verified. "Decoded cleanly" means
`verify` printed `ok`: every file comes back and no more than half of any
group's protection is used up. The setting that was asked for is not the
bitrate that came out, so the measured bitrate is given too. H.264 and HEVC
were asked for a bitrate (two-pass and capped VBV). libvpx (VP9) did not keep
to a low bitrate on these pictures however it was asked (two-pass, capped,
constant bitrate: it stayed at 12 to 15 Mbit/s), so VP9 and both AV1
encoders (SVT-AV1 preset 8, libaom cpu-used 8) were asked for a quality
(crf, 63 is the lowest) and the table shows what came out. A result of
`fail` or `worn` is damage that `verify` found; if FFmpeg itself cannot
open a file the run stops and prints FFmpeg's words, so a codec that cannot
be read can never show up as wear.

Measured 2026-12-13 with ffmpeg version 9.0.1-full_build-www.gyan.dev, 10-second samples.

| Preset | Codec | Picture | Lowest setting that decoded cleanly | Bitrate that came out | Same, after a second pass | Next rung up |
|---|---|---|---|---|---|---|
| safe | H.264 (x264, two-pass) | 1080p | 2.7 Mbit/s asked | 1.22 Mbit/s | ok | ok, 1.1 Mbit/s |
| safe | H.264 (x264, two-pass) | 720p | 4 Mbit/s asked | 2.7 Mbit/s | ok | ok, 3.7 Mbit/s |
| safe | VP9 (libvpx, crf) | 1080p | no limit found down to crf 63 | 0.91 Mbit/s | ok | ok, 0.9 Mbit/s |
| safe | VP9 (libvpx, crf) | 720p | no limit found down to crf 63 | 2.08 Mbit/s | ok | ok, 2.21 Mbit/s |
| safe | HEVC (x265, VBV) | 1080p | 1.6 Mbit/s asked | 1.25 Mbit/s | ok | ok, 1.18 Mbit/s |
| safe | HEVC (x265, VBV) | 720p | 2.7 Mbit/s asked | 2.66 Mbit/s | ok | ok, 3.91 Mbit/s |
| balanced | H.264 (x264, two-pass) | 1080p | 8 Mbit/s asked | 2.66 Mbit/s | ok | ok, 2.67 Mbit/s |
| balanced | H.264 (x264, two-pass) | 720p | 8 Mbit/s asked | 6.53 Mbit/s | ok | ok, 7.12 Mbit/s |
| balanced | VP9 (libvpx, crf) | 1080p | no limit found down to crf 63 | 2.58 Mbit/s | ok | ok, 2.47 Mbit/s |
| balanced | VP9 (libvpx, crf) | 720p | no limit found down to crf 63 | 5.77 Mbit/s | ok | ok, 6.03 Mbit/s |
| balanced | HEVC (x265, VBV) | 1080p | 4 Mbit/s asked | 2.85 Mbit/s | ok | ok, 2.85 Mbit/s |
| balanced | HEVC (x265, VBV) | 720p | 6 Mbit/s asked | 6.07 Mbit/s | ok | ok, 8.05 Mbit/s |
| fast | H.264 (x264, two-pass) | 1080p | 14 Mbit/s asked | 10.69 Mbit/s | ok | ok, 12.01 Mbit/s |
| fast | H.264 (x264, two-pass) | 720p | 21 Mbit/s asked | 20.77 Mbit/s | ok | ok, 28.68 Mbit/s |
| fast | VP9 (libvpx, crf) | 1080p | no limit found down to crf 63 | 9.75 Mbit/s | ok | ok, 10.14 Mbit/s |
| fast | VP9 (libvpx, crf) | 720p | crf 63 | 13.09 Mbit/s | fail | ok, 16.84 Mbit/s |
| fast | HEVC (x265, VBV) | 1080p | 14 Mbit/s asked | 14.27 Mbit/s | fail | ok, 20.86 Mbit/s |
| fast | HEVC (x265, VBV) | 720p | 21 Mbit/s asked | 21.13 Mbit/s | worn | ok, 30.26 Mbit/s |
| max | H.264 (x264, two-pass) | 1080p | 30 Mbit/s asked | 23.56 Mbit/s | ok | - |
| max | H.264 (x264, two-pass) | 720p | none up to 30 | 30.0 Mbit/s did not decode | | |
| max | VP9 (libvpx, crf) | 1080p | no limit found down to crf 63 | 19.5 Mbit/s | ok | ok, 20.2 Mbit/s |
| max | VP9 (libvpx, crf) | 720p | crf 63 | 26.09 Mbit/s | fail | ok, 33.55 Mbit/s |
| max | HEVC (x265, VBV) | 1080p | 30 Mbit/s asked | 30.63 Mbit/s | ok | - |
| max | HEVC (x265, VBV) | 720p | none up to 30 | 30.24 Mbit/s did not decode | | |
| safe | AV1 (SVT-AV1, crf) | 1080p | no limit found down to crf 63 | 1.21 Mbit/s | ok | ok, 1.33 Mbit/s |
| safe | AV1 (SVT-AV1, crf) | 720p | no limit found down to crf 63 | 1.91 Mbit/s | ok | ok, 2.13 Mbit/s |
| balanced | AV1 (SVT-AV1, crf) | 1080p | no limit found down to crf 63 | 3.66 Mbit/s | ok | ok, 3.87 Mbit/s |
| balanced | AV1 (SVT-AV1, crf) | 720p | crf 63 | 4.65 Mbit/s | fail | ok, 6.53 Mbit/s |
| fast | AV1 (SVT-AV1, crf) | 1080p | crf 60 | 21.13 Mbit/s | ok | ok, 24.86 Mbit/s |
| fast | AV1 (SVT-AV1, crf) | 720p | crf 60 | 14.98 Mbit/s | fail | ok, 19.46 Mbit/s |
| max | AV1 (SVT-AV1, crf) | 1080p | crf 60 | 42.31 Mbit/s | ok | ok, 49.74 Mbit/s |
| max | AV1 (SVT-AV1, crf) | 720p | crf 60 | 29.72 Mbit/s | fail | ok, 38.68 Mbit/s |
| safe | AV1 (libaom, crf) | 1080p | no limit found down to crf 63 | 0.52 Mbit/s | ok | ok, 0.53 Mbit/s |
| safe | AV1 (libaom, crf) | 720p | no limit found down to crf 63 | 0.85 Mbit/s | ok | ok, 1.01 Mbit/s |
| balanced | AV1 (libaom, crf) | 1080p | no limit found down to crf 63 | 1.47 Mbit/s | ok | ok, 1.48 Mbit/s |
| balanced | AV1 (libaom, crf) | 720p | crf 63 | 2.3 Mbit/s | worn | ok, 2.65 Mbit/s |

What the table says, and does not:

- The cliff is abrupt and depends on the picture size. With H.264 the default
  `fast` needs about 11 Mbit/s at 1080p but about 21 Mbit/s at 720p; `max`
  decoded at 1080p only when 23.6 Mbit/s came out (asking for less failed)
  and at 720p not at all up to 30 Mbit/s. A host that serves a 720p copy at a few Mbit/s will not keep
  `fast` or `max`; `balanced` needs about 2.7 Mbit/s at 1080p and 6.5 at
  720p, `safe` about 1.2 and 2.7.
- "No limit found down to crf 63" means the lowest quality the encoder can
  be asked for still decoded, so the real limit is lower and was not
  reached: the encoder could not be pushed further. It is not a promise
  about lower bitrates. VP9 at 1080p is that for every preset (9.8 Mbit/s
  for `fast`, 19.5 for `max`).
- At 720p VP9 `fast` and `max` decode after one re-encode at crf 63 (13 and
  26 Mbit/s) but not after a second; one rung up (17 and 34 Mbit/s) they
  survive two. It is not a fault of the instrument: FFmpeg opened every
  file, `verify` found the damage, and the failing bitrates sit below what
  H.264 needs at 720p (21 for `fast`), so the cliff is simply the bitrate at
  which a 720p copy of this picture runs out of detail.
- AV1 reads fine; an earlier version of this table, which said it never did,
  was wrong because FFmpeg's software AV1 decoder was not allowed to run
  (fixed in the same release as this table). Two encoders give very
  different answers: libaom decoded `safe` at 0.5 Mbit/s and `balanced` at
  1.5 Mbit/s (1080p), while SVT-AV1 at the same presets needed 1.2 and
  3.7, and at `fast` and `max` it failed at 13 and 26 Mbit/s and decoded
  from 21 and 42. AV1 results depend on the encoder far more than H.264
  or VP9 do, so `pellicula fetch` still asks for anything but AV1 first.
  libaom was measured for `safe` and `balanced` only: it takes minutes per
  sample at higher rates.
- Reading speed of the video itself, 329 frames of 1080p, whole file to
  nowhere with FFmpeg 9.0.1 on one machine (2026-12-13): H.264 0.36 s,
  AV1 with libdav1d 1.8 s (about 190 frames per second), AV1 with libaom 4.5 s
  (about 73 frames per second). The FFmpeg the Windows installer brings has
  only libaom, so that is what most Windows users read AV1 with; it is
  slower but far above the 30 frames per second a video holds.
- HEVC behaved like H.264 for the lower presets and failed after a second
  re-encode at `fast`.
- One encoder per codec, ten-second samples and a local FFmpeg stand in for
  the encoders hosts run. They show where the cliffs are, not what a host
  does. Check the host as in the steps above.

## Measured earlier

Single measurements made before the matrix above; where they differ, the
matrix is the reference.

**YouTube, one sample (2026-12-06).** A public 1080p, 24 frames per second
video of 4-pixel black and white cells, made by another tool, was downloaded
with `pellicula fetch`. YouTube served H.264 at 10.7 Mbit/s. Of its
8.4 million cells none came back between dark and bright
(`research/channel-sim/cell_margin.py`). The video is three seconds long and
a single sample; a longer upload may be treated differently, so run the steps
above on your own upload.

**YouTube, a Pellicula video (2026-12-08).** About 300 kB encoded with the
`fast` preset (55 frames, under two seconds), uploaded unlisted and
downloaded with `pellicula fetch`: H.264 1080p at 30 frames per second and
11.5 Mbit/s. `verify` read all 55 frames cleanly, with none rebuilt, and the
files decoded byte for byte. Long videos are still untested.

**Local re-encodes** with FFmpeg 9.0.1 (x264), 18-second clips:

| Preset | Re-encode | Result |
|---|---|---|
| `fast` | 1080p, 9.5 Mbit/s and above | decodes, nothing lost |
| `fast` | 1080p, 9.0 Mbit/s and below | fails |
| `balanced` | 1080p, 2.7 Mbit/s | decodes, nothing lost |
| `safe` | 1080p, about 1.5 Mbit/s | decodes; some frames rebuilt |
| `safe` | 720p round trip, 2.5 Mbit/s and above | decodes |
| `safe` | 720p round trip, 1.5 Mbit/s and below | fails |

The step from working to failing is abrupt: below the limit whole frames
are lost at once, and reading cells more cleverly (trust hints) recovers
only a few of them.

