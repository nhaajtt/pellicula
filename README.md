# Pellicula

[![CI](https://github.com/nhaajtt/pellicula/actions/workflows/ci.yml/badge.svg)](https://github.com/nhaajtt/pellicula/actions/workflows/ci.yml)

Store files as video that survives lossy re-encoding, and get them back
byte for byte. Encrypted, error-corrected, written in Rust.

![Demo: encode a folder, re-encode the video, decode it back](docs/demo/demo.gif)

Every command in the demo is really run by [the script that renders it](docs/demo/make_demo.py).

- **Private.** Contents, names and sizes are encrypted with the
  [age](https://age-encryption.org) format before anything is drawn.
- **Durable.** Three layers of error correction repair damaged frames and
  rebuild lost ones after a host re-encodes or rescales the video.
- **All or nothing.** A video that was modified, cut short or made for
  another key fails with an error and writes nothing.

## Install

Download a build from [Releases](https://github.com/nhaajtt/pellicula/releases),
or build it (Rust 1.85 or newer):

    cargo install --locked --path crates/pellicula

`ffmpeg` must be on the path, or pass `--ffmpeg <path>`.

## Use

    pellicula keygen my.key                             # also writes my.key.pub
    pellicula encode album album.mp4 -R my.key.pub      # file or directory in
    pellicula fetch https://youtu.be/... back.mp4       # download it again (needs yt-dlp)
    pellicula verify back.mp4                           # still decodable? no key needed
    pellicula decode back.mp4 restored -i my.key        # into a new directory

With no key options, `encode` and `decode` ask for a passphrase;
`--passphrase-file` reads one from a file. There is no unencrypted mode.

Run `verify` on what a host gives back before deleting an original; see
[checking a video host](docs/HOSTS.md).

## How it works

```
files -> archive -> LZ4 -> age encryption -> groups of frames -> 1080p video
```

Each frame carries a header, drawn at the top and again at the bottom, and a
grid of dark and bright cells.

1. Reed-Solomon parity inside every frame fixes scattered wrong bytes.
2. A checksum per frame turns anything worse into a known-missing frame.
3. Reed-Solomon parity across each group of frames rebuilds missing frames:
   by default any 32 of every 255.

The format is specified in [docs/FORMAT.md](docs/FORMAT.md); the choices
behind it come from [measurements](research/channel-sim/README.md).

## Capacity

A video channel carries roughly 0.3 bits of data per bit of video, so the
host's bitrate decides the speed.

| `--preset` | Data rate | Video bitrate needed | 1 GB takes |
|---|---|---|---|
| `safe` | about 29 kB/s | about 1.1 Mbit/s | about 10 hours |
| `balanced` | about 88 kB/s | about 2.7 Mbit/s | about 3 hours |
| `fast` (default) | about 350 kB/s | about 10.5 Mbit/s | about 50 minutes |
| `max` (60 frames per second) | about 700 kB/s | about 21 Mbit/s | about 25 minutes |

The needed bitrates come from local x264 re-encodes. One real sample backs
the default: a 1080p video of 4-pixel cells downloaded from YouTube was
served at 10.7 Mbit/s with every one of its 8.4 million cells still clearly
dark or bright. `max` has not been tried on a real host.

Encoding and decoding each run at about 1 MB of data per second on a desktop
PC with the default preset.

## Compared with Infinite Storage Glitch

Pellicula started as a study of
[KKarmugil/Infinite_Storage_Glitch](https://github.com/KKarmugil/Infinite_Storage_Glitch),
a Python version of DvorakDwarf's idea.

| | Infinite Storage Glitch (Python) | Pellicula |
|---|---|---|
| Data rate | 389 kB/s | 350 kB/s by default, 700 kB/s with `max` |
| Damaged or lost frames | file silently corrupt | repaired, or a clear error |
| Output equals input | trailing zero bytes added | byte for byte |
| Encryption | none | age, always on |
| What is stored | one file found in the folder | any file or directory, with names |
| Memory | grows with the file (tens of GB for 100 MB) | constant |
| Check a download | no | `verify`, without a key |
| Download from a host | built in (pytube) | `fetch` (yt-dlp) |

## Security

- No home-made cryptography; the stored stream opens with any age
  implementation.
- Secrets come from key files, a passphrase file or the terminal, never from
  arguments or the environment.
- Extraction refuses unsafe paths, never overwrites and never leaves the
  destination directory.
- FFmpeg runs as a separate process limited to local files, MP4/MOV and
  Matroska/WebM, and H.264, HEVC, VP8, VP9 and AV1.
- No `unsafe` code. Parsers are fuzzed and dependencies are checked for
  advisories on every push and daily.

The [threat model](docs/THREAT_MODEL.md) lists what is covered and the known
gaps: FFmpeg is not sandboxed by the operating system, and the exact size of
what is stored is visible. Report problems as described in
[SECURITY.md](SECURITY.md).

## Limits

- A host can delete a video or change its encoder. Never keep the only copy
  of something on one, and check that its terms allow this use.
- Timestamps, permissions and links are not stored.
- The format is at version 1 and this is a 0.1 release.

## Development

    cargo test --workspace
    cargo clippy --workspace --all-targets -- -D warnings
    cargo deny check

| Crate | Purpose |
|---|---|
| `pellicula-fec` | Reed-Solomon error and erasure correction over GF(2^8) |
| `pellicula-format` | Frame header, frame body and group protection, as bytes |
| `pellicula-codec` | Bytes to luma frames and back |
| `pellicula-archive` | Files and directories, safe to extract |
| `pellicula` | Command-line program, runs FFmpeg |

End-to-end tests need `ffmpeg`. Fuzz targets are in `fuzz/` and run with
`cargo fuzz run <target>` on a nightly toolchain.

## Licence

[Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.
