//! Writes a byte stream as format 2 frames (FORMAT-2.md, chapter 4).

use std::collections::VecDeque;
use std::fmt;
use std::io::{self, Read};

use pellicula_fec::ReedSolomon;
use pellicula_format::header2::{Header2, Header2Error, Kind};
use pellicula_format::layout2::Plan;
use pellicula_format::{Layout, frame, group};

use crate::modem;
use crate::stream::{parallel_map, workers};

/// Most bytes of an age header the format accepts.
pub const MAX_AGE_HEADER: usize = 64 * 1024;
/// Parity frames of the header copy.
pub const COPY_PARITY: u8 = 8;

/// How a stream is laid out and protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Params2 {
    /// Body cell geometry.
    pub layout: Layout,
    /// Data frames of a full group, 1 to 254.
    pub k: u8,
    /// Parity frames per group, 1 to 254.
    pub m: u8,
    /// Groups per superblock, 1 to 16. Writers use an odd value.
    pub depth: u8,
    /// Video frames each frame is shown for, 1 to 30.
    pub hold: u8,
    /// Volume number.
    pub volume: u16,
    /// Random identifier of the stream.
    pub stream_id: [u8; 8],
}

/// Why writing stopped.
#[derive(Debug)]
#[non_exhaustive]
pub enum Encode2Error {
    /// Reading the input failed.
    Io(io::Error),
    /// The parameters break the format rules.
    Params(Header2Error),
    /// The stream is longer than the format can number.
    TooLong,
}

impl fmt::Display for Encode2Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "cannot read the input: {e}"),
            Self::Params(e) => write!(f, "invalid settings: {e}"),
            Self::TooLong => f.write_str("the stream is too long for format 2"),
        }
    }
}

impl std::error::Error for Encode2Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for Encode2Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Parity being built for one superblock, group by group, as data frames arrive.
struct Accumulators {
    rs: ReedSolomon,
    payload: usize,
    m: usize,
    /// `((g * payload) + x) * m + t`
    state: Vec<u8>,
}

impl Accumulators {
    fn new(m: usize, payload: usize, groups: usize) -> Result<Self, Encode2Error> {
        let rs = ReedSolomon::new(m).map_err(|_| Encode2Error::TooLong)?;
        Ok(Self { rs, payload, m, state: vec![0; groups * payload * m] })
    }

    fn add(&mut self, group: usize, data: &[u8]) {
        let base = group * self.payload * self.m;
        let cells = self.state.get_mut(base..base + self.payload * self.m);
        for (cell, &byte) in cells.into_iter().flat_map(|c| c.chunks_exact_mut(self.m)).zip(data) {
            self.rs.absorb(cell, byte);
        }
    }

    fn reset(&mut self) {
        self.state.fill(0);
    }

    /// Parity row `t` of group `g`.
    fn frame(&self, g: usize, t: usize) -> Vec<u8> {
        let base = g * self.payload * self.m;
        (0..self.payload)
            .map(|x| self.state.get(base + x * self.m + t).copied().unwrap_or(0))
            .collect()
    }
}

/// Reads bytes and yields luma frames, in video order.
///
/// Memory: the parity of the open superblock (`D * m * P` bytes), and, until
/// it is known that the stream is longer than one superblock, that
/// superblock's data frames (at most `D * k * P`).
pub struct Encoder2<R> {
    reader: R,
    params: Params2,
    payload: usize,
    q: usize,
    carry: Option<u8>,
    eof: bool,
    started: bool,
    consumed: u64,
    data_frames: u64,
    seq: u64,
    // the open superblock
    in_block: usize,
    block: u64,
    held: Option<Vec<Vec<u8>>>,
    acc: Option<Accumulators>,
    // header copy
    first: Vec<Vec<u8>>,
    head_len: Option<usize>,
    finished: bool,
    queue: VecDeque<(Header2, Vec<u8>)>,
    drawn: VecDeque<(u16, Vec<u8>)>,
    /// Body frames per volume, if the video is cut.
    volume_len: Option<u64>,
    volume: u16,
}

impl<R: Read> Encoder2<R> {
    /// Start writing `reader`.
    ///
    /// # Errors
    ///
    /// [`Encode2Error::Params`] if the parameters break the format rules.
    pub fn new(reader: R, params: Params2) -> Result<Self, Encode2Error> {
        Plan::new(params.k, params.m, params.depth, 1)
            .ok_or(Encode2Error::Params(Header2Error::Invalid("group shape")))?;
        Header2 {
            profile: params.layout.profile(),
            stream_id: params.stream_id,
            sequence: 0,
            k: params.k,
            m: params.m,
            depth: params.depth,
            kind: Kind::Body,
            hold: params.hold,
            volume: params.volume,
            stream_len: None,
        }
        .encode()
        .map_err(Encode2Error::Params)?;
        let q = usize::from(params.k) * usize::from(params.depth);
        Ok(Self {
            reader,
            payload: params.layout.payload_len(),
            params,
            q,
            carry: None,
            eof: false,
            started: false,
            consumed: 0,
            data_frames: 0,
            seq: 0,
            in_block: 0,
            block: 0,
            held: Some(Vec::new()),
            acc: None,
            first: Vec::new(),
            head_len: None,
            finished: false,
            queue: VecDeque::new(),
            drawn: VecDeque::new(),
            volume_len: None,
            volume: params.volume,
        })
    }

