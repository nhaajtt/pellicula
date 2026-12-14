//! Reads a format 2 stream back (FORMAT-2.md, chapters 4, 6 and 7).
//!
//! [`Reader2`] is a `Read + Seek` view of the age file the frames carry. It
//! asks a [`BodySource`] for the frames it needs, and rebuilds a lost data
//! frame from the other frames of its group.

use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::io::{self, Read, Seek, SeekFrom};

use pellicula_format::header2::{Header2, Kind};
use pellicula_format::layout2::Plan;
use pellicula_format::{Layout, group};

use crate::encode2::COPY_PARITY;
use crate::modem::{self, Accumulator};
use crate::stream::{parallel_map, workers};

/// What the reader knows about a stream before it reads its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamInfo {
    /// Body cell geometry.
    pub layout: Layout,
    /// Identifier of the stream.
    pub stream_id: [u8; 8],
    /// Data frames of a full group.
    pub k: u8,
    /// Parity frames per group.
    pub m: u8,
    /// Groups per superblock.
    pub depth: u8,
    /// Video frames each frame is shown for.
    pub hold: u8,
    /// Length of the age file.
    pub stream_len: u64,
    /// Frames of the header copy (data, then parity), `None` where lost.
    pub copy: Vec<Option<Vec<u8>>>,
}

impl StreamInfo {
    /// Data frames of the stream.
    #[must_use]
    pub fn data_frames(&self) -> u64 {
        self.stream_len
            .div_ceil(u64::try_from(self.layout.payload_len()).unwrap_or(u64::MAX))
            .max(1)
    }

    /// The layout of the stream, or `None` if the header values are impossible.
    #[must_use]
    pub fn plan(&self) -> Option<Plan> {
        Plan::new(self.k, self.m, self.depth, self.data_frames())
    }
}

/// Where the reader gets body frames from.
pub trait BodySource {
    /// The decoded payload of body frame `seq`, or `None` if the frame is
    /// missing or could not be read.
    ///
    /// # Errors
    ///
    /// Whatever the underlying read fails with.
    fn payload(&mut self, seq: u64) -> io::Result<Option<Vec<u8>>>;

    /// True if frames can only be asked for in increasing order. Repairing a
    /// frame then reads the rest of its superblock in order.
    fn sequential(&self) -> bool;
}

/// A data frame that could not be read or rebuilt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameLost(pub u64);

impl fmt::Display for FrameLost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "data frame {} of the stream is lost beyond repair", self.0)
    }
}

impl std::error::Error for FrameLost {}

/// What a read cost.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadStats {
    /// Frames asked of the source.
    pub fetched: u64,
    /// Data frames rebuilt from their group.
    pub rebuilt: u64,
    /// Data frames taken from the header copy.
    pub from_copy: u64,
}

/// A `Read + Seek` view of the age file in the frames.
pub struct Reader2<S> {
    info: StreamInfo,
    plan: Plan,
    src: S,
    payload: usize,
    cache: HashMap<u64, Option<Vec<u8>>>,
    cached_block: Option<u64>,
    pos: u64,
    stats: ReadStats,
}

