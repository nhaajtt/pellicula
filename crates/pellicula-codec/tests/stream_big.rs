//! A stream of several gigabytes through the writer and the reader, with no FFmpeg and no
//! pictures: the bytes come from a generator, go through `Encoder2` frame by frame and are read
//! back by `Reader2` as they are made, so that only one superblock of each is ever held. The
//! checksum of what was read must equal the checksum of what was written. Slow: run with
//! `--ignored`; `PELLICULA_BIG_BYTES` sets the size (default 4 GiB).
#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    clippy::print_stderr
)]

use std::io::{Read, Result};
use std::time::Instant;

use pellicula_codec::{BodySource, Encoder2, Layout, Params2, Reader2, StreamInfo};
use pellicula_format::header2::Kind;

/// `len` bytes of an xorshift generator, and the checksum of what it gave (FNV-1a).
struct Source {
    left: u64,
    x: u32,
    sum: u64,
}

impl Source {
    fn new(len: u64) -> Self {
        Self { left: len, x: 2_463_534_242, sum: 0xcbf2_9ce4_8422_2325 }
    }
}

impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        let n = buf.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        for b in &mut buf[..n] {
            self.x ^= self.x << 13;
            self.x ^= self.x >> 17;
            self.x ^= self.x << 5;
            *b = (self.x >> 8) as u8;
            self.sum = (self.sum ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// Body frames as the writer makes them, handed to the reader in order.
struct Live<R> {
    enc: Encoder2<R>,
    next: u64,
}

impl<R: Read> BodySource for Live<R> {
    fn payload(&mut self, seq: u64) -> Result<Option<Vec<u8>>> {
        assert!(seq >= self.next, "frames are asked for in order");
        loop {
            let Some((h, payload)) = self.enc.next_planned().unwrap() else { return Ok(None) };
            match h.kind {
                Kind::Body => {
                    let at = u64::from(h.sequence);
                    self.next = at + 1;
                    if at == seq {
                        return Ok(Some(payload));
                    }
                }
                Kind::HeaderCopy | Kind::Leader => {}
            }
        }
    }

    fn sequential(&self) -> bool {
        true
    }
}

#[test]
#[ignore = "slow: several gigabytes through the writer and the reader; run with --ignored"]
fn a_stream_of_gigabytes_goes_through_the_writer_and_the_reader() {
    let len: u64 =
        std::env::var("PELLICULA_BIG_BYTES").ok().and_then(|v| v.parse().ok()).unwrap_or(4 << 30);
    let params = Params2 {
        layout: Layout::from_profile(4).unwrap(),
        k: 223,
        m: 32,
        depth: 11,
        hold: 1,
        volume: 0,
        stream_id: [9; 8],
    };
    let started = Instant::now();
    let mut source = Source::new(len);
    let mut check = 0xcbf2_9ce4_8422_2325u64;
    let (frames, read) = {
        let enc = Encoder2::new(&mut source, params).unwrap();
        let info = StreamInfo {
            layout: params.layout,
            stream_id: params.stream_id,
            k: params.k,
            m: params.m,
            depth: params.depth,
            hold: params.hold,
            stream_len: len,
            copy: Vec::new(),
        };
        let mut reader = Reader2::new(info, Live { enc, next: 0 }).unwrap();
        let mut buf = vec![0u8; 1 << 20];
        let mut read = 0u64;
        loop {
            let n = reader.read(&mut buf).unwrap();
            if n == 0 {
                break;
            }
            for b in &buf[..n] {
                check = (check ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
            }
            read += n as u64;
        }
        (reader.stats().fetched, read)
    };
    eprintln!(
        "BIG {len} bytes written, {read} read, {frames} frames fetched, {:.0} s, checksums {:016x} / {:016x}",
        started.elapsed().as_secs_f64(),
        source.sum,
        check
    );
    assert_eq!(read, len);
    assert_eq!(source.sum, check, "the bytes read are not the bytes written");
}
