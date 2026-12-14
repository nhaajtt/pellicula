# Proofs for format 2

What was measured, with which command, on which machine, and what came out, bad numbers
included. Nothing here was tuned until it passed; the cases were fixed before the runs. All
files are made up (random bytes, repeated text); no personal files were used.

Machine: Windows 11 on an Intel Core i9-14900KS (unstable: random crashes), FFmpeg 9.0.1
(Gyan full build; libx264, libvpx-vp9, SVT-AV1), measured on 2026-12-14 with the program built from
`957e74a` (the matrix; format 2 itself is the same in `978c01e`) and from `b78dd84` (the loss
runs; the only change is the text of the description).

## A1. The number of the first body frame

`find_head` works out the number of the first body frame from a time (`lo * fps`, rounded). That
number becomes the time of the first anchor of a volume (`index / fps`), from which the seeker
estimates where every frame is. Two things were checked.

**How far out the time is** (`vols.rs`, tests `the_first_body_frame_is_placed_within_three_frames`
and, with every rate, the ignored `..._at_every_rate`): a video with the leader and 40 body frames
was re-encoded by FFmpeg and every frame was read to find the true first body frame; the time that
`find_head` gives was compared with the true time of that frame. Error of the time in video frames:

| Re-encode | Error |
|---|---|
| 24, 25, 30, 50, 60 fps | 0 or -1 |
| 23.976, 29.97, 59.94 fps (the frame number is one too small: it is rounded, the first frame at or after the time is one later) | -1.00 |
| the first video frame at 1.4 s, or at 0.033 s | 0.00 |
| variable rate: 1.25 times slower from 10 s, 1.25 times faster from 20 s | -1.06, -1.00 |
| variable rate: 1.5 times slower from 26 s (3 s before the body begins) | -2.92 |

The worst is 2.92 frames, close to the 3 that the next test bears; a variable rate that is slower
still just before the body begins could pass it, and nothing was measured beyond what is listed.
The frame count (not the time) is out by up to 44 frames with a variable rate, which does not
matter: only the time is used.

**What a wrong anchor costs** (`seek2.rs`, `a_first_frame_that_is_a_few_frames_out_harms_nothing`):
with the first anchor 1 and 3 frames too early and too late, in a clean video, with a hole, at
30 to 25 fps, every frame is found as a read from the start finds it, within the same bound of
video frames read. The seeker corrects its guess by the sequence numbers it reads, and starts a
margin of 12 + 3 * hold frames before the guess.

## A3. The Python reader with several depths

`format2_python.rs`: `reference/decode2.py` against the program, for depth 3 with a hole of one
second cut out (10 body frames, inside `D * m` = 18) that the groups repair; depth 5 with a stream
shorter than one superblock (the rule for the number of groups); depth 7 with a hole. Files from
both readers equal the files stored, byte for byte. The program writes odd depths only (an even depth
is refused), so even depths were not tried. The other direction (a reader written from the document
reading what the program writes is the test above; frames written by the Python model and read by the
program are `research/format2/vectors.json`, checked in `layout2.rs`).

## B1. Survival matrix, format 1 against format 2

`tools/matrix.py` (run with `python tools/matrix.py run WORK OUT.jsonl --pellicula PROGRAM`, table
with `matrix.py table OUT.jsonl`). The same made-up album is stored with `--format 1` and
`--format 2` at the same setting name (`safe`, `balanced`), the video is changed the way a site
does it, and `pellicula decode` reads it. A cell is whole (every file back, byte for byte), part, or
nothing; the spare is what `verify` says (format 2 with `--map`, because plain `verify` reads only the
data frames of a format 2 video). Changes: x264 two-pass at 1.6 to 21 Mbit/s at 1080p and 720p, VP9
crf 45 to 63, AV1 crf 51 to 63, scaled to 720p, 540p and 1440p, 30 to 29 ... 15 fps, cropped 2, 4 and
8 pixels, black bars, brightness and contrast up and down, limited read as full and the other way
round, the range flag flipped, x264 twice, the colour matrix 601 as 709 and 709 as 601, and a
control that changes nothing (x264 crf 18). The control came back whole in all runs; no run ended
in an FFmpeg refusal.

Two albums: 0.45 MB (160 frames) and 3 MB (about 900 frames); 88 and 92 cells.
(The large one has the cells that are interesting, with finer steps near where the cliff lies.)