    /// Number the volumes: a new one starts every `frames` body frames (at least 1).
    #[must_use]
    pub fn with_volume_frames(mut self, frames: u64) -> Self {
        self.volume_len = Some(frames.max(1));
        self
    }

    /// The next frame, [`modem::FRAME_LEN`] luma bytes, or `None` after the last.
    ///
    /// # Errors
    ///
    /// [`Encode2Error::Io`] if the input fails, [`Encode2Error::TooLong`] if
    /// the numbering is exhausted.
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, Encode2Error> {
        Ok(self.next_frame_in_volume()?.map(|(_, luma)| luma))
    }

    /// As [`Self::next_frame`], with the number of the volume the frame belongs to.
    ///
    /// # Errors
    ///
    /// As [`Self::next_frame`].
    pub fn next_frame_in_volume(&mut self) -> Result<Option<(u16, Vec<u8>)>, Encode2Error> {
        if let Some(frame) = self.drawn.pop_front() {
            return Ok(Some(frame));
        }
        while self.queue.len() < workers() && !self.finished {
            self.produce()?;
        }
        let batch: Vec<_> = (0..workers()).map_while(|_| self.queue.pop_front()).collect();
        let layout = self.params.layout;
        for luma in parallel_map(&batch, |(header, payload)| {
            let body = frame::encode_body(layout, payload).map_err(|_| Encode2Error::TooLong)?;
            let volume = header.volume;
            let header = header.encode().map_err(Encode2Error::Params)?;
            Ok::<_, Encode2Error>((volume, modem::render(layout, &header, &body)))
        }) {
            self.drawn.push_back(luma?);
        }
        Ok(self.drawn.pop_front())
    }

    /// The next frame as header and payload, before it is drawn.
    ///
    /// # Errors
    ///
    /// As [`Self::next_frame`]. Do not mix the two on one encoder.
    pub fn next_planned(&mut self) -> Result<Option<(Header2, Vec<u8>)>, Encode2Error> {
        while self.queue.is_empty() && !self.finished {
            self.produce()?;
        }
        Ok(self.queue.pop_front())
    }

    /// Total frames produced so far, data and parity, without the header copy.
    #[must_use]
    pub fn body_frames(&self) -> u64 {
        self.seq
    }

    fn push(
        &mut self,
        kind: Kind,
        sequence: u64,
        payload: Vec<u8>,
        final_len: Option<u64>,
        shape: (u8, u8, u8),
    ) -> Result<(), Encode2Error> {
        let (k, m, depth) = shape;
        if let (Kind::Body, Some(len)) = (kind, self.volume_len) {
            self.volume = u16::try_from(sequence / len).map_err(|_| Encode2Error::TooLong)?;
        }
        let header = Header2 {
            profile: self.params.layout.profile(),
            stream_id: self.params.stream_id,
            sequence: u32::try_from(sequence).map_err(|_| Encode2Error::TooLong)?,
            k,
            m,
            depth,
            kind,
            hold: self.params.hold,
            volume: self.volume,
            stream_len: final_len,
        };
        self.queue.push_back((header, payload));
        Ok(())
    }

    fn read_payload(&mut self) -> Result<Vec<u8>, Encode2Error> {
        let mut buf = vec![0u8; self.payload];
        let mut filled = 0;
        if let Some(byte) = self.carry.take() {
            buf[0] = byte;
            filled = 1;
        }
        filled += read_full(&mut self.reader, &mut buf[filled..])?;
        if filled == self.payload {
            let mut ahead = [0u8; 1];
            if read_full(&mut self.reader, &mut ahead)? == 1 {
                self.carry = Some(ahead[0]);
            } else {
                self.eof = true;
            }
        } else {
            self.eof = true;
        }
        self.consumed += u64::try_from(filled).map_err(|_| Encode2Error::TooLong)?;
        self.started = true;
        Ok(buf)
    }

