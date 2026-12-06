# Pellicula

Store files as video that survives lossy re-encoding, and get them back
byte for byte.

**Status: early development.** Encoding, encryption and decoding work and
survive re-encoding, but the format may still change. Do not rely on it for
anything you cannot lose.

## Use

    pellicula keygen my.key
    pellicula encode notes.zip notes.mp4 --recipient age1...
    pellicula decode notes.mp4 notes.zip --identity my.key

`keygen` prints the public key to pass as `--recipient`. A passphrase works
too: `--passphrase` asks on the terminal, `--passphrase-file` reads a file.
There is no unencrypted mode.

Needs `ffmpeg` on the path, or pass `--ffmpeg <path>`.

## Security

- Everything stored is encrypted and authenticated with the
  [age](https://age-encryption.org) format. What a video holds can be opened
  by any age implementation once the bytes are recovered.
- A video that was modified, cut short or made for another key fails with an
  error and writes nothing.
- Secrets come from key files, a passphrase file or the terminal, never from
  command-line arguments or the environment.
- FFmpeg runs as a separate process and may only open local files, MP4/MOV
  and Matroska/WebM containers, and H.264, HEVC, VP8, VP9 and AV1 video.

See the [threat model](docs/THREAT_MODEL.md) for what is and is not covered.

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
