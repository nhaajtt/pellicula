//! The header carried by every video frame.
//!
//! The header is the only part of a frame that is not encrypted. It tells the
//! decoder which stream the frame belongs to, where it sits in that stream and
//! how the stream is protected, so that frames can be dropped, repeated or
//! arrive from a different video without confusing the decoder.
//!
//! On the wire a header is [`ENCODED_LEN`] bytes: [`RAW_LEN`] bytes of fields
//! ending in a CRC-32C, followed by Reed-Solomon parity that repairs up to
//! [`PARITY_LEN`]` / 2` damaged bytes.
//!
//! | Offset | Size | Field |
//! |---|---|---|
//! | 0 | 2 | magic `"PL"` |
//! | 2 | 1 | format version |
//! | 3 | 1 | modulation profile |
//! | 4 | 8 | stream id |
//! | 12 | 4 | frame sequence number, big endian |
//! | 16 | 1 | data frames per group |
//! | 17 | 1 | parity frames per group |
//! | 18 | 1 | flags |
//! | 19 | 1 | reserved, zero |
//! | 20 | 8 | stream length in bytes, big endian; zero unless in the final group |
//! | 28 | 4 | CRC-32C of bytes 0..28, big endian |
//! | 32 | 32 | Reed-Solomon parity over bytes 0..32 |

use core::fmt;

use pellicula_fec::ReedSolomon;

use crate::crc::crc32c;

/// First two bytes of every header.
pub const MAGIC: [u8; 2] = *b"PL";

/// The format version this crate reads and writes.
pub const VERSION: u8 = 1;

/// Header length before error-correction parity.
pub const RAW_LEN: usize = 32;

/// Parity bytes appended to the header.
pub const PARITY_LEN: usize = 32;

/// Header length as stored in a frame.
pub const ENCODED_LEN: usize = RAW_LEN + PARITY_LEN;

/// Largest number of frames in one protection group.
pub const MAX_GROUP: usize = pellicula_fec::MAX_CODEWORD;

const FLAG_FINAL_GROUP: u8 = 0b0000_0001;
const KNOWN_FLAGS: u8 = FLAG_FINAL_GROUP;

/// Why a header was rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HeaderError {
    /// Too damaged to repair, or not a header at all.
    Unreadable,
    /// Written by a newer, incompatible version of the format.
    UnsupportedVersion(u8),
    /// The fields contradict each other or the format rules.
    Invalid(&'static str),
}

impl fmt::Display for HeaderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable => f.write_str("frame header is unreadable"),
            Self::UnsupportedVersion(v) => write!(f, "format version {v} is not supported"),
            Self::Invalid(why) => write!(f, "invalid frame header: {why}"),
        }
    }
}

impl core::error::Error for HeaderError {}

/// Decoded contents of a frame header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Header {
    /// Identifier of the modulation profile used for the rest of the frame.
    pub profile: u8,
    /// Random identifier shared by all frames of one stream.
    pub stream_id: [u8; 8],
    /// Position of this frame in the stream, counting data and parity frames.
    pub sequence: u32,
    /// Data frames in every full group. At least 1.
    pub group_data: u8,
    /// Parity frames added to every group. May be 0.
    pub group_parity: u8,
    /// Total length of the protected byte stream. Present only on frames of
    /// the final group, because a streaming encoder does not know it earlier.
    pub stream_len: Option<u64>,
}

impl Header {
    /// Frames per full group, data and parity together.
    #[must_use]
    pub fn group_len(&self) -> u32 {
        u32::from(self.group_data) + u32::from(self.group_parity)
    }

    /// Index of the group this frame belongs to.
    #[must_use]
    pub fn group_index(&self) -> u32 {
        self.sequence / self.group_len().max(1)
    }

    /// Position of this frame inside its group. Positions below
    /// [`Self::group_data`] hold data, the rest hold parity.
    #[must_use]
    pub fn index_in_group(&self) -> u32 {
        self.sequence % self.group_len().max(1)
    }

    fn validate(&self) -> Result<(), HeaderError> {
        if self.group_data == 0 {
            return Err(HeaderError::Invalid("a group needs at least one data frame"));
        }
        if usize::from(self.group_data) + usize::from(self.group_parity) > MAX_GROUP {
            return Err(HeaderError::Invalid("group is larger than 255 frames"));
        }
        Ok(())
    }

    /// Serialise with checksum and parity.
    ///
    /// # Errors
    ///
    /// [`HeaderError::Invalid`] if the group shape breaks the format rules.
    pub fn encode(&self) -> Result<[u8; ENCODED_LEN], HeaderError> {
        self.validate()?;
        let mut out = [0u8; ENCODED_LEN];
        let (raw, parity) = out.split_at_mut(RAW_LEN);

        let mut w = Writer { buf: raw, at: 0 };
        w.put(&MAGIC);
        w.put(&[VERSION, self.profile]);
        w.put(&self.stream_id);
        w.put(&self.sequence.to_be_bytes());
        let flags = if self.stream_len.is_some() { FLAG_FINAL_GROUP } else { 0 };
        w.put(&[self.group_data, self.group_parity, flags, 0]);
        w.put(&self.stream_len.unwrap_or(0).to_be_bytes());
        let crc = crc32c(w.written());
        w.put(&crc.to_be_bytes());

        codec()?.encode(raw, parity).map_err(|_| HeaderError::Invalid("internal length"))?;
        Ok(out)
    }

