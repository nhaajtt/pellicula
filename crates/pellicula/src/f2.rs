//! Reading format 2 videos (FORMAT-2.md).
//!
//! The writer is in `ops::encode`. Reading: find out which format a video is
//! in, read its first body frame and its last frames (the final marker and the
//! header copy), then either read the frames in order through [`Reader2`] or,
//! to list a video or take some files out of it, jump to the frames the table
//! and the files lie in ([`SeekSource`]).

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use pellicula_archive::container2::{self, Entry, Index};
use pellicula_codec::{
    Anchor, DecodeStats, FRAME_LEN, Layout, Reader2, SeekSource, StreamInfo, VideoAt,
    VideoSource as FrameSource, frame_version, probe_head, probe_tail,
};

use crate::ffmpeg::VideoReader;
use crate::meter::Meter;
use crate::ops::{Health, Recovered, explain, into_place, open_stream, open_stream_seekable};
use crate::probe;

/// How many video frames to look at before giving up on finding a header.
const DETECT_FRAMES: u64 = 3000;

/// The format a video is in: the version of the first frame whose header
/// envelope reads, within the first frames. `None` if there is none.
pub(crate) fn detect(ffmpeg: &OsStr, input: &Path, meter: &Meter) -> Result<Option<u8>> {
    let mut video = VideoReader::open(ffmpeg, input)?;
    let mut luma = vec![0u8; FRAME_LEN];
    for read in 1..=DETECT_FRAMES {
        if !video.read(&mut luma)? {
            break;
        }
        if let Some(version) = frame_version(&luma) {
            // format 1 counts its own frames from the start; format 2 counts these as read
            if version == 2 {
                meter.add(read);
            }
            return Ok(Some(version));
        }
    }
    Ok(None)
}

/// Video frames as the codec wants them, counted on the meter.
struct Frames<'m> {
    video: Option<VideoReader>,
    meter: Option<&'m Meter>,
}

impl Iterator for Frames<'_> {
    type Item = io::Result<Vec<u8>>;

    fn next(&mut self) -> Option<Self::Item> {
        let video = self.video.as_mut()?;
        if let Some(meter) = self.meter {
            if let Err(e) = meter.check() {
                self.video = None;
                return Some(Err(e));
            }
        }
        let mut luma = vec![0u8; FRAME_LEN];
        match video.read(&mut luma) {
            Ok(true) => {
                if let Some(meter) = self.meter {
                    meter.add(1);
                }
                Some(Ok(luma))
            }
            Ok(false) => {
                self.video = None;
                None
            }
            Err(e) => {
                self.video = None;
                Some(Err(io::Error::other(e)))
            }
        }
    }
}

/// Where the first and the last body frame of the video were seen while probing.
struct Edges {
    /// Video frames before the first body frame, and its sequence number.
    first: (u64, u64),
    /// Seconds before the end where the last stretch began, video frames of that stretch
    /// before the last body frame, and its sequence number.
    last: Option<(f64, u64, u64)>,
}

/// What the video says about its stream, from its first body frame and its last frames
/// (the final marker and the header copy).
fn probe(ffmpeg: &OsStr, input: &Path, meter: &Meter) -> Result<(StreamInfo, Edges)> {
    let head =
        probe_head(Frames { video: Some(VideoReader::open(ffmpeg, input)?), meter: Some(meter) })
            .context("no frame of format 2 could be read at the start of the video")?;
    let first = (head.index, u64::from(head.header.sequence));
    let head = head.header;
    let layout = Layout::from_profile(head.profile).context("unsupported cell size")?;
    let fps = probe::timing(ffmpeg, input).map_or(30.0, |(_, fps)| fps);
    // The end of the video holds a final frame with the stream length, and the header
    // copy. Wider windows if the first does not show one (frames lost at the very end).
    let mut seconds = 13.0 * f64::from(head.hold) / fps + 0.5;
    for _ in 0..4 {
        let tail = probe_tail(
            Frames {
                video: Some(VideoReader::open_tail(ffmpeg, input, seconds)?),
                meter: Some(meter),
            },
            &head,
        );
        if let Some(stream_len) = tail.stream_len {
            let info = StreamInfo {
                layout,
                stream_id: head.stream_id,
                k: head.k,
                m: head.m,
                depth: head.depth,
                hold: head.hold,
                stream_len,
                copy: tail.copy,
            };
            let last = tail.last_body.map(|(seq, index)| (seconds, index, seq));
            return Ok((info, Edges { first, last }));
        }
        seconds *= 4.0;
    }
    bail!(
        "the end of the video is missing or unreadable: the length of the stream is not known, \
         and so nothing can be opened (reading what is complete from the start is not built yet)"
    )
}

/// Frames of a video from any time on, for [`SeekSource`].
struct At<'m> {
    ffmpeg: OsString,
    input: PathBuf,
    meter: &'m Meter,
}

impl<'m> VideoAt for At<'m> {
    type Frames = Frames<'m>;

    fn open_at(&mut self, start: f64) -> io::Result<Frames<'m>> {
        let video =
            VideoReader::open_at(&self.ffmpeg, &self.input, start).map_err(io::Error::other)?;
        Ok(Frames { video: Some(video), meter: Some(self.meter) })
    }
}

