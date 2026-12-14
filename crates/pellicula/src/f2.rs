//! Reading format 2 videos (FORMAT-2.md).
//!
//! The writer is in `ops::encode`. Reading: find out which format a video is
//! in, read its first body frame and its last frames (the final marker and the
//! header copy), then read the frames in order through [`Reader2`].

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use pellicula_archive::container2;
use pellicula_codec::{
    DecodeStats, FRAME_LEN, Layout, Reader2, StreamInfo, VideoSource as FrameSource, frame_version,
    probe_head, probe_tail,
};

use crate::ffmpeg::VideoReader;
use crate::meter::Meter;
use crate::ops::{Health, Recovered, explain, into_place, open_stream};

/// How many video frames to look at before giving up on finding a header.
const DETECT_FRAMES: u64 = 3000;

/// The format a video is in: the version of the first frame whose header
/// envelope reads, within the first frames. `None` if there is none.
pub(crate) fn detect(ffmpeg: &OsStr, input: &Path) -> Result<Option<u8>> {
    let mut video = VideoReader::open(ffmpeg, input)?;
    let mut luma = vec![0u8; FRAME_LEN];
    for _ in 0..DETECT_FRAMES {
        if !video.read(&mut luma)? {
            break;
        }
        if let Some(version) = frame_version(&luma) {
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

/// What the video says about its stream, from its first body frame and its last frames.
fn probe(ffmpeg: &OsStr, input: &Path) -> Result<StreamInfo> {
    let head = probe_head(Frames { video: Some(VideoReader::open(ffmpeg, input)?), meter: None })
        .context("no frame of format 2 could be read at the start of the video")?
        .header;
    let layout = Layout::from_profile(head.profile).context("unsupported cell size")?;
    // The end of the video holds a final frame with the stream length, and the header
    // copy. Wider windows if the first does not show one (frames lost at the very end).
    let mut seconds = u32::from(head.hold) * 20 / 30 + 3;
    for _ in 0..4 {
        let tail = probe_tail(
            Frames { video: Some(VideoReader::open_tail(ffmpeg, input, seconds)?), meter: None },
            &head,
        );
        if let Some(stream_len) = tail.stream_len {
            return Ok(StreamInfo {
                layout,
                stream_id: head.stream_id,
                k: head.k,
                m: head.m,
                depth: head.depth,
                hold: head.hold,
                stream_len,
                copy: tail.copy,
            });
        }
        seconds *= 4;
    }
    bail!(
        "the end of the video is missing or unreadable: the length of the stream is not known, \
         and so nothing can be opened (reading what is complete from the start is not built yet)"
    )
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
    let info = probe(ffmpeg, input)?;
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
    let stats = DecodeStats {
        cell: info.layout.profile(),
        group_data: info.k,
        group_parity: info.m,
        ..DecodeStats::default()
    };
    Ok(Recovered { files: summary.files, bytes: summary.bytes, stats })
}

/// List what a format 2 video stores.
pub(crate) fn list(
    ffmpeg: &OsStr,
    inputs: &[PathBuf],
    identities: &[Box<dyn age::Identity>],
    meter: &Meter,
    visit: impl FnMut(&str, Option<u64>),
) -> Result<Recovered> {
    let input = one_video(inputs)?;
    let info = probe(ffmpeg, input)?;
    let reader = Reader2::new(info.clone(), source(ffmpeg, input, &info, Some(meter))?)?;
    let mut stream = open_stream(reader, identities)?;
    let summary = container2::unpack(&mut stream, None, u64::MAX, Some(info.stream_id), visit)
        .map_err(explain)?;
    let stats = DecodeStats {
        cell: info.layout.profile(),
        group_data: info.k,
        group_parity: info.m,
        ..DecodeStats::default()
    };
    Ok(Recovered { files: summary.files, bytes: summary.bytes, stats })
}

/// Read every data frame of a format 2 video, repairing what can be repaired.
pub(crate) fn verify(ffmpeg: &OsStr, inputs: &[PathBuf], meter: &Meter) -> Result<Health> {
    let input = one_video(inputs)?;
    let info = probe(ffmpeg, input)?;
    let mut reader = Reader2::new(info.clone(), source(ffmpeg, input, &info, Some(meter))?)?;
    let bytes =
        io::copy(&mut reader, &mut io::sink()).context("a data frame is lost beyond repair")?;
    Ok(Health { bytes, stats: stats_of(&info, &reader) })
}