    /// Repair and parse a header read from a frame.
    ///
    /// `unreliable` lists byte positions the demodulator had low confidence
    /// in; they are treated as missing, which doubles how many the parity can
    /// repair. Positions outside the header are ignored.
    ///
    /// # Errors
    ///
    /// - [`HeaderError::Unreadable`] if the damage is beyond repair or the
    ///   bytes are not a header.
    /// - [`HeaderError::UnsupportedVersion`] for a header from another
    ///   format version.
    /// - [`HeaderError::Invalid`] for a well-formed header with impossible
    ///   field values.
    pub fn decode(encoded: &[u8; ENCODED_LEN], unreliable: &[usize]) -> Result<Self, HeaderError> {
        let mut word = *encoded;
        let mut seen = [false; ENCODED_LEN];
        let erasures: Vec<usize> = unreliable
            .iter()
            .copied()
            .filter(|&pos| seen.get_mut(pos).is_some_and(|s| !core::mem::replace(s, true)))
            .take(PARITY_LEN)
            .collect();
        codec()?.decode(&mut word, &erasures).map_err(|_| HeaderError::Unreadable)?;

        let mut r = Reader { buf: &word, at: 0 };
        let magic: [u8; 2] = r.take();
        let [version, profile] = r.take();
        let stream_id: [u8; 8] = r.take();
        let sequence = u32::from_be_bytes(r.take());
        let [group_data, group_parity, flags, reserved] = r.take();
        let stream_len = u64::from_be_bytes(r.take());
        let crc_covered = r.at;
        let crc = u32::from_be_bytes(r.take());

        // Checksum first: nothing else is trusted until it matches.
        if word.get(..crc_covered).map(crc32c) != Some(crc) || magic != MAGIC {
            return Err(HeaderError::Unreadable);
        }
        if version != VERSION {
            return Err(HeaderError::UnsupportedVersion(version));
        }
        if flags & !KNOWN_FLAGS != 0 || reserved != 0 {
            return Err(HeaderError::Invalid("unknown flag or reserved bits set"));
        }
        let final_group = flags & FLAG_FINAL_GROUP != 0;
        if !final_group && stream_len != 0 {
            return Err(HeaderError::Invalid("stream length outside the final group"));
        }

        let header = Self {
            profile,
            stream_id,
            sequence,
            group_data,
            group_parity,
            stream_len: final_group.then_some(stream_len),
        };
        header.validate()?;
        Ok(header)
    }
}

fn codec() -> Result<ReedSolomon, HeaderError> {
    ReedSolomon::new(PARITY_LEN).map_err(|_| HeaderError::Invalid("internal parity length"))
}

struct Writer<'a> {
    buf: &'a mut [u8],
    at: usize,
}