/// Why a read through the table did not work.
enum Failure {
    /// The table or the timing was not usable: the stream can still be read from the start.
    Fallback(anyhow::Error),
    /// Nothing can be done: wrong key, cancelled, no video.
    Fatal(anyhow::Error),
}

impl Failure {
    fn into_error(self) -> anyhow::Error {
        match self {
            Self::Fallback(e) | Self::Fatal(e) => e,
        }
    }
}

/// A reader that jumps to the frames it needs.
fn seek_reader<'m>(
    ffmpeg: &OsStr,
    input: &Path,
    meter: &'m Meter,
) -> Result<(StreamInfo, Reader2<SeekSource<At<'m>>>), Failure> {
    let (info, edge) = probe(ffmpeg, input, meter).map_err(Failure::Fatal)?;
    let Some((duration, fps)) = probe::timing(ffmpeg, input) else {
        return Err(Failure::Fallback(anyhow::anyhow!(
            "the length and frame rate of the video could not be read (ffprobe is needed to read \
             only a part of a video)"
        )));
    };
    #[allow(clippy::cast_precision_loss, clippy::as_conversions)]
    let at = |index: u64| index as f64 / fps;
    let first = Anchor { time: at(edge.first.0), seq: edge.first.1 };
    let last = match edge.last {
        Some((seconds, index, seq)) => {
            Anchor { time: (duration - seconds).max(0.0) + at(index), seq }
        }
        None => Anchor { time: duration, seq: first.seq },
    };
    let video = At { ffmpeg: ffmpeg.to_owned(), input: input.to_owned(), meter };
    let src = SeekSource::new(video, info.clone(), first, last, fps, duration);
    let reader = Reader2::new(info.clone(), src).map_err(|e| Failure::Fatal(e.into()))?;
    Ok((info, reader))
}

/// The table of contents of the video, read from the end of the stream.
fn open_table<'m>(
    ffmpeg: &OsStr,
    input: &Path,
    identities: &[Box<dyn age::Identity>],
    meter: &'m Meter,
) -> Result<(StreamInfo, impl Read + Seek + use<'m>, Index, Vec<Entry>), Failure> {
    let (info, reader) = seek_reader(ffmpeg, input, meter)?;
    let mut stream = open_stream_seekable(reader, identities).map_err(Failure::Fatal)?;
    let fallback = |e| Failure::Fallback(explain(e));
    let total =
        stream.seek(SeekFrom::End(0)).map_err(|e| Failure::Fallback(anyhow::Error::new(e)))?;
    let index = Index::open(&mut stream, total, Some(info.stream_id)).map_err(fallback)?;
    let mut entries = Vec::new();
    index
        .entries(&mut stream, |e| {
            entries.push(e);
            Ok(())
        })
        .map_err(fallback)?;
    Ok((info, stream, index, entries))
}

fn stats_for(info: &StreamInfo, meter: &Meter) -> DecodeStats {
    DecodeStats {
        cell: info.layout.profile(),
        group_data: info.k,
        group_parity: info.m,
        video_frames: meter.done(),
        ..DecodeStats::default()
    }
}

fn source<'m>(
    ffmpeg: &OsStr,
    input: &Path,
    info: &StreamInfo,
    meter: Option<&'m Meter>,
) -> Result<FrameSource<Frames<'m>>> {
    let frames = Frames { video: Some(VideoReader::open(ffmpeg, input)?), meter };
    Ok(FrameSource::new(frames, info.clone()))
}

fn one_video(inputs: &[PathBuf]) -> Result<&Path> {
    match inputs {
        [one] => Ok(one),
        _ => bail!("videos in format 2 are made as one file for now; pass one video"),
    }
}

fn stats_of(info: &StreamInfo, reader: &Reader2<impl pellicula_codec::BodySource>) -> DecodeStats {
    let s = reader.stats();
    DecodeStats {
        cell: info.layout.profile(),
        group_data: info.k,
        group_parity: info.m,
        rebuilt_frames: s.rebuilt,
        good_frames: s.fetched,
        ..DecodeStats::default()
    }
}

/// Recover everything a format 2 video stores, into a new directory.
pub(crate) fn decode(
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    output: &Path,
    identities: &[Box<dyn age::Identity>],
    max_bytes: u64,
    meter: &Meter,
) -> Result<Recovered> {
    let input = one_video(inputs)?;
    ensure!(!output.exists(), "{} already exists", output.display());
    let (info, _) = probe(ffmpeg, input, meter)?;
    let mut unpacked = None;
    into_place(output, |partial| {
        let reader = Reader2::new(info.clone(), source(ffmpeg, input, &info, Some(meter))?)?;
        let mut stream = open_stream(reader, identities)?;
        let summary = container2::unpack(
            &mut stream,
            Some(partial),
            max_bytes,
            Some(info.stream_id),
            |_, _| {},
        )
        .map_err(explain)?;
        unpacked = Some(summary);
        Ok(())
    })?;
    let summary = unpacked.context("nothing was recovered")?;
    Ok(Recovered {
        files: summary.files,
        bytes: summary.bytes,
        stats: stats_for(&info, meter),
        listed_frames: None,
    })
}

