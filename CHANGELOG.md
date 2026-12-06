# Changelog

## 0.1.0

First release.

- `keygen`, `encode`, `decode` and `verify` commands.
- Files and directories are archived, compressed with LZ4 and encrypted with
  the age format, to public keys or a passphrase.
- 1080p frames of 4, 8 or 16 pixel cells with a self-correcting header,
  Reed-Solomon parity inside every frame and across groups of frames.
- Decoding reads MP4, MOV, Matroska and WebM with H.264, HEVC, VP8, VP9 or
  AV1 video at any resolution.
- Format version 1, described in `docs/FORMAT.md`.