| | cells | format 2 better | equal | format 2 worse |
|---|---|---|---|---|
| album 0.45 MB | 88 | 1 | 87 | 0 |
| album 3 MB | 92 | 1 | 88 | 3 |
| together | 180 | 2 | 175 | 3 |

"Equal" is mostly whole in both (112 cells) or nothing in both (41): the cliff is steep and each
change has a bitrate or a size where everything goes. Not one cell came out as part. Everything
that is neither whole in both nor nothing in both is in `matrix-edge.md`'s kind of list below.

Format 2 better: balanced, x264 1080p 6 Mbit/s with the small album (format 1 nothing, format 2
whole with 28 of 32 left) and balanced, 30 to 25 fps with the large album (format 1 nothing, format 2
whole with 1 of 32 left: the interleave spreads the periodic loss of 16.7 % over 5 groups).

**Format 2 worse (3 cells, large album, `balanced`):**

| Change | Format 1 | Format 2 |
|---|---|---|
| 30 to 28 fps (6.7 % of the frames dropped, every 15th) | whole, 17 of 32 left | nothing: 60 frames lost, all in one group |
| 30 to 27 fps (10 % dropped, every 10th) | whole, 26 of 32 left | nothing: 91 frames lost, all in one group |
| x264 720p 7 Mbit/s | whole, 22 of 32 left | nothing: 413 of 906 frames lost |

Cause of the first two, found and confirmed by a model of the layout (`group` formulas of chapter 4,
run on the real number of frames; it gives the same three outcomes as the matrix: 30 to 28 and
30 to 27 fail at 800 data frames in format 2 and not in format 1, 30 to 25 is the other way round):
the groups of a superblock take every `e`-th frame, so a frame lost at a fixed period (a frame rate
change drops every 15th, every 10th, ...) falls into the same group whenever `e` divides the period.
This stream is shorter than a full superblock, so `e` is 5 (the rule in chapter 4), and 5 divides
15 and 10: the 60 or 91 lost frames land in one group of about 190, which can lose 32. Format 1 has
groups of consecutive frames and spreads the same loss over all groups. The spec found the same
effect for even depths and B-frames and answered with odd depths; it holds for any `e` that shares a
factor with the period. Where `e` is 11 (a stream of 2 453 data frames or more) the model shows
no such cell for these rates and format 2 is better (6 000 data frames, 30 to 25 fps: 818 data frames
lost against 1 144). It matters at hold 1 (`balanced`, `fast`, `max`); at hold 3 the period in frames of
the stream is not a whole number and was not seen. **This is not mended**: a cure changes how frames are
given to groups (chapter 4) and with it the document, the Python reader and the test vectors, and it
trades against the repair of a hole of `D * m` frames. It has to be decided before the format is frozen
(see "Open").

The third cell, 720p at 7 Mbit/s, is not the layout. It comes out the same with four different
albums (see Repeats), and at 8 and 9 Mbit/s format 2 loses a few frames too (62 and 6 of 906) where
format 1 does not. Made without the leader (`--no-leader`) the same video at 7 Mbit/s is whole, with 4
of 906 frames lost. So the cause is the leader (three cards of 25 s and the description frames):
at a fixed bitrate the video spends bits on them and the encoder leaves less for the body frames. This
is a measured cause, not a proven mechanism, and the leader is part of the default.

## B2. Random loss

`tools/loss.py` (`python -I tools/loss.py run WORK OUT.jsonl --pellicula PROGRAM --preset safe
--cases 200`; needs the reference Python). The video of an album is made with `--format 2
--no-leader` and groups of 28 data and 4 parity frames, depth 3 (the same 12.5 % of parity as the
default, small enough that one case is a video of some seconds; about 200 data frames, 0.7 MB at cell
size 8 and 2.8 MB at 4). Each case blanks frames, one by one (half of the cases) or in runs of 2 to
12 (the other half), 1 to 30 % of all frames, drawn at random with a fixed seed, re-encodes the video
(x264 crf 12, which keeps what is not blanked) and decodes it with the program. For every case the
script works out from the spec (chapter 4 and 7) which files must come back: a group fails only when
more than `m` of its frames are lost; then only its lost frames are gone; a lost data frame takes the
age chunk it lies in and so the files whose records touch it, and no others; when the chunk of the table
is lost the files before the first lost chunk. It then compares with the files the program wrote, byte for
byte.

