# Threat model

Pellicula turns files into a video that survives lossy re-encoding, and turns
such a video back into the files. This document states what the tool
protects, against whom, and what it deliberately does not attempt.

## What is protected

| Asset | Property |
|---|---|
| File contents | Confidentiality, integrity |
| File names, sizes, directory layout, timestamps | Confidentiality, integrity |
| Keys and passphrases | Confidentiality |
| The machine running the decoder | Not compromised by a hostile video |

## Who we defend against

**A1. Anyone who can watch the video.** The hosting service, its staff, and
anyone holding the link see every frame. They must learn nothing beyond the
approximate total size and the fact that the video was made by this tool.

**A2. Anyone who can change or replace the video.** They may flip bits, cut,
reorder, duplicate or splice frames, or substitute a video of their own. The
decoder must either produce the exact original bytes or fail with an error.
It must never leave partial or unauthenticated output at the destination.

**A3. Anyone who can hand the user a crafted video or archive.** Decoding is
parsing untrusted input end to end: container, video bitstream, frame
headers, error-correction data, compressed data, archive entries. None of
these may lead to memory corruption, unbounded memory or disk use, or a file
written outside the chosen output directory.

**A4. The supply chain.** A compromised dependency, CI action or release
artifact.

## How each is addressed

| Threat | Measure |
|---|---|
| A1 reads content or metadata | Everything, including the archive index, is encrypted before any error-correction or framing. No home-made cryptography: the encryption layer is the age format. |
| A1 learns exact size | Optional length padding. |
| A2 alters data | Authenticated encryption per chunk; chunk order and the end of the stream are authenticated, so truncation and reordering are detected. |
| A2 causes partial output | Output is written to a temporary location and moved into place only after the last chunk authenticates. |
| A2 or A3 forges frame headers | Headers are outside the encryption and are treated as hints. A forged header can make decoding fail, never succeed with wrong data. |
| A3 exploits the parsers | All parsing code is safe Rust (`unsafe` is forbidden workspace-wide), lengths are bounded before allocation, and every parser has a fuzz target. |
| A3 exploits the video decoder | FFmpeg runs as a separate process with allow-lists for protocols, containers and codecs, no network use, and operating-system sandboxing where available. |
| A3 decompression bomb | Decompression has a window limit and an output budget derived from the authenticated stream. |
| A3 archive path tricks | Extraction refuses absolute paths, `..`, links pointing outside the destination, device names, alternate data streams and names that collide on case-insensitive file systems. |
| A4 dependency compromise | Few dependencies, lock file enforced, advisory and licence checks on every push and daily, pinned CI actions, signed releases with provenance and a bill of materials. |
| Key exposure in memory or logs | Secrets are never accepted as command-line arguments or environment variables, are wiped from memory after use, and never logged. |

## Out of scope

- **Hiding that data is stored.** The video is visibly a data pattern.
- **Anonymity.** The hosting service knows who uploaded.
- **Availability.** A host can delete the video or change its encoder beyond
  what the error correction tolerates. Keep another copy of anything that
  matters, and re-run `verify` on the processed video before deleting a
  local original.
- **A compromised local machine.** Malware running as the user can read keys
  and plaintext.
- **Terms of service.** Whether a given host permits this use is for the user
  to check.

## Assumptions

- The age format and its primitives (X25519, scrypt, ChaCha20-Poly1305,
  HKDF-SHA-256) are sound.
- The operating system's random number generator is sound.
- The user's key file or passphrase is not known to the attacker.
