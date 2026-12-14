//! Hiding the exact size of what is stored.
//!
//! The compressed stream is followed by empty LZ4 skippable frames so that
//! its total length is one of a sparse set of round values (the Padmé
//! scheme: at most 12 % is added, less as the size grows). Any LZ4 tool
//! ignores such frames.

use std::io::{self, Read, Write};

use lz4_flex::frame::{Error as Lz4Error, FrameDecoder};

/// First of the sixteen magic numbers that mark a skippable frame.
const SKIPPABLE: [u8; 4] = 0x184D_2A50_u32.to_le_bytes();
/// Magic number and length field of a skippable frame.
const FRAME_HEAD: u64 = 8;
/// Most padding put into one frame.
const FRAME_MAX: u64 = 1 << 30;

/// The smallest permitted length that is at least `len`.
pub(crate) fn padded_len(len: u64) -> u64 {
    if len < 2 {
        return len;
    }
    let bits = u64::from(len.ilog2());
    let kept = u64::from(bits.ilog2()) + 1;
    let mask = (1u64 << (bits - kept)) - 1;
    len.checked_add(mask).map_or(len, |raised| raised & !mask)
}

/// Counts what passes through, to know how much padding to add.
pub(crate) struct Counting<W> {
    inner: W,
    written: u64,
}

impl<W: Write> Counting<W> {
    pub(crate) fn new(inner: W) -> Self {
        Self { inner, written: 0 }
    }

    /// Append the padding and hand back the writer.
    pub(crate) fn pad(mut self) -> io::Result<W> {
        // Every frame needs its own head, so there is always at least one.
        let mut left = padded_len(self.written.saturating_add(FRAME_HEAD)) - self.written;
        let zeros = [0u8; 8192];
        while left > 0 {
            let mut frame = left.min(FRAME_HEAD + FRAME_MAX);
            if (1..FRAME_HEAD).contains(&(left - frame)) {
                frame -= FRAME_HEAD; // leave room for the head of the next one
            }
            let mut body = frame - FRAME_HEAD;
            let field = u32::try_from(body).map_err(io::Error::other)?;
            self.inner.write_all(&SKIPPABLE)?;
            self.inner.write_all(&field.to_le_bytes())?;
            while body > 0 {
                let part = usize::try_from(body).map_or(zeros.len(), |b| b.min(zeros.len()));
                self.inner.write_all(&zeros[..part])?;
                body -= u64::try_from(part).map_err(io::Error::other)?;
            }
            left -= frame;
        }
        Ok(self.inner)
    }
}

impl<W: Write> Write for Counting<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.written += u64::try_from(n).map_err(io::Error::other)?;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Decompresses a stream and steps over the padding after it. Padding must
/// be empty and must come last.
pub(crate) struct Unpadded<R: Read> {
    inner: FrameDecoder<R>,
    padded: bool,
}

impl<R: Read> Unpadded<R> {
    pub(crate) fn new(reader: R) -> Self {
        Self { inner: FrameDecoder::new(reader), padded: false }
    }
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

impl<R: Read> Read for Unpadded<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let mut ends = 0;
        loop {
            let error = match self.inner.read(buf) {
                // The first empty read is the end of a frame; only a second
                // one in a row means that nothing follows it.
                Ok(0) if ends == 0 => {
                    ends = 1;
                    continue;
                }
                Ok(0) => return Ok(0),
                Ok(_) if self.padded => return Err(invalid("data after the padding")),
                Ok(n) => return Ok(n),
                Err(error) => error,
            };
            let skip = match error.get_ref().and_then(|e| e.downcast_ref::<Lz4Error>()) {
                Some(Lz4Error::SkippableFrame(len)) => u64::from(*len),
                _ => return Err(error),
            };
            // The decoder has consumed the frame's head and nothing more.
            self.padded = true;
            ends = 0;
            let mut body = self.inner.get_mut().take(skip);
            let mut chunk = [0u8; 8192];
            let mut seen = 0u64;
            loop {
                let n = body.read(&mut chunk)?;
                if n == 0 {
                    break;
                }
                if chunk[..n].iter().any(|&b| b != 0) {
                    return Err(invalid("padding is not empty"));
                }
                seen += u64::try_from(n).map_err(io::Error::other)?;
            }
            if seen != skip {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "padding is cut short"));
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use lz4_flex::frame::FrameEncoder;