    /// Make one data frame, and close the superblock when it is complete.
    fn produce(&mut self) -> Result<(), Encode2Error> {
        let payload = self.read_payload()?;
        let (k, m, depth) = (self.params.k, self.params.m, self.params.depth);
        self.push(Kind::Body, self.seq, payload.clone(), None, (k, m, depth))?;
        self.seq += 1;
        self.data_frames += 1;
        self.remember_head(&payload);

        let i = self.in_block;
        self.in_block += 1;
        if let Some(held) = &mut self.held {
            held.push(payload);
        } else {
            let g = i % usize::from(depth);
            self.acc.as_mut().ok_or(Encode2Error::TooLong)?.add(g, &payload);
        }
        if self.held.as_ref().is_some_and(|h| h.len() == self.q) && !self.eof {
            // More follows: the stream has a full superblock, so every group count is D.
            let held = self.held.take().unwrap_or_default();
            let mut acc = Accumulators::new(usize::from(m), self.payload, usize::from(depth))?;
            for (i, frame) in held.iter().enumerate() {
                acc.add(i % usize::from(depth), frame);
            }
            self.acc = Some(acc);
        }
        if self.in_block == self.q || self.eof {
            self.close_block()?;
        }
        Ok(())
    }

    fn remember_head(&mut self, payload: &[u8]) {
        if let Some(h) = self.head_len {
            if self.first.len() < (h + 16).div_ceil(self.payload).max(1) {
                self.first.push(payload.to_vec());
            }
            return;
        }
        self.first.push(payload.to_vec());
        let joined: Vec<u8> = self.first.iter().flatten().copied().collect();
        if let Some(h) = age_header_len(&joined) {
            self.head_len = Some(h);
        } else if joined.len() > MAX_AGE_HEADER + self.payload || self.eof {
            self.head_len = Some(0);
        }
        if let Some(h) = self.head_len {
            self.first.truncate((h + 16).div_ceil(self.payload).max(1));
        }
    }

    fn close_block(&mut self) -> Result<(), Encode2Error> {
        let (k, m, depth) = (self.params.k, self.params.m, self.params.depth);
        let last = self.eof;
        let r = self.in_block;
        // groups of this superblock
        let e = match &self.held {
            Some(_) => {
                // the whole stream is one superblock shorter than (or exactly) Q
                let plan = Plan::new(k, m, depth, self.data_frames).ok_or(Encode2Error::TooLong)?;
                usize::try_from(
                    plan.groups_in(u64::try_from(r).map_err(|_| Encode2Error::TooLong)?),
                )
                .map_err(|_| Encode2Error::TooLong)?
            }
            None => r.min(usize::from(depth)),
        };
        if let Some(held) = self.held.take() {
            let mut acc = Accumulators::new(usize::from(m), self.payload, e)?;
            for (i, frame) in held.iter().enumerate() {
                acc.add(i % e, frame);
            }
            self.acc = Some(acc);
        }
        let acc = self.acc.take().ok_or(Encode2Error::TooLong)?;
        let final_len = last.then_some(self.consumed);
        // parity frame j (position r + j) belongs to group (r + j) mod e, row j div e
        for pos in 0..e * usize::from(m) {
            let (group, row) = ((r + pos) % e, pos / e);
            self.push(Kind::Body, self.seq, acc.frame(group, row), final_len, (k, m, depth))?;
            self.seq += 1;
        }
        if last {
            self.copy_frames()?;
            self.finished = true;
        } else {
            let mut acc = acc;
            acc.reset();
            self.acc = Some(acc);
            self.in_block = 0;
            self.block += 1;
        }
        Ok(())
    }

    fn copy_frames(&mut self) -> Result<(), Encode2Error> {
        let kh = self.first.len().max(1);
        let frames = std::mem::take(&mut self.first);
        let parity = group::parity_frames(&frames, usize::from(COPY_PARITY))
            .map_err(|_| Encode2Error::TooLong)?;
        let kh_u8 = u8::try_from(kh).map_err(|_| Encode2Error::TooLong)?;
        for (i, payload) in frames.into_iter().chain(parity).enumerate() {
            let index = u64::try_from(i).map_err(|_| Encode2Error::TooLong)?;
            self.push(
                Kind::HeaderCopy,
                index,
                payload,
                Some(self.consumed),
                (kh_u8, COPY_PARITY, 1),
            )?;
        }
        Ok(())
    }
}

/// Length of an age header at the start of `bytes`, if it is complete.
#[must_use]
pub fn age_header_len(bytes: &[u8]) -> Option<usize> {
    let start = bytes.windows(5).position(|w| w == b"\n--- ")?;
    let end = bytes.get(start + 1..)?.iter().position(|&b| b == b'\n')?;
    Some(start + 1 + end + 1)
}

fn read_full(reader: &mut impl Read, mut buf: &mut [u8]) -> io::Result<usize> {
    let mut total = 0;
    while !buf.is_empty() {
        match reader.read(buf) {
            Ok(0) => break,
            Ok(n) => {
                total += n;
                buf = &mut buf[n..];
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}