impl<S: BodySource> Reader2<S> {
    /// A reader for the stream described by `info`.
    ///
    /// # Errors
    ///
    /// `InvalidData` if the numbers in `info` break the format.
    pub fn new(info: StreamInfo, src: S) -> io::Result<Self> {
        let plan = info
            .plan()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "impossible group shape"))?;
        Ok(Self {
            payload: info.layout.payload_len(),
            info,
            plan,
            src,
            cache: HashMap::new(),
            cached_block: None,
            pos: 0,
            stats: ReadStats::default(),
        })
    }

    /// The numbers so far.
    #[must_use]
    pub fn stats(&self) -> ReadStats {
        self.stats
    }

    /// The layout of the stream.
    #[must_use]
    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// Give back the source.
    #[must_use]
    pub fn into_source(self) -> S {
        self.src
    }

    fn fetch(&mut self, seq: u64) -> io::Result<Option<Vec<u8>>> {
        if let Some(hit) = self.cache.get(&seq) {
            return Ok(hit.clone());
        }
        self.stats.fetched += 1;
        let got = self.src.payload(seq)?.filter(|p| p.len() == self.payload);
        self.cache.insert(seq, got.clone());
        Ok(got)
    }

    fn enter(&mut self, block: u64) {
        if self.cached_block != Some(block) {
            self.cache.clear();
            self.cached_block = Some(block);
        }
    }

    /// Data frame `n`, rebuilt from its group if it was lost.
    fn data_frame(&mut self, n: u64) -> io::Result<Vec<u8>> {
        let (sb, g, j, seq) = self.plan.locate_data(n).ok_or_else(|| {
            io::Error::new(io::ErrorKind::UnexpectedEof, "past the last data frame")
        })?;
        self.enter(sb.index);
        if let Some(frame) = self.fetch(seq)? {
            return Ok(frame);
        }
        if let Some(frame) = self.repair(&sb, g, j)? {
            return Ok(frame);
        }
        if let Some(frame) = self.copy_frame(n) {
            return Ok(frame);
        }
        Err(io::Error::new(io::ErrorKind::InvalidData, FrameLost(n)))
    }

    fn repair(
        &mut self,
        sb: &pellicula_format::layout2::Superblock,
        g: u64,
        j: u64,
    ) -> io::Result<Option<Vec<u8>>> {
        if self.src.sequential() {
            for seq in sb.first_seq..sb.first_seq + sb.len(self.plan.m()) {
                self.fetch(seq)?;
            }
        }
        let dn = self.plan.group_data_len(sb, g);
        let m = self.plan.m();
        let mut frames: Vec<Option<Vec<u8>>> = Vec::new();
        let mut lost = 0u64;
        for jj in 0..dn {
            let frame = self.fetch(sb.first_seq + g + jj * sb.e)?;
            lost += u64::from(frame.is_none());
            frames.push(frame);
        }
        let mut present = 0;
        for t in 0..m {
            if present >= lost {
                frames.push(None);
                continue;
            }
            let frame = self.fetch(self.plan.parity_seq(sb, g, t))?;
            present += u64::from(frame.is_some());
            frames.push(frame);
        }
        if present < lost {
            return Ok(None);
        }
        let Ok(dn_usize) = usize::try_from(dn) else { return Ok(None) };
        if group::rebuild(&mut frames, dn_usize, self.payload).is_err() {
            return Ok(None);
        }
        self.stats.rebuilt += lost;
        for (jj, frame) in frames.iter().take(dn_usize).enumerate() {
            let seq = sb.first_seq + g + u64::try_from(jj).unwrap_or(0) * sb.e;
            if self.cache.get(&seq).is_some_and(Option::is_none) {
                self.cache.insert(seq, frame.clone());
            }
        }
        Ok(frames.into_iter().nth(usize::try_from(j).unwrap_or(usize::MAX)).flatten())
    }

    /// The header copy stands in for the first data frames only.
    fn copy_frame(&mut self, n: u64) -> Option<Vec<u8>> {
        let kh = self.info.copy.len().checked_sub(usize::from(COPY_PARITY))?;
        let index = usize::try_from(n).ok().filter(|&i| i < kh)?;
        let mut frames = self.info.copy.clone();
        group::rebuild(&mut frames, kh, self.payload).ok()?;
        self.stats.from_copy += 1;
        frames.into_iter().nth(index).flatten().filter(|f| f.len() == self.payload)
    }
}

