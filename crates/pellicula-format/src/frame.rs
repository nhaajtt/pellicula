//! The body of a frame: payload, checksum and interleaved Reed-Solomon parity.

use core::fmt;

use pellicula_fec::ReedSolomon;

use crate::crc::crc32c;
use crate::layout::{BODY_PARITY, CODEWORD, CODEWORD_DATA, Layout, PAYLOAD_CRC};

/// Why a frame body could not be produced or recovered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrameError {
    /// A buffer does not have the length the layout requires.
    WrongLength,
    /// More damage than the parity can repair.
    Unrecoverable,
    /// Repair succeeded but the payload checksum disagrees.
    ChecksumMismatch,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::WrongLength => "frame buffer has the wrong length",
            Self::Unrecoverable => "frame is too damaged to repair",
            Self::ChecksumMismatch => "frame payload checksum mismatch",
        })
    }
}

impl core::error::Error for FrameError {}

fn codec() -> Result<ReedSolomon, FrameError> {
    ReedSolomon::new(BODY_PARITY).map_err(|_| FrameError::WrongLength)
}

/// Turn one frame's payload into the bytes drawn in the body.
///
/// # Errors
///
/// [`FrameError::WrongLength`] unless `payload` is exactly
/// [`Layout::payload_len`] bytes.
pub fn encode_body(layout: Layout, payload: &[u8]) -> Result<Vec<u8>, FrameError> {
    if payload.len() != layout.payload_len() {
        return Err(FrameError::WrongLength);
    }
    let n = layout.codewords();
    let rs = codec()?;
    let mut block = Vec::with_capacity(payload.len() + PAYLOAD_CRC);
    block.extend_from_slice(payload);
    block.extend_from_slice(&crc32c(payload).to_be_bytes());

    let mut body = vec![0u8; layout.body_len()];
    let mut parity = [0u8; BODY_PARITY];
    for (i, data) in block.chunks_exact(CODEWORD_DATA).enumerate() {
        rs.encode(data, &mut parity).map_err(|_| FrameError::WrongLength)?;
        for (t, &byte) in data.iter().chain(&parity).enumerate() {
            body[t * n + i] = byte;
        }
    }
    Ok(body)
}

/// Numbers of least-trusted bytes treated as erasures, tried in order, when
/// a codeword does not decode on its own. An erasure costs half of what an
/// unknown error costs, so good hints roughly double what can be repaired.
const HINT_STEPS: [usize; 7] = [4, 8, 12, 16, 20, 24, 28];

/// Repair the bytes read from a body and return the payload.
///
/// # Errors
///
/// - [`FrameError::WrongLength`] unless `body` is [`Layout::body_len`] bytes.
/// - [`FrameError::Unrecoverable`] if any codeword is beyond repair.
/// - [`FrameError::ChecksumMismatch`] if the repaired payload fails its
///   checksum, which means a codeword was repaired into the wrong data.
pub fn decode_body(layout: Layout, body: &[u8]) -> Result<Vec<u8>, FrameError> {
    decode(layout, body, None)
}

/// Like [`decode_body`], with a hint for every byte: `trust[i]` says how
/// clearly byte `i` was read, 0 being a coin toss. When a codeword cannot be
/// repaired blindly, its least-trusted bytes are treated as missing.
///
/// Hints only ever turn a failure into another attempt; the payload checksum
/// still decides whether the result is accepted.
///
/// # Errors
///
/// As [`decode_body`]; also [`FrameError::WrongLength`] unless `trust` is as
/// long as `body`.
pub fn decode_body_with_trust(
    layout: Layout,
    body: &[u8],
    trust: &[u8],
) -> Result<Vec<u8>, FrameError> {
    if trust.len() != body.len() {
        return Err(FrameError::WrongLength);
    }
    decode(layout, body, Some(trust))
}

