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
| A1 reads content or metadata | Everything, including file names and sizes, is encrypted before any error correction or framing. No home-made cryptography: the encryption layer is the age format. The length is padded before encryption. |
| A2 alters data | Authenticated encryption per chunk; chunk order and the end of the stream are authenticated, so truncation and reordering are detected. |
| A2 causes partial output | Output is written next to the destination and moved into place only after the last chunk authenticates and the archive ends cleanly. |
| A2 or A3 forges frame headers | Headers are outside the encryption and are treated as hints. A forged header can make decoding fail, never succeed with wrong data. |
| A3 exploits the parsers | All parsing code is safe Rust (`unsafe` is forbidden workspace-wide) and lengths are bounded before allocation. The header, frame body (with and without trust hints), Reed-Solomon decoder and archive extractor are fuzzed on every push; the stream decoder is covered by property and end-to-end tests. |
| A3 exploits the video decoder | FFmpeg runs as a separate process, is given paths that cannot be read as options or URLs, and may open only local files, two container families and five video codecs. On Linux and macOS it is also confined by the operating system (see below). |
| A3 makes the passphrase check expensive | The scrypt cost read from a video is capped. |
| A3 decompression bomb | LZ4 cannot expand by more than about 255 times, and `--max-size` bounds what is extracted. |
| A3 archive path tricks | The archive format has no links or absolute paths. Extraction goes into a directory that must not exist, refuses unsafe names, never overwrites, and never writes through a directory it did not create. |
| A4 dependency compromise | Few dependencies, lock file enforced, advisory and licence checks on every push and daily, CI actions pinned by commit, releases with checksums and a bill of materials. |
| Key exposure | Secrets are never accepted as command-line arguments or environment variables and never logged. Key files are created private and never overwritten. |

## Confinement of FFmpeg

| System | Mechanism | FFmpeg can | FFmpeg cannot |
|---|---|---|---|
| Linux 5.13+ | Landlock, applied by a helper just before it becomes FFmpeg | read system directories and the input video; overwrite the one output file | read anything else (home directories, keys, other videos); create, delete or change other files; open TCP connections (Linux 6.7+); signal or connect to processes outside (Linux 6.12+) |
| macOS | `sandbox-exec` profile | read outside `/Users` and the input video; overwrite the one output file | read file contents under `/Users` other than the input; write anywhere else; use the network |
| Windows | none | everything the user can | - |

`--sandbox auto` (the default) confines where it can. `--sandbox require`
fails instead of running FFmpeg unconfined. CI runs every end-to-end test
with `require` on Linux and macOS, and a test checks that a confined program
cannot read or write a neighbouring file.

## Known gaps

- **No sandbox on Windows.** A bug in one of the allowed decoders could be
  exploited by a crafted video with the user's full rights. Decode untrusted
  videos on Linux or macOS, or in a virtual machine.
- **The sandbox has limits.** On Linux, UDP is not blocked, and kernels
  older than 6.7 do not block TCP. On macOS, files outside `/Users` stay
  readable and `sandbox-exec` is deprecated by Apple, though still shipped.
- **The approximate size is visible.** Padding hides the exact length; the
  number of frames still shows the size to within about 12 %.
- **Provenance attestation is produced only when the repository is public.**
- **The age library used has not had an independent audit.**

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