impl<S: BodySource> Read for Reader2<S> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.info.stream_len {
            return Ok(0);
        }
        let p = u64::try_from(self.payload).map_err(|_| io::ErrorKind::InvalidData)?;
        let frame = self.data_frame(self.pos / p)?;
        let off = usize::try_from(self.pos % p).map_err(|_| io::ErrorKind::InvalidData)?;
        let left = usize::try_from(self.info.stream_len - self.pos).unwrap_or(usize::MAX);
        let take = buf.len().min(self.payload - off).min(left);
        buf[..take].copy_from_slice(&frame[off..off + take]);
        self.pos += u64::try_from(take).map_err(|_| io::ErrorKind::InvalidData)?;
        Ok(take)
    }
}

impl<S: BodySource> Seek for Reader2<S> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let (base, delta) = match to {
            SeekFrom::Start(n) => (0i128, i128::from(n)),
            SeekFrom::Current(d) => (i128::from(self.pos), i128::from(d)),
            SeekFrom::End(d) => (i128::from(self.info.stream_len), i128::from(d)),
        };
        let target = u64::try_from(base + delta)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"))?;
        self.pos = target;
        Ok(target)
    }
}

/// A source over frames held in memory, by sequence number.
pub struct MemorySource {
    frames: Vec<Option<Vec<u8>>>,
    sequential: bool,
}

impl MemorySource {
    /// Frames by sequence; `None` is a lost frame.
    #[must_use]
    pub fn new(frames: Vec<Option<Vec<u8>>>, sequential: bool) -> Self {
        Self { frames, sequential }
    }
}

impl BodySource for MemorySource {
    fn payload(&mut self, seq: u64) -> io::Result<Option<Vec<u8>>> {
        Ok(usize::try_from(seq).ok().and_then(|i| self.frames.get(i)).cloned().flatten())
    }

    fn sequential(&self) -> bool {
        self.sequential
    }
}

struct Pending {
    header: Header2,
    threshold: f32,
    sum: Accumulator,
    /// Video frame where this frame was first seen.
    at: u64,
}

/// What a scan of video frames counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ScanStats {
    /// Video frames seen.
    pub video_frames: u64,
    /// Video frames whose header could not be read.
    pub unreadable: u64,
    /// Video frames of another stream, or of the leader.
    pub foreign: u64,
    /// Distinct body frames whose body failed its checks.
    pub bad: u64,
}

/// A source over luma frames in video order, such as an FFmpeg pipe. Frames
/// are shown several times (`hold`): copies are averaged before reading.
pub struct VideoSource<I> {
    frames: I,
    info: StreamInfo,
    pending: Option<Pending>,
    waiting: Vec<Pending>,
    ready: VecDeque<BodyAt>,
    ended: bool,
    floor: u64,
    stats: ScanStats,
}

impl<I: Iterator<Item = io::Result<Vec<u8>>>> VideoSource<I> {
    /// Read body frames of the stream `info` from `frames`.
    pub fn new(frames: I, info: StreamInfo) -> Self {
        Self {
            frames,
            info,
            pending: None,
            waiting: Vec::new(),
            ready: VecDeque::new(),
            ended: false,
            floor: 0,
            stats: ScanStats::default(),
        }
    }

    /// Counts so far.
    #[must_use]
    pub fn stats(&self) -> ScanStats {
        self.stats
    }

    fn belongs(&self, h: &Header2) -> bool {
        h.kind == Kind::Body
            && h.stream_id == self.info.stream_id
            && h.profile == self.info.layout.profile()
            && (h.k, h.m, h.depth) == (self.info.k, self.info.m, self.info.depth)
    }

    fn flush(&mut self) {
        let layout = self.info.layout;
        let waiting = std::mem::take(&mut self.waiting);
        let bodies = parallel_map(&waiting, |p| p.sum.body(layout, p.threshold).ok());
        for (p, body) in waiting.iter().zip(bodies) {
            self.stats.bad += u64::from(body.is_none());
            let seq = u64::from(p.header.sequence);
            match self.ready.back_mut() {
                Some(last) if last.0 == seq => {
                    if last.1.is_none() {
                        last.1 = body;
                    }
                }
                _ => self.ready.push_back((seq, body, p.at)),
            }
        }
    }

