//! Volumes of one format 2 stream (FORMAT-2.md, chapter 4): finding out which videos belong
//! together and in what order, reading their frames as one run, and jumping to a frame in the
//! volume that holds it. A volume that is not there is a stretch of frames that cannot be read,
//! and costs what those frames cost.

use std::collections::{BTreeMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::{Result, bail};
use pellicula_codec::{BodySource, FRAME_LEN, Header2, SeekSource, VideoAt, probe_head};

use crate::ffmpeg::VideoReader;
use crate::meter::Meter;

/// Video frames to look at in a video before giving up on finding a body frame.
const HEAD_FRAMES: usize = 20_000;

/// Video frames as the codec wants them, counted on the meter: one video, or several in a row.
pub(crate) struct Frames<'m> {
    ffmpeg: OsString,
    rest: VecDeque<PathBuf>,
    video: Option<VideoReader>,
    meter: Option<&'m Meter>,
    count: u64,
    starts: Arc<Mutex<Vec<u64>>>,
}

impl<'m> Frames<'m> {
    /// The frames of one reader.
    pub(crate) fn new(video: VideoReader, meter: Option<&'m Meter>) -> Self {
        Self {
            ffmpeg: OsString::new(),
            rest: VecDeque::new(),
            video: Some(video),
            meter,
            count: 0,
            starts: Arc::default(),
        }
    }

    /// The frames of the videos `paths` one after the other.
    pub(crate) fn chain(
        ffmpeg: &OsStr,
        paths: &[PathBuf],
        meter: Option<&'m Meter>,
    ) -> Result<Self> {
        let mut rest: VecDeque<PathBuf> = paths.iter().cloned().collect();
        let first = rest.pop_front().ok_or_else(|| anyhow::anyhow!("no video given"))?;
        let mut frames = Self::new(VideoReader::open(ffmpeg, &first)?, meter);
        ffmpeg.clone_into(&mut frames.ffmpeg);
        frames.rest = rest;
        Ok(frames)
    }

    /// The number of the video frame, counted over all videos of the run, where each video
    /// after the first begins. Filled in as the frames are read.
    pub(crate) fn starts(&self) -> Arc<Mutex<Vec<u64>>> {
        Arc::clone(&self.starts)
    }
}

impl Iterator for Frames<'_> {
    type Item = io::Result<Vec<u8>>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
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
                    self.count += 1;
                    return Some(Ok(luma));
                }
                Ok(false) => {
                    let Some(path) = self.rest.pop_front() else {
                        self.video = None;
                        return None;
                    };
                    match VideoReader::open(&self.ffmpeg, &path) {
                        Ok(next) => {
                            if let Ok(mut starts) = self.starts.lock() {
                                starts.push(self.count);
                            }
                            self.video = Some(next);
                        }
                        Err(e) => {
                            self.video = None;
                            return Some(Err(io::Error::other(e)));
                        }
                    }
                }
                Err(e) => {
                    self.video = None;
                    return Some(Err(io::Error::other(e)));
                }
            }
        }
    }
}

/// What the start of one video says about itself.
#[derive(Debug, Clone)]
pub(crate) struct Volume {
    pub(crate) path: PathBuf,
    /// The number in its frames' headers, from 0 (a hint: the sequence decides the order).
    pub(crate) number: u16,
    /// The first body frame that could be read.
    pub(crate) header: Header2,
    /// Video frames before it.
    pub(crate) first_index: u64,
}

impl Volume {
    pub(crate) fn first_seq(&self) -> u64 {
        u64::from(self.header.sequence)
    }
}

/// The name of volume `number` as a person sees it: the files are `name.001.mp4` for the volume
/// numbered 0 in the headers.
pub(crate) fn label(number: u16) -> u32 {
    u32::from(number) + 1
}

/// The videos given, found to be volumes of one stream, in the order of their frames.
#[derive(Debug, Clone)]
pub(crate) struct Set {
    pub(crate) volumes: Vec<Volume>,
    /// A second copy of a volume, by the index of the volume it copies: what a frame lost in
    /// the first is taken from.
    pub(crate) spares: BTreeMap<usize, Volume>,
}

fn short(id: [u8; 8]) -> String {
    id.iter().take(4).fold(String::new(), |mut text, b| {
        let _ = write!(text, "{b:02x}");
        text
    })
}

