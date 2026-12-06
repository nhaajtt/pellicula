# Format, version 1

What a Pellicula video contains, in enough detail to write another decoder.
Integers are big endian. Bits are taken from each byte most significant
first.

## Layers

From the outside in:

| Layer | What it is | Defined by |
|---|---|---|
| Video | Any container and codec; 30 frames per second as written | the host |
| Frame | 1920x1080 luma picture of dark and bright cells | this document |
| Stream | The bytes carried by all frames, in order | this document |
| Encryption | An [age v1](https://age-encryption.org/v1) file | age |
| Compression | An [LZ4 frame](https://github.com/lz4/lz4/blob/dev/doc/lz4_Frame_format.md), then padding | LZ4, this document |
| Archive | Names and contents of files and directories | this document |

A decoder scales every picture to 1920x1080 before reading it, so a host may
change the resolution.

## Frame

Only luma is used. A cell holding a 0 bit is drawn at level 24, a 1 bit at
232 (full-range grey). A decoder reads a cell as the mean of its inner part,
ignoring the outer quarter on each side, and compares it with a threshold.

```
y =    0 ..   24   header, 8-pixel cells, 240 per row, 3 rows
y =   24 .. 1056   body, square cells of the profile's size
y = 1056 .. 1080   header again, identical
```

Cells are filled row by row, left to right. Cells after the last data bit of
a region alternate 0, 1, 0, 1 by cell index. Pixels outside any cell are 128.

**Threshold.** For the header: midway between the 10th and the 90th
percentile of its 512 cell levels. For the body: midway between the mean
level of the header's 0 cells and of its 1 cells, known once the header is
decoded. The two header copies may be averaged or read separately.

### Header

512 bits: 32 bytes of fields followed by 32 bytes of Reed-Solomon parity
over them (see [Reed-Solomon](#reed-solomon)).

| Offset | Size | Field |
|---|---|---|
| 0 | 2 | magic, `50 4C` (`"PL"`) |
| 2 | 1 | version, `01` |
| 3 | 1 | profile: body cell edge in pixels, one of 4, 8, 16 |
| 4 | 8 | stream id, random per stream |
| 12 | 4 | sequence number of the frame within the stream |
| 16 | 1 | `k`: data frames per group, 1 to 255 |
| 17 | 1 | `m`: parity frames per group, `k + m` at most 255 |
| 18 | 1 | flags; bit 0 set on every frame of the final group |
| 19 | 1 | reserved, zero |
| 20 | 8 | stream length in bytes if bit 0 of flags is set, else zero |
| 28 | 4 | CRC-32C of bytes 0 to 27 |

A decoder rejects a header whose checksum, magic, version, flags, reserved
byte or group shape is wrong. The header is not authenticated: it only says
where a frame belongs. Forging one can make decoding fail but cannot make
wrong data pass, because the stream is authenticated by the encryption layer.

### Body

| Profile | Cells | Codewords `n` | Payload bytes `P` |
|---|---|---|---|
| 4 | 480 x 258 | 60 | 13 376 |
| 8 | 240 x 129 | 15 | 3 341 |
| 16 | 120 x 64 | 3 | 665 |

The frame's payload of `P` bytes is followed by its CRC-32C (4 bytes). The
result is cut into `n` blocks of 223 bytes; each gets 32 parity bytes, giving
`n` codewords of 255 bytes. Byte `t` of codeword `i` is drawn as body byte
`t * n + i`, so a damaged patch of picture is spread over all codewords.

A frame whose codewords cannot all be repaired, or whose checksum fails, is
treated as missing.

A decoder may use how clearly each cell was read. When a codeword does not
decode, treating its least clearly read bytes as erasures and trying again
is allowed: the checksum decides whether the result is accepted.

## Stream

Frames are numbered from 0 and form groups of `k + m`. Frame `s` is in group
`s / (k + m)` at position `s mod (k + m)`. Positions below the group's data
count carry data, the following `m` carry parity.

Every group has `k` data frames except the final one, which has
`max(1, ceil(remaining / P))` where `remaining` is the stream length minus
what earlier groups carried. The last data frame is padded with zero bytes.
The stream is the concatenation of all data payloads, cut to the stream
length.

**Group parity.** For each byte offset `j` in `0..P`, the bytes at offset `j`
of the group's data frames, in order, are the data of one Reed-Solomon
codeword with `m` parity bytes; parity byte `i` is byte `j` of parity frame
`i`. Any `m` frames of a group can therefore be missing.

A decoder may see a frame several times in a row (an encoder shows each for
several video frames) and may average the copies before reading them. Frames
with another stream id, or whose `k`, `m` or profile differ from the first
frame accepted, are ignored.

## Reed-Solomon

GF(2^8) with the polynomial `x^8 + x^4 + x^3 + x^2 + 1` (`0x11D`) and
generator 2. A code with `r` parity bytes has the generator polynomial
`(x - 2^0)(x - 2^1)...(x - 2^(r-1))`. Codewords are systematic: the data,
then the remainder of `data * x^r` divided by the generator. Shortened
codewords are used as they are, without padding.

## CRC-32C

Castagnoli polynomial, reflected, initial value and final XOR `FFFFFFFF`.
The check value of the ASCII string `123456789` is `E3069283`.

## Padding

The LZ4 frame may be followed by LZ4 skippable frames (magic numbers
`184D2A50` to `184D2A5F`, then a 32-bit little-endian length, then that many
bytes). An encoder adds them so that the total length `L` before encryption
is rounded up to a multiple of `2^(e - s)`, where `e = floor(log2 L)` and
`s = floor(log2 e) + 1`: at most 12 % is added, less for larger streams.

A decoder skips these frames. It must refuse padding bytes that are not
zero, and any data after the first padding frame other than more padding.

## Archive

```
archive = "PLAR" 01 entry* 00
entry   = 01 path                      directory
        | 02 path size:u64 bytes       file
path    = length:u16 utf-8             components joined by "/"
```

A directory is listed before anything inside it. Nothing may follow the
final `00`. An extractor must refuse, before creating anything for the entry:

- an empty component, `.` or `..`;
- the characters `/ \ : < > " | ? *` and control characters in a component;
- a component ending in a dot or a space, or longer than 255 bytes;
- Windows device names (`CON`, `PRN`, `AUX`, `NUL`, `COM1`-`COM9`,
  `LPT1`-`LPT9`), with or without an extension;
- a path longer than 1024 bytes or deeper than 64 components;
- an entry whose parent directory was not listed earlier;
- two entries whose paths are equal ignoring case.

The format has no links, permissions, timestamps or special files.

## Compatibility

A decoder refuses any version other than 1. A change that an existing
decoder could misread gets a new version number.