    use super::*;

    fn sealed(data: &[u8]) -> Vec<u8> {
        let mut packed = FrameEncoder::new(Counting::new(Vec::new()));
        packed.write_all(data).unwrap();
        packed.finish().unwrap().pad().unwrap()
    }

    fn opened(stream: &[u8]) -> io::Result<Vec<u8>> {
        let mut data = Vec::new();
        Unpadded::new(stream).read_to_end(&mut data)?;
        Ok(data)
    }

    #[test]
    fn lengths_follow_the_padme_scheme() {
        for (len, padded) in [(0, 0), (1, 1), (8, 8), (9, 10), (1000, 1024), (1025, 1088)] {
            assert_eq!(padded_len(len), padded, "{len}");
        }
        for len in (1..5_000_000u64).step_by(7919).chain([u64::MAX / 2, u64::MAX - 1, u64::MAX]) {
            let padded = padded_len(len);
            assert!(padded >= len && padded - len <= len / 8, "{len} -> {padded}");
            assert_eq!(padded_len(padded), padded);
        }
    }

    /// Bytes that do not compress.
    fn noise(size: usize) -> Vec<u8> {
        let mut state = 0x9E37_79B9_u32;
        (0..size)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state.to_le_bytes()[0]
            })
            .collect()
    }

    #[test]
    fn padded_streams_have_round_lengths_and_read_back() {
        for size in [0usize, 1, 5, 100, 4089, 70_000, 300_000] {
            let data = noise(size);
            let stream = sealed(&data);
            let length = u64::try_from(stream.len()).unwrap();
            assert_eq!(padded_len(length), length, "{size}");
            assert_eq!(opened(&stream).unwrap(), data, "{size}");
        }
    }

    #[test]
    fn different_sizes_can_share_a_length() {
        let lengths: std::collections::HashSet<usize> =
            (200_000..200_400).step_by(50).map(|size| sealed(&noise(size)).len()).collect();
        assert_eq!(lengths.len(), 1, "{lengths:?}");
    }

    #[test]
    fn tampered_padding_is_refused() {
        let good = sealed(&noise(100_000));
        assert!(opened(&good).is_ok());

        let mut dirty = good.clone();
        *dirty.last_mut().unwrap() = 1;
        assert_eq!(opened(&dirty).unwrap_err().to_string(), "padding is not empty");

        let short = &good[..good.len() - 1];
        assert_eq!(opened(short).unwrap_err().kind(), io::ErrorKind::UnexpectedEof);

        // A second stream hidden behind the padding is not read.
        let mut doubled = good.clone();
        doubled.extend_from_slice(&good);
        assert_eq!(opened(&doubled).unwrap_err().to_string(), "data after the padding");
    }

    #[test]
    fn mutated_streams_fail_politely_and_stay_bounded() {
        let good = sealed(&noise(30_000));
        let mut x = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let started = std::time::Instant::now();
        for round in 0..3000 {
            let mut stream = good.clone();
            for _ in 0..=(next() % 4) {
                let at = usize::try_from(next()).unwrap() % stream.len();
                match next() % 4 {
                    0 => stream[at] ^= 1 << (next() % 8),
                    1 => stream[at] = u8::try_from(next() % 256).unwrap(),
                    2 => stream.truncate(at),
                    _ => stream.insert(at, u8::try_from(next() % 256).unwrap()),
                }
                if stream.is_empty() {
                    stream.push(0);
                }
            }
            // Never more than a few megabytes may come out of 40 kB going in.
            let mut out = Vec::new();
            let result = Unpadded::new(&stream[..]).take(16 << 20).read_to_end(&mut out);
            assert!(out.len() < 16 << 20, "round {round}: unbounded output");
            if result.is_ok() {
                // Whatever is accepted is exactly what was stored.
                assert!(
                    out.is_empty() || out.len() == 30_000,
                    "round {round}: {} bytes",
                    out.len()
                );
            }
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(60));
    }
}
