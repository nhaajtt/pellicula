//! Reading a stream whose end is missing (FORMAT-2.md, chapter 7).
//!
//! Without the final marker the length of the stream, and so the shape of its last
//! superblock, is unknown. What is known: every superblock before the last frame
//! seen is full, and data frame `n` lies at sequence `n + (n div Q) * D * m` whatever
//! the length. [`Salvage2`] reads the frames in order, rebuilds what a full
//! superblock can rebuild, and gives the bytes of the stream up to the first data frame
//! that is gone, where it ends.

use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read};

use pellicula_format::group;

use crate::reader2::{StreamInfo, VideoSource};

/// Where a [`Salvage2`] stopped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SalvageStop {
    /// Data frames given.
    pub data_frames: u64,
    /// Video frame (from 0) where the last data frame given was first seen.
    pub last_seen_at: u64,
    /// Data frames rebuilt from their group.
    pub rebuilt: u64,
}

/// The bytes of a stream whose end is gone: the data frames in order up to the first one missing.
pub struct Salvage2<I> {
    src: VideoSource<I>,
    k: usize,
    m: usize,
    depth: usize,
    payload: usize,
    block: u64,
    carry: Option<(u64, Option<Vec<u8>>, u64)>,
    queue: VecDeque<(Vec<u8>, u64)>,
    cur: Vec<u8>,
    off: usize,
    ended: bool,
    stop: SalvageStop,
}

impl<I: Iterator<Item = io::Result<Vec<u8>>>> Salvage2<I> {
    /// Read the stream `info` describes (its length is not used) from `frames`.
    #[must_use]
    pub fn new(frames: I, info: StreamInfo) -> Self {
        let (k, m, depth) = (usize::from(info.k), usize::from(info.m), usize::from(info.depth));
        let payload = info.layout.payload_len();
        Self {
            src: VideoSource::new(frames, info),
            k,
            m,
            depth,
            payload,
            block: 0,
            carry: None,
            queue: VecDeque::new(),
            cur: Vec::new(),
            off: 0,
            ended: false,
            stop: SalvageStop::default(),
        }
    }

    /// What was given so far; after the end of the data, where it stopped.
    #[must_use]
    pub fn stop(&self) -> SalvageStop {
        self.stop
    }

    /// Video frames read so far.
    #[must_use]
    pub fn video_frames(&self) -> u64 {
        self.src.stats().video_frames
    }

    /// Read the frames of the next superblock and queue its data frames.
    fn next_block(&mut self) -> io::Result<()> {
        let data_len = self.depth * self.k;
        let span = u64::try_from(data_len + self.depth * self.m).unwrap_or(u64::MAX);
        let start = self.block * span;
        let next_start = start + span;
        let mut frames: BTreeMap<u64, (Option<Vec<u8>>, u64)> = BTreeMap::new();
        let mut complete = false;
        loop {
            let item = match self.carry.take() {
                Some(item) => Some(item),
                None => self.src.next_body_at()?,
            };
            let Some((seq, body, at)) = item else { break };
            if seq >= next_start {
                self.carry = Some((seq, body, at));
                complete = true;
                break;
            }
            if seq >= start {
                frames.insert(seq, (body, at));
            }
        }
        if frames.is_empty() {
            self.ended = true;
            return Ok(());
        }
        let data_len64 = u64::try_from(data_len).unwrap_or(u64::MAX);
        let parity_seen = frames.range(start + data_len64..).next().is_some();
        let mut data: Vec<Option<Vec<u8>>> = (0..data_len64)
            .map(|pos| {
                frames
                    .get(&(start + pos))
                    .and_then(|f| f.0.clone().filter(|b| b.len() == self.payload))
            })
            .collect();
        if complete || parity_seen {
            self.repair(&mut data, &frames, start);
        }
        for (pos, frame) in data.into_iter().enumerate() {
            let Some(frame) = frame else {
                self.ended = true;
                break;
            };
            let at = frames.get(&(start + u64::try_from(pos).unwrap_or(0))).map_or(0, |f| f.1);
            self.queue.push_back((frame, at));
        }
        self.block += 1;
        if !complete {
            self.ended = true;
        }
        Ok(())
    }

    /// Rebuild missing data frames of a full superblock from the parity frames that came.
    fn repair(
        &mut self,
        data: &mut [Option<Vec<u8>>],
        frames: &BTreeMap<u64, (Option<Vec<u8>>, u64)>,
        start: u64,
    ) {
        let (depth, k, m) = (self.depth, self.k, self.m);
        let data_len = depth * k;
        let to_u64 = |x: usize| u64::try_from(x).unwrap_or(u64::MAX);
        for lane in 0..depth {
            let members: Vec<usize> = (0..k).map(|idx| lane + idx * depth).collect();
            if members.iter().all(|&pos| data[pos].is_some()) {
                continue;
            }
            let mut group_frames: Vec<Option<Vec<u8>>> =
                members.iter().map(|&pos| data[pos].clone()).collect();
            for row in 0..m {
                let seq = start + to_u64(data_len + row * depth + lane);
                let parity =
                    frames.get(&seq).and_then(|f| f.0.clone()).filter(|b| b.len() == self.payload);
                group_frames.push(parity);
            }
            let lost = members.iter().filter(|&&pos| data[pos].is_none()).count();
            if group::rebuild(&mut group_frames, k, self.payload).is_err() {
                continue;
            }
            for (idx, &pos) in members.iter().enumerate() {
                if data[pos].is_none() {
                    data[pos] = group_frames[idx].take();
                }
            }
            self.stop.rebuilt += to_u64(lost);
        }
    }
}

impl<I: Iterator<Item = io::Result<Vec<u8>>>> Read for Salvage2<I> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        while self.off >= self.cur.len() {
            if let Some((frame, at)) = self.queue.pop_front() {
                self.cur = frame;
                self.off = 0;
                self.stop.data_frames += 1;
                self.stop.last_seen_at = at;
            } else if self.ended {
                return Ok(0);
            } else {
                self.next_block()?;
            }
        }
        let take = buf.len().min(self.cur.len() - self.off);
        buf[..take].copy_from_slice(&self.cur[self.off..self.off + take]);
        self.off += take;
        Ok(take)
    }
}