fn decode(layout: Layout, body: &[u8], trust: Option<&[u8]>) -> Result<Vec<u8>, FrameError> {
    if body.len() != layout.body_len() {
        return Err(FrameError::WrongLength);
    }
    let n = layout.codewords();
    let rs = codec()?;
    let mut block = Vec::with_capacity(n * CODEWORD_DATA);
    let mut word = [0u8; CODEWORD];
    for i in 0..n {
        for (t, byte) in word.iter_mut().enumerate() {
            *byte = body[t * n + i];
        }
        if rs.decode(&mut word, &[]).is_err() {
            // A failed attempt leaves the word as it was read.
            let trust = trust.ok_or(FrameError::Unrecoverable)?;
            let mut order: Vec<usize> = (0..CODEWORD).collect();
            order.sort_by_key(|&t| trust[t * n + i]);
            HINT_STEPS
                .iter()
                .find(|&&count| rs.decode(&mut word, &order[..count]).is_ok())
                .ok_or(FrameError::Unrecoverable)?;
        }
        block.extend_from_slice(&word[..CODEWORD_DATA]);
    }
    let (payload, crc) = block.split_at(block.len() - PAYLOAD_CRC);
    if crc != crc32c(payload).to_be_bytes() {
        return Err(FrameError::ChecksumMismatch);
    }
    block.truncate(block.len() - PAYLOAD_CRC);
    Ok(block)
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::as_conversions)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        Layout::from_profile(8).unwrap()
    }

    fn payload(l: Layout) -> Vec<u8> {
        (0..l.payload_len()).map(|i| (i * 31 + i / 7) as u8).collect()
    }

    #[test]
    fn every_error_says_something_different() {
        let all =
            [FrameError::WrongLength, FrameError::Unrecoverable, FrameError::ChecksumMismatch];
        let said: std::collections::HashSet<String> = all.iter().map(ToString::to_string).collect();
        assert_eq!(said.len(), all.len());
        assert!(said.iter().all(|text| text.len() > 10));
    }

    #[test]
    fn round_trips_for_every_profile() {
        for p in Layout::CELLS {
            let l = Layout::from_profile(p).unwrap();
            let data = payload(l);
            let body = encode_body(l, &data).unwrap();
            assert_eq!(body.len(), l.body_len());
            assert_eq!(decode_body(l, &body).unwrap(), data);
        }
    }

    #[test]
    fn wrong_lengths_are_refused() {
        let l = layout();
        assert_eq!(encode_body(l, &[0; 10]), Err(FrameError::WrongLength));
        assert_eq!(decode_body(l, &[0; 10]), Err(FrameError::WrongLength));
    }

    #[test]
    fn a_contiguous_burst_is_spread_over_all_codewords() {
        let l = layout();
        let data = payload(l);
        let mut body = encode_body(l, &data).unwrap();
        // 16 errors per codeword times 15 codewords, all in one run.
        let burst = l.codewords() * BODY_PARITY / 2;
        for b in &mut body[1000..1000 + burst] {
            *b ^= 0xFF;
        }
        assert_eq!(decode_body(l, &body).unwrap(), data);
        body[1000 + burst] ^= 0xFF;
        assert_eq!(decode_body(l, &body), Err(FrameError::Unrecoverable));
    }

    #[test]
    fn trust_hints_repair_what_blind_decoding_cannot() {
        let l = layout();
        let data = payload(l);
        let mut body = encode_body(l, &data).unwrap();
        // 26 wrong bytes in every codeword: far beyond the 16 repairable blindly.
        let n = l.codewords();
        let mut trust = vec![200u8; body.len()];
        for i in 0..n {
            for t in 0..26 {
                let at = (t * 9 + i) % CODEWORD * n + i;
                body[at] ^= 0x5A;
                trust[at] = 3;
            }
        }
        assert_eq!(decode_body(l, &body), Err(FrameError::Unrecoverable));
        assert_eq!(decode_body_with_trust(l, &body, &trust).unwrap(), data);
        // Hints that point at the wrong bytes do not help, and do no harm.
        let misleading: Vec<u8> = trust.iter().map(|&t| 203 - t).collect();
        assert!(decode_body_with_trust(l, &body, &misleading).is_err());
        assert_eq!(decode_body_with_trust(l, &body, &[]), Err(FrameError::WrongLength));
    }

    #[test]
    fn noise_is_not_accepted_as_a_frame() {
        let l = layout();
        let mut x = 0x1234_5678_u32;
        let noise: Vec<u8> = (0..l.body_len())
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect();
        assert!(decode_body(l, &noise).is_err());
    }
}