    /// Take in more video frames. False when the video has ended.
    fn fill(&mut self) -> io::Result<bool> {
        if self.ended {
            return Ok(false);
        }
        let before = self.ready.len();
        while self.ready.len() == before {
            let Some(next) = self.frames.next() else {
                self.waiting.extend(self.pending.take());
                self.flush();
                self.ended = true;
                return Ok(self.ready.len() > before);
            };
            let luma = next?;
            self.stats.video_frames += 1;
            let Some((header, threshold)) = modem::read_header2(&luma) else {
                self.stats.unreadable += 1;
                continue;
            };
            if !self.belongs(&header) {
                self.stats.foreign += 1;
                continue;
            }
            match &mut self.pending {
                Some(p) if p.header == header => p.sum.add(&luma),
                _ => {
                    let at = self.stats.video_frames - 1;
                    let next = Pending { header, threshold, sum: Accumulator::new(&luma), at };
                    self.waiting.extend(self.pending.replace(next));
                    if self.waiting.len() >= workers() {
                        self.flush();
                    }
                }
            }
        }
        Ok(true)
    }
}

impl<I: Iterator<Item = io::Result<Vec<u8>>>> VideoSource<I> {
    /// The next body frame in the video, whatever its sequence number: `(sequence, payload)`,
    /// the payload `None` if its body failed its checks. `None` at the end of the video.
    ///
    /// # Errors
    ///
    /// Whatever the frames fail with.
    pub fn next_body(&mut self) -> io::Result<Option<(u64, Option<Vec<u8>>)>> {
        Ok(self.next_body_at()?.map(|(seq, body, _)| (seq, body)))
    }

    /// As [`Self::next_body`], and the number of the video frame (from 0) where it was first seen.
    ///
    /// # Errors
    ///
    /// Whatever the frames fail with.
    pub fn next_body_at(&mut self) -> io::Result<Option<BodyAt>> {
        loop {
            if let Some(front) = self.ready.pop_front() {
                self.floor = front.0 + 1;
                return Ok(Some(front));
            }
            if !self.fill()? {
                return Ok(None);
            }
        }
    }
}

impl<I: Iterator<Item = io::Result<Vec<u8>>>> BodySource for VideoSource<I> {
    fn payload(&mut self, seq: u64) -> io::Result<Option<Vec<u8>>> {
        if seq < self.floor {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "frames of a video pipe can only be read in order",
            ));
        }
        loop {
            while let Some(front) = self.ready.front() {
                match front.0.cmp(&seq) {
                    std::cmp::Ordering::Less => {
                        self.ready.pop_front();
                    }
                    std::cmp::Ordering::Equal => {
                        self.floor = seq + 1;
                        return Ok(self.ready.pop_front().and_then(|f| f.1));
                    }
                    std::cmp::Ordering::Greater => {
                        self.floor = seq + 1;
                        return Ok(None);
                    }
                }
            }
            if !self.fill()? {
                self.floor = seq + 1;
                return Ok(None);
            }
        }
    }

    fn sequential(&self) -> bool {
        true
    }
}

/// A body frame as the scan found it: sequence number, payload (`None` if lost), and the
/// number of the video frame where it was first seen.
pub type BodyAt = (u64, Option<Vec<u8>>, u64);

/// What the first frames of a video say about the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Head {
    /// The first body frame that could be read.
    pub header: Header2,
    /// How many video frames came before it.
    pub index: u64,
}

/// Find the first readable body frame (not the leader, not a header copy).
#[must_use]
pub fn probe_head(frames: impl Iterator<Item = io::Result<Vec<u8>>>) -> Option<Head> {
    for (index, luma) in (0u64..).zip(frames) {
        let Ok(luma) = luma else { return None };
        if let Some((header, _)) = modem::read_header2(&luma) {
            if header.kind == Kind::Body {
                return Some(Head { header, index });
            }
        }
    }
    None
}