800 cases (200 for each of `safe`, `balanced`, `fast`, `max`), no case failed to run.

| Setting | Cases | Exactly as the spec says | Fewer than it says | More than it says | Files back / promised / stored | Whole / promised whole |
|---|---|---|---|---|---|---|
| safe | 200 | 199 | 1 | 0 | 793 / 795 / 1 600 | 48 / 48 |
| balanced | 200 | 198 | 0 | 2 | 744 / 739 / 1 600 | 41 / 41 |
| fast | 200 | 196 | 0 | 4 | 855 / 849 / 1 600 | 44 / 44 |
| max | 200 | 199 | 0 | 1 | 871 / 867 / 1 600 | 37 / 37 |

No wrong file was ever written (0 files in 800 cases differed from the original). The "more" cases
are cases where the table is lost together with a chunk: the program hops over the records by their
lengths and returns files after the lost chunk, which the promise (only the files before it) does not
claim. Every file it returned was correct.

By loss (the `safe` setting; the other three look alike): 0 to 5 % lost, 27 cases, 26 whole (promised 26);
5 to 10 %, 37 cases, 19 whole (19); 10 to 12.5 %, 19 cases, 2 whole (2); 12.5 % and more, 117 cases,
1 whole (1). The share that comes back whole falls with the loss, as the groups say. The groups used
here are small (32 frames, 4 parity), so a chance pile-up of more than 4 lost frames in one group is
much more likely than with the default groups (255 frames, 32 parity); **the default shape was not
measured at this scale**, and these figures say nothing about how likely a loss of 5 % is to be
survived with the default.

**Fewer than the spec says: 1 case** (`safe`, case 157, 27.9 % lost in runs). The spec says that two
files at the end of the stream, whose chunks are whole, come back; the program wrote nothing. Cause so
far: the first data frames of the stream (the first chunk) are lost, so the linear read ends at once;
the program then tries to read the table through the seeking reader, which reports "data frame 196 lost
beyond repair" although a read from the start rebuilds that frame (`verify --map` says only 51 other
data frames are lost); and having failed to read the table by seeking it walks the records from the
start, which needs the first chunk. So the fault is in the seeking reader (a frame it calls lost that is
not) or in what is done when it fails. A test with 24 random patterns of 5 to 30 % loss over an
in-memory video (`seek2.rs`, `frames_lost_at_random_are_found_...`) passes, so the fault shows only with
a real video (FFmpeg seeking, hold 3, keyframes). Not yet found; the video is kept for the next try.

## Repeats

Six cells that sit on the cliff (balanced, large album) were run again with three more albums of
different content (seeds 12, 13, 14; the first run was seed 11), format 1 / format 2 (w whole, n
nothing): 30 to 27 fps and 30 to 28 fps w/n every time; 720p 6 Mbit/s n/n; 720p 7 Mbit/s w/n; 720p
8 and 9 Mbit/s w/w. The three worse cells are therefore not an accident of one album. With
`--no-leader` (format 2 only, seed 11): 720p 8 Mbit/s whole, 720p 7 Mbit/s whole, 30 to 28 fps nothing.

Periodic loss, computed (`research`-style model of the layout at 300, 800, 2 500 and 6 000 data
frames, frames lost as in 30 to 29 ... 24 fps, groups of 223 + 32, depth 11): with 800 data frames
(e = 5) format 2 loses 54 data frames at 30 to 28 and 80 at 30 to 27 where format 1 loses none; at 2 500
and 6 000 data frames (e = 11) format 2 loses none at 30 to 27 and fewer than format 1 at 30 to 26, 25
and 24 (6 000 frames, 30 to 25: 818 against 1 144). At 300 data frames it is format 2 that is better at
30 to 24 and worse at 30 to 25 (50 against 43), so format 2 is not better everywhere even where `e`
is 11 or small. The model was not kept in the repository.

## Open

- B1: the three cells where format 2 is worse (above), and a cure for periodic loss that the main
  session has to decide, because it changes the format.
- B2: the one case where the program returned less than the spec says (above).
- Not done: B3 to B8, and A4 (see the report: `format2` and `format2_volumes` take 653 and 725 s of
  wall time under load, they were not made shorter).