fn names(paths: &[&Path]) -> String {
    paths
        .iter()
        .map(|p| {
            p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

impl Set {
    /// Read the start of every video given and sort out which volumes they are. What is not
    /// right and can be lived with (a different order, a volume given twice, a video that
    /// holds nothing readable, a volume missing) is said on standard error as a note; videos of
    /// different streams cannot be read together and are refused.
    ///
    /// # Errors
    ///
    /// No video holds a frame of format 2, or the videos belong to different streams.
    pub(crate) fn open(ffmpeg: &OsStr, inputs: &[PathBuf], meter: &Meter) -> Result<Self> {
        let mut found: Vec<Volume> = Vec::new();
        let mut notes: Vec<String> = Vec::new();
        for path in inputs {
            let head = VideoReader::open(ffmpeg, path)
                .ok()
                .and_then(|video| probe_head(Frames::new(video, Some(meter)).take(HEAD_FRAMES)));
            match head {
                Some(h) => found.push(Volume {
                    path: path.clone(),
                    number: h.header.volume,
                    header: h.header,
                    first_index: h.index,
                }),
                None if inputs.len() == 1 => {
                    bail!("no frame of format 2 could be read at the start of the video")
                }
                None => notes.push(format!(
                    "{} holds no readable frame of this format: it is read as a volume that is \
                     missing",
                    names(&[path])
                )),
            }
        }
        if found.is_empty() {
            bail!("none of the {} videos holds a frame of format 2 that can be read", inputs.len());
        }
        // one stream only
        let mut by_stream: BTreeMap<[u8; 8], Vec<&Path>> = BTreeMap::new();
        for v in &found {
            by_stream.entry(v.header.stream_id).or_default().push(&v.path);
        }
        if by_stream.len() > 1 {
            let groups: Vec<String> = by_stream
                .iter()
                .map(|(id, paths)| format!("{} (set {})", names(paths), short(*id)))
                .collect();
            bail!(
                "these videos are not volumes of one set: {}. Every encode makes a set of its \
                 own, even of the same files; give the volumes of one set at a time",
                groups.join(" and ")
            );
        }
        let first = found[0].header;
        if found.iter().any(|v| {
            let h = v.header;
            (h.profile, h.k, h.m, h.depth, h.hold)
                != (first.profile, first.k, first.m, first.depth, first.hold)
        }) {
            bail!("the volumes disagree about how the stream is laid out; they are not one set");
        }
        // in the order of their frames; a volume given twice is read once
        let given: Vec<PathBuf> = found.iter().map(|v| v.path.clone()).collect();
        found.sort_by_key(Volume::first_seq);
        let mut volumes: Vec<Volume> = Vec::new();
        let mut spares: BTreeMap<usize, Volume> = BTreeMap::new();
        for v in found {
            match volumes.last() {
                Some(last) if last.number == v.number || last.first_seq() == v.first_seq() => {
                    notes.push(format!(
                        "volume {} was given twice ({} and {}): {} is read only for the frames \
                         that {} has lost",
                        label(v.number),
                        names(&[&last.path]),
                        names(&[&v.path]),
                        names(&[&v.path]),
                        names(&[&last.path])
                    ));
                    spares.entry(volumes.len() - 1).or_insert(v);
                }
                _ => volumes.push(v),
            }
        }
        let read: Vec<&PathBuf> = volumes.iter().map(|v| &v.path).collect();
        if volumes.len() > 1 && read.iter().zip(&given).any(|(a, b)| *a != b) {
            notes.push(
                "the videos were not given in order of their volumes: they are read by the \
                 number inside each, not by the name"
                    .to_owned(),
            );
        }
        let set = Self { volumes, spares };
        let gone = set.missing();
        if !gone.is_empty() {
            let list = gone.iter().map(|n| label(*n).to_string()).collect::<Vec<_>>().join(", ");
            notes.push(format!(
                "volume {list} {} missing: the files that lie in {} cannot be given back, every \
                 other file can",
                if gone.len() == 1 { "is" } else { "are" },
                if gone.len() == 1 { "it" } else { "them" }
            ));
        }
        let mut err = io::stderr();
        for note in notes {
            let _ = writeln!(err, "note: {note}");
        }
        Ok(set)
    }

    /// A set of one video, as a single video is read.
    pub(crate) fn is_one(&self) -> bool {
        self.volumes.len() == 1
    }

    pub(crate) fn paths(&self) -> Vec<PathBuf> {
        self.volumes.iter().map(|v| v.path.clone()).collect()
    }

    pub(crate) fn first(&self) -> &Volume {
        &self.volumes[0]
    }

    /// Numbers of the volumes that are not there: below the first one found and in the gaps
    /// between them. Volumes after the last one found cannot be known.
    pub(crate) fn missing(&self) -> Vec<u16> {
        let mut gone: Vec<u16> = (0..self.first().number).collect();
        for pair in self.volumes.windows(2) {
            gone.extend(pair[0].number.saturating_add(1)..pair[1].number);
        }
        gone
    }

    /// The volumes that are missing and could hold body frame `seq`, which lies after the last
    /// frame `before` seen of the volume ahead of it and ahead of the first one of the next.
    pub(crate) fn missing_between(&self, index: usize) -> Vec<u16> {
        match index.checked_sub(1).and_then(|i| self.volumes.get(i).zip(self.volumes.get(index))) {
            Some((a, b)) => (a.number.saturating_add(1)..b.number).collect(),
            None => (0..self.first().number).collect(),
        }
    }
}

/// One volume as a seeking source, and a second copy of it that is asked for what the first
/// has lost.
pub(crate) struct Part<V: VideoAt> {
    pub(crate) start: u64,
    pub(crate) end: u64,
    pub(crate) source: SeekSource<V>,
    pub(crate) spare: Option<SeekSource<V>>,
}

/// A source of frames made of one seeking source for each volume, each answering for the
/// sequence numbers its volume holds, and nothing for the others.
pub(crate) struct Multi<V: VideoAt> {
    parts: Vec<Part<V>>,
}

impl<V: VideoAt> Multi<V> {
    pub(crate) fn new(parts: Vec<Part<V>>) -> Self {
        Self { parts }
    }
}

impl<V: VideoAt> BodySource for Multi<V> {
    fn payload(&mut self, seq: u64) -> io::Result<Option<Vec<u8>>> {
        for part in &mut self.parts {
            if (part.start..part.end).contains(&seq) {
                let found = part.source.payload(seq)?;
                if found.is_none() {
                    if let Some(spare) = &mut part.spare {
                        return spare.payload(seq);
                    }
                }
                return Ok(found);
            }
        }
        Ok(None)
    }

    fn sequential(&self) -> bool {
        false
    }
}
