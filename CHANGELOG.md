# Changelog

## 0.2.0

- `--preset safe|balanced|fast|max` and `--fps`. The default is now `fast`
  (4-pixel cells, every frame new), twelve times the previous default rate.
  Use `--preset safe` for the old behaviour.
- `fetch` downloads a video from a host with yt-dlp.
- `keygen` also writes a `.pub` file; `encode -R` reads public keys from it.
- With no key options, `encode` and `decode` ask for a passphrase.
- A failed decode no longer shows FFmpeg's complaints about a closed pipe,
  and a lost group reports its cause once.
- The format is unchanged: version 1.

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