impl Writer<'_> {
    fn put(&mut self, bytes: &[u8]) {
        if let Some(dst) = self.buf.get_mut(self.at..self.at + bytes.len()) {
            dst.copy_from_slice(bytes);
        }
        self.at += bytes.len();
    }

    fn written(&self) -> &[u8] {
        self.buf.get(..self.at).unwrap_or(&[])
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let mut out = [0u8; N];
        if let Some(src) = self.buf.get(self.at..self.at + N) {
            out.copy_from_slice(src);
        }
        self.at += N;
        out
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn errors_describe_themselves() {
        assert!(HeaderError::Unreadable.to_string().contains("unreadable"));
        assert!(HeaderError::UnsupportedVersion(9).to_string().contains('9'));
        assert!(HeaderError::Invalid("the reason").to_string().contains("the reason"));
    }

    fn sample() -> Header {
        Header {
            profile: 3,
            stream_id: [1, 2, 3, 4, 5, 6, 7, 8],
            sequence: 0x0102_0304,
            group_data: 223,
            group_parity: 32,
            stream_len: None,
        }
    }

    #[test]
    fn layout_is_stable() {
        let bytes = sample().encode().unwrap();
        assert_eq!(&bytes[..4], b"PL\x01\x03");
        assert_eq!(&bytes[4..12], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&bytes[12..16], &[1, 2, 3, 4]);
        assert_eq!(&bytes[16..20], &[223, 32, 0, 0]);
        assert_eq!(&bytes[20..28], &[0; 8]);
        assert_eq!(u32::from_be_bytes(bytes[28..32].try_into().unwrap()), crc32c(&bytes[..28]));
    }

    #[test]
    fn round_trips() {
        for stream_len in [None, Some(0), Some(u64::MAX)] {
            let header = Header { stream_len, ..sample() };
            assert_eq!(Header::decode(&header.encode().unwrap(), &[]), Ok(header));
        }
    }

    #[test]
    fn group_arithmetic() {
        let h = Header { sequence: 255 * 3 + 230, ..sample() };
        assert_eq!(h.group_len(), 255);
        assert_eq!(h.group_index(), 3);
        assert_eq!(h.index_in_group(), 230);
    }

    #[test]
    fn repairs_sixteen_wrong_bytes() {
        let mut bytes = sample().encode().unwrap();
        for i in 0..PARITY_LEN / 2 {
            bytes[i * 4] ^= 0x5A;
        }
        assert_eq!(Header::decode(&bytes, &[]), Ok(sample()));
    }

    #[test]
    fn repairs_thirty_two_flagged_bytes() {
        let mut bytes = sample().encode().unwrap();
        let flagged: Vec<usize> = (0..PARITY_LEN).collect();
        for &i in &flagged {
            bytes[i] = 0xEE;
        }
        // Out-of-range and repeated hints are ignored rather than fatal.
        let mut hints = flagged.clone();
        hints.extend([0, 5, 64, usize::MAX]);
        assert_eq!(Header::decode(&bytes, &hints), Ok(sample()));
    }

    #[test]
    fn rejects_garbage_and_heavy_damage() {
        assert_eq!(Header::decode(&[0; ENCODED_LEN], &[]), Err(HeaderError::Unreadable));
        assert_eq!(Header::decode(&[0xFF; ENCODED_LEN], &[]), Err(HeaderError::Unreadable));
        let mut bytes = sample().encode().unwrap();
        for b in &mut bytes[..40] {
            *b = !*b;
        }
        assert_eq!(Header::decode(&bytes, &[]), Err(HeaderError::Unreadable));
    }

    /// Re-encode a tampered-but-self-consistent header, as an attacker could.
    fn forge(edit: impl FnOnce(&mut [u8])) -> [u8; ENCODED_LEN] {
        let mut bytes = sample().encode().unwrap();
        edit(&mut bytes[..28]);
        let crc = crc32c(&bytes[..28]);
        bytes[28..32].copy_from_slice(&crc.to_be_bytes());
        let (raw, parity) = bytes.split_at_mut(RAW_LEN);
        codec().unwrap().encode(raw, parity).unwrap();
        bytes
    }

    #[test]
    fn rejects_consistent_but_invalid_fields() {
        assert_eq!(
            Header::decode(&forge(|b| b[2] = 2), &[]),
            Err(HeaderError::UnsupportedVersion(2))
        );
        assert_eq!(Header::decode(&forge(|b| b[0] = b'X'), &[]), Err(HeaderError::Unreadable));
        let edits: [fn(&mut [u8]); 5] = [
            |b| b[16] = 0,    // no data frames
            |b| b[17] = 33,   // 223 + 33 > 255
            |b| b[18] = 0x80, // unknown flag
            |b| b[19] = 1,    // reserved byte
            |b| b[27] = 1,    // length without the final flag
        ];
        for edit in edits {
            assert!(matches!(Header::decode(&forge(edit), &[]), Err(HeaderError::Invalid(_))));
        }
    }

    #[test]
    fn encode_refuses_invalid_groups() {
        assert!(Header { group_data: 0, ..sample() }.encode().is_err());
        assert!(Header { group_data: 224, group_parity: 32, ..sample() }.encode().is_err());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod properties {
    use proptest::prelude::*;

    use super::*;

    fn header() -> impl Strategy<Value = Header> {
        (any::<u8>(), any::<[u8; 8]>(), any::<u32>(), 1u8..=255, any::<Option<u64>>())
            .prop_flat_map(|(profile, stream_id, sequence, group_data, stream_len)| {
                (0..=255 - group_data).prop_map(move |group_parity| Header {
                    profile,
                    stream_id,
                    sequence,
                    group_data,
                    group_parity,
                    stream_len,
                })
            })
    }

    proptest! {
        #[test]
        fn any_valid_header_round_trips(h in header()) {
            prop_assert_eq!(Header::decode(&h.encode().unwrap(), &[]), Ok(h));
        }

        #[test]
        fn survives_sixteen_arbitrary_byte_errors(
            h in header(),
            damage in prop::collection::btree_map(0usize..ENCODED_LEN, 1u8..=255, 0..=16),
        ) {
            let mut bytes = h.encode().unwrap();
            for (&pos, &flip) in &damage {
                if let Some(b) = bytes.get_mut(pos) { *b ^= flip; }
            }
            prop_assert_eq!(Header::decode(&bytes, &[]), Ok(h));
        }

        /// Whatever the bytes, decoding returns a value or an error; and any
        /// header it accepts is one that encodes back to a valid header.
        #[test]
        fn arbitrary_bytes_never_panic(
            bytes in any::<[u8; ENCODED_LEN]>(),
            hints in prop::collection::vec(0usize..80, 0..40),
        ) {
            if let Ok(h) = Header::decode(&bytes, &hints) {
                prop_assert!(h.encode().is_ok());
            }
        }
    }
}