/// List what a format 2 video stores, from its table: only the frames at the start
/// (the age header) and at the end of the stream are read. A table that cannot be
/// read, or a video whose timing is unknown, falls back to reading from the start.
pub(crate) fn list(
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    identities: &[Box<dyn age::Identity>],
    meter: &Meter,
    mut visit: impl FnMut(&str, Option<u64>),
) -> Result<Recovered> {
    let input = one_video(inputs)?;
    match open_table(ffmpeg, input, identities, meter) {
        Ok((info, _, _, entries)) => {
            let (mut files, mut bytes) = (0u64, 0u64);
            for e in &entries {
                visit(&e.path, (!e.dir).then_some(e.size));
                if !e.dir {
                    files += 1;
                    bytes = bytes.saturating_add(e.size);
                }
            }
            return Ok(Recovered {
                files,
                bytes,
                stats: stats_for(&info, meter),
                listed_frames: Some(meter.done()),
            });
        }
        Err(Failure::Fatal(e)) => return Err(e),
        Err(Failure::Fallback(_)) => {}
    }
    let (info, _) = probe(ffmpeg, input, meter)?;
    let reader = Reader2::new(info.clone(), source(ffmpeg, input, &info, Some(meter))?)?;
    let mut stream = open_stream(reader, identities)?;
    let summary = container2::unpack(&mut stream, None, u64::MAX, Some(info.stream_id), visit)
        .map_err(explain)?;
    Ok(Recovered {
        files: summary.files,
        bytes: summary.bytes,
        stats: stats_for(&info, meter),
        listed_frames: None,
    })
}

/// The entries `only` names: each path itself, and everything below a directory.
fn select<'e>(entries: &'e [Entry], only: &[String]) -> Result<Vec<&'e Entry>> {
    let mut picked = vec![false; entries.len()];
    for wanted in only {
        let clean = wanted.replace('\\', "/");
        let clean = clean.trim_start_matches("./").trim_end_matches('/');
        let below = format!("{clean}/");
        let mut hit = false;
        for (e, mark) in entries.iter().zip(&mut picked) {
            if e.path == clean || e.path.starts_with(&below) {
                *mark = true;
                hit = true;
            }
        }
        ensure!(hit, "{wanted} is not in the video (see `pellicula list`)");
    }
    Ok(entries.iter().zip(picked).filter_map(|(e, keep)| keep.then_some(e)).collect())
}

/// Recover only the named files and directories, reading only the frames they lie in.
pub(crate) fn decode_only(
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    output: &Path,
    only: &[String],
    identities: &[Box<dyn age::Identity>],
    max_bytes: u64,
    meter: &Meter,
) -> Result<Recovered> {
    let input = one_video(inputs)?;
    ensure!(!output.exists(), "{} already exists", output.display());
    let (info, mut stream, index, entries) =
        open_table(ffmpeg, input, identities, meter).map_err(Failure::into_error)?;
    let wanted = select(&entries, only)?;
    let total = wanted.iter().filter(|e| !e.dir).try_fold(0u64, |sum, e| sum.checked_add(e.size));
    ensure!(
        total.is_some_and(|t| t <= max_bytes),
        "the files asked for are larger than the limit of {max_bytes} bytes; raise it with --max-size"
    );
    let (mut files, mut bytes) = (0u64, 0u64);
    into_place(output, |partial| {
        fs::create_dir(partial).with_context(|| format!("cannot create {}", partial.display()))?;
        let place = |e: &Entry| e.path.split('/').fold(partial.to_owned(), |p, part| p.join(part));
        for e in wanted.iter().copied().filter(|e| !e.dir) {
            let target = place(e);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("cannot create {}", parent.display()))?;
            }
            index.extract(&mut stream, e, &target).map_err(explain)?;
            files += 1;
            bytes += e.size;
        }
        // directories last, deepest first, so that the times of their contents do not undo theirs
        for e in wanted.iter().rev().copied().filter(|e| e.dir) {
            index.extract(&mut stream, e, &place(e)).map_err(explain)?;
        }
        Ok(())
    })
    .context(
        "reading only part of the video did not work; `decode` without `--only` reads all of it \
         and is the reference",
    )?;
    Ok(Recovered { files, bytes, stats: stats_for(&info, meter), listed_frames: None })
}

/// Read every data frame of a format 2 video, repairing what can be repaired.
pub(crate) fn verify(ffmpeg: &OsStr, inputs: &[PathBuf], meter: &Meter) -> Result<Health> {
    let input = one_video(inputs)?;
    let (info, _) = probe(ffmpeg, input, meter)?;
    let mut reader = Reader2::new(info.clone(), source(ffmpeg, input, &info, Some(meter))?)?;
    let bytes =
        io::copy(&mut reader, &mut io::sink()).context("a data frame is lost beyond repair")?;
    let stats = DecodeStats { video_frames: meter.done(), ..stats_of(&info, &reader) };
    Ok(Health { bytes, stats })
}