/// What a short stretch of video frames says about where it lies in a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glimpse {
    /// No frame with a readable header: still pictures of the cards, or damage.
    Nothing,
    /// A frame of the stream or of its header copy: the leader is over.
    Stream,
    /// A frame of the description in the leader. At least `remaining` video frames after the
    /// frame at `index` (counted in the stretch) still belong to the description.
    Description {
        /// Video frames of the stretch before the frame that was read.
        index: u64,
        /// Video frames of the description that certainly follow it.
        remaining: u64,
    },
}

/// Look at a short stretch of frames and say what its first readable header is. This lets a
/// reader jump over the leader (FORMAT-2.md, chapter 8) without reading it.
#[must_use]
pub fn glimpse(frames: impl Iterator<Item = io::Result<Vec<u8>>>) -> Glimpse {
    for (index, luma) in (0u64..).zip(frames) {
        let Ok(luma) = luma else { return Glimpse::Nothing };
        let Some((h, _)) = modem::read_header2(&luma) else { continue };
        if h.kind != Kind::Leader {
            return Glimpse::Stream;
        }
        // the frame is shown `hold` times; the one after the last of this group is at least
        // (frames of the description after this one) * hold - hold + 1 frames away
        let after =
            u64::from(h.k).saturating_add(u64::from(h.m)).saturating_sub(u64::from(h.sequence) + 1);
        return Glimpse::Description { index, remaining: after.saturating_mul(u64::from(h.hold)) };
    }
    Glimpse::Nothing
}

/// What the last frames of a video say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tail {
    /// Length of the age file, from any final frame.
    pub stream_len: Option<u64>,
    /// Frames of the header copy, by index (data, then parity).
    pub copy: Vec<Option<Vec<u8>>>,
    /// The last body frame whose header could be read: its sequence number and how many
    /// video frames of the stretch came before it.
    pub last_body: Option<(u64, u64)>,
}

/// Read the last frames of a video: the final marker and the header copy.
/// `frames` must be a stretch that ends at the end of the video.
#[must_use]
pub fn probe_tail(frames: impl Iterator<Item = io::Result<Vec<u8>>>, head: &Header2) -> Tail {
    let layout = Layout::from_profile(head.profile);
    let mut stream_len = None;
    let mut slots: HashMap<u32, Option<Vec<u8>>> = HashMap::new();
    let mut copy_len = 0usize;
    let mut last_seq = None;
    let mut last_body = None;
    for (index, luma) in (0u64..).zip(frames.map_while(Result::ok)) {
        let Some((h, threshold)) = modem::read_header2(&luma) else { continue };
        if h.stream_id != head.stream_id || h.profile != head.profile {
            continue;
        }
        if h.kind == Kind::Body {
            last_body = Some((u64::from(h.sequence), index));
        }
        if let Some(len) = h.stream_len {
            if h.kind != Kind::Leader {
                stream_len = stream_len.or(Some(len));
            }
        }
        if h.kind != Kind::HeaderCopy {
            continue;
        }
        copy_len = copy_len.max(usize::from(h.k) + usize::from(COPY_PARITY));
        if last_seq == Some(h.sequence) {
            continue; // another copy of the same frame: the first read stands
        }
        last_seq = Some(h.sequence);
        let body = layout.and_then(|l| Accumulator::new(&luma).body(l, threshold).ok());
        let slot = slots.entry(h.sequence).or_insert(None);
        if slot.is_none() {
            *slot = body;
        }
    }
    let copy = (0..copy_len)
        .map(|i| slots.get(&u32::try_from(i).unwrap_or(u32::MAX)).cloned().flatten())
        .collect();
    Tail { stream_len, copy, last_body }
}

/// The format version of a video frame whose header envelope is intact.
#[must_use]
pub fn frame_version(luma: &[u8]) -> Option<u8> {
    (luma.len() == modem::FRAME_LEN).then(|| modem::read_version(luma)).flatten()
}
