# Pellicula

Store files as video that survives lossy re-encoding, and get them back
byte for byte.

**Status: early development.** Encoding and decoding work and survive
re-encoding, but the data is **not encrypted yet** and the format may still
change. Do not rely on it for anything you cannot lose.

## Use

    pellicula encode notes.zip notes.mp4
    pellicula decode notes.mp4 notes.zip

Needs `ffmpeg` on the path, or pass `--ffmpeg <path>`.

`encode` options trade capacity against the video bitrate needed to survive:

| Option | Default | Effect |
|---|---|---|
| `--cell` | 8 | Cell edge in pixels: 4, 8 or 16. Smaller holds more. |
| `--hold` | 3 | Video frames per data frame. More survives lower bitrates. |
| `--group-data` | 223 | Data frames per protection group. |
| `--group-parity` | 32 | Frames of a group that may be lost and rebuilt. |

With the defaults one megabyte is about 36 seconds of video.

## How it works

Each 1920x1080 frame carries a header, drawn at the top and again at the
bottom, and a grid of dark and bright cells. Three layers repair damage:

1. Reed-Solomon parity inside every frame fixes scattered wrong bytes.
2. A checksum per frame turns anything worse into a known-missing frame.
3. Reed-Solomon parity across each group of frames rebuilds missing frames.

## Layout

| Crate | Purpose |
|---|---|
| `pellicula-fec` | Reed-Solomon error and erasure correction over GF(2^8) |
| `pellicula-format` | Frame header, frame body and group protection, as bytes |
| `pellicula-codec` | Bytes to luma frames and back |
| `pellicula` | Command-line program, runs FFmpeg |

- [Threat model](docs/THREAT_MODEL.md)
- [Channel measurements](research/channel-sim/README.md) behind the layout choices
- [Security policy](SECURITY.md)

## Building

    cargo test --workspace

Requires Rust 1.85 or newer.

## Licence

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT) at your option.
