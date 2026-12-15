//! The header of a format 2 frame (FORMAT-2.md, chapter 3).
//!
//! Same envelope as [`crate::header`]: magic, version, a CRC-32C of bytes 0 to
//! 27 and 32 Reed-Solomon parity bytes. Only the fields between differ.

use core::fmt;

use pellicula_fec::ReedSolomon;

use crate::crc::crc32c;
use crate::header::{ENCODED_LEN, MAGIC, PARITY_LEN, RAW_LEN};

/// Version byte of this format.
pub const VERSION: u8 = 2;
/// Longest stream length a header can carry: 40 bits.
pub const MAX_STREAM_LEN: u64 = (1 << 40) - 1;

const FLAG_FINAL: u8 = 0b0000_0001;
const KIND_MASK: u8 = 0b0000_0110;
const KIND_SHIFT: u8 = 1;
const RESERVED_LOW: u8 = 0b0000_1000;

/// What a frame carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A data or parity frame of the stream.
    Body,
    /// A frame of the plain-text description in the leader.
    Leader,
    /// A frame of the header copy at the end.
    HeaderCopy,
}

/// Why a header was not accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Header2Error {
    /// Too damaged to repair, or not a header: the envelope is wrong.
    Unreadable,
    /// A valid envelope of another version.
    UnsupportedVersion(u8),
    /// A version 2 frame whose meaning is not known (unknown `kind` or low flag
    /// bit): the whole stream is refused.
    Refused,
    /// The fields contradict the format rules: the frame is not used.
    Invalid(&'static str),
}

impl fmt::Display for Header2Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable => f.write_str("frame header is unreadable"),
            Self::UnsupportedVersion(v) => write!(f, "frame header has version {v}"),
            Self::Refused => f.write_str("frame header uses a feature this program does not know"),
            Self::Invalid(why) => write!(f, "frame header is invalid: {why}"),
        }
    }
}

impl core::error::Error for Header2Error {}

/// Decoded contents of a format 2 header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Header2 {
    /// Body cell edge in pixels: 4, 8 or 16.
    pub profile: u8,
    /// Random identifier of the stream; zero in the leader.
    pub stream_id: [u8; 8],
    /// Number of this body frame in video order, from 0.
    pub sequence: u32,
    /// Data frames of a full group.
    pub k: u8,
    /// Parity frames per group.
    pub m: u8,
    /// Groups per superblock.
    pub depth: u8,
    /// What the frame carries.
    pub kind: Kind,
    /// Video frames each frame is shown for.
    pub hold: u8,
    /// Volume number from 0.
    pub volume: u16,
    /// Length of the age file; present when FINAL is set.
    pub stream_len: Option<u64>,
}

impl Header2 {
    fn validate(&self) -> Result<(), Header2Error> {
        if !(1..=254).contains(&self.k) || !(1..=254).contains(&self.m) {
            return Err(Header2Error::Invalid("k and m must be 1 to 254"));
        }
        if u16::from(self.k) + u16::from(self.m) > 255 {
            return Err(Header2Error::Invalid("group is larger than 255 frames"));
        }
        if !matches!(self.depth, 1 | 7 | 11 | 13) {
            return Err(Header2Error::Invalid("depth must be 1, 7, 11 or 13"));
        }
        if !(1..=30).contains(&self.hold) {
            return Err(Header2Error::Invalid("hold must be 1 to 30"));
        }
        if self.stream_len.is_some_and(|l| l > MAX_STREAM_LEN) {
            return Err(Header2Error::Invalid("stream length does not fit 40 bits"));
        }
        if self.kind != Kind::Body && self.stream_len.is_none() {
            return Err(Header2Error::Invalid("this kind of frame is always final"));
        }
        Ok(())
    }

    /// Serialise with checksum and parity.
    ///
    /// # Errors
    ///
    /// [`Header2Error::Invalid`] if the fields break the format rules.
    pub fn encode(&self) -> Result<[u8; ENCODED_LEN], Header2Error> {
        self.validate()?;
        let kind = match self.kind {
            Kind::Body => 0u8,
            Kind::Leader => 1,
            Kind::HeaderCopy => 2,
        };
        let flags = (u8::from(self.stream_len.is_some()) * FLAG_FINAL) | (kind << KIND_SHIFT);
        let mut raw = [0u8; RAW_LEN];
        let mut at = 0;
        let mut put = |bytes: &[u8]| {
            if let Some(dst) = raw.get_mut(at..at + bytes.len()) {
                dst.copy_from_slice(bytes);
            }
            at += bytes.len();
        };
        put(&MAGIC);
        put(&[VERSION, self.profile]);
        put(&self.stream_id);
        put(&self.sequence.to_be_bytes());
        put(&[self.k, self.m, self.depth, flags, self.hold]);
        put(&self.volume.to_be_bytes());
        let len = self.stream_len.unwrap_or(0).to_be_bytes();
        put(len.get(3..).unwrap_or(&[]));
        let crc = crc32c(raw.get(..28).unwrap_or(&[]));
        raw[28..].copy_from_slice(&crc.to_be_bytes());
        let mut out = [0u8; ENCODED_LEN];
        out[..RAW_LEN].copy_from_slice(&raw);
        let (head, parity) = out.split_at_mut(RAW_LEN);
        codec()?.encode(head, parity).map_err(|_| Header2Error::Invalid("internal length"))?;
        Ok(out)
    }

    /// Repair and parse a header. `unreliable` lists byte positions to treat as
    /// erased.
    ///
    /// # Errors
    ///
    /// See [`Header2Error`]. A valid envelope of version 1 is reported as
    /// `UnsupportedVersion(1)`; the caller reads it with [`crate::Header`].
    pub fn decode(encoded: &[u8; ENCODED_LEN], unreliable: &[usize]) -> Result<Self, Header2Error> {
        let word = repair(encoded, unreliable)?;
        let f = &word;
        if f[2] != VERSION {
            return Err(Header2Error::UnsupportedVersion(f[2]));
        }
        let flags = f[19];
        let kind = match (flags & KIND_MASK) >> KIND_SHIFT {
            0 => Kind::Body,
            1 => Kind::Leader,
            2 => Kind::HeaderCopy,
            _ => return Err(Header2Error::Refused),
        };
        if flags & RESERVED_LOW != 0 {
            return Err(Header2Error::Refused);
        }
        let final_set = flags & FLAG_FINAL != 0;
        let len = u64::from_be_bytes([0, 0, 0, f[23], f[24], f[25], f[26], f[27]]);
        if !final_set && len != 0 {
            return Err(Header2Error::Invalid("stream length without the final flag"));
        }
        let header = Self {
            profile: f[3],
            stream_id: [f[4], f[5], f[6], f[7], f[8], f[9], f[10], f[11]],
            sequence: u32::from_be_bytes([f[12], f[13], f[14], f[15]]),
            k: f[16],
            m: f[17],
            depth: f[18],
            kind,
            hold: f[20],
            volume: u16::from_be_bytes([f[21], f[22]]),
            stream_len: final_set.then_some(len),
        };
        header.validate()?;
        Ok(header)
    }
}

/// Repair a header and check magic and checksum, whatever the version.
fn repair(
    encoded: &[u8; ENCODED_LEN],
    unreliable: &[usize],
) -> Result<[u8; ENCODED_LEN], Header2Error> {
    let mut word = *encoded;
    let mut seen = [false; ENCODED_LEN];
    let erasures: Vec<usize> = unreliable
        .iter()
        .copied()
        .filter(|&pos| seen.get_mut(pos).is_some_and(|s| !core::mem::replace(s, true)))
        .take(PARITY_LEN)
        .collect();
    codec()?.decode(&mut word, &erasures).map_err(|_| Header2Error::Unreadable)?;
    let crc = u32::from_be_bytes([word[28], word[29], word[30], word[31]]);
    if crc32c(&word[..28]) != crc || word[..2] != MAGIC {
        return Err(Header2Error::Unreadable);
    }
    Ok(word)
}

impl Header2 {
    /// The version byte of a header whose envelope (magic, checksum,
    /// parity) is intact, and the repaired bytes. Says nothing about the
    /// fields, which only the version knows.
    ///
    /// # Errors
    ///
    /// [`Header2Error::Unreadable`] if the envelope is damaged or wrong.
    pub fn envelope(encoded: &[u8; ENCODED_LEN]) -> Result<(u8, [u8; ENCODED_LEN]), Header2Error> {
        let word = repair(encoded, &[])?;
        Ok((word[2], word))
    }
}

fn codec() -> Result<ReedSolomon, Header2Error> {
    ReedSolomon::new(PARITY_LEN).map_err(|_| Header2Error::Invalid("internal parity length"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn vector() -> Header2 {
        Header2 {
            profile: 8,
            stream_id: [1, 2, 3, 4, 5, 6, 7, 8],
            sequence: 300,
            k: 223,
            m: 32,
            depth: 7,
            kind: Kind::Body,
            hold: 1,
            volume: 0,
            stream_len: Some(123_456_789),
        }
    }

    fn hex(bytes: &[u8]) -> String {
        use std::fmt::Write as _;
        bytes.iter().fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
    }

    #[test]
    fn matches_vector_1_of_the_specification() {
        let enc = vector().encode().unwrap();
        assert_eq!(
            hex(&enc[..28]),
            "504c02080102030405060708 0000012cdf200701010000 00075bcd15".replace(' ', "")
        );
        assert_eq!(hex(&enc[28..32]), "f0df1cd0");
        assert_eq!(
            hex(&enc[32..]),
            "206bef96ffc67245e010c07872ec5b5ed6253901e54476ee51c8ecc723698cc5"
        );
        assert_eq!(Header2::decode(&enc, &[]).unwrap(), vector());
    }

    #[test]
    fn repairs_damage_and_refuses_unknown_meanings() {
        let enc = vector().encode().unwrap();
        let mut hurt = enc;
        for i in (0..16).map(|i| i * 4) {
            hurt[i] ^= 0xff;
        }
        assert_eq!(Header2::decode(&hurt, &[]).unwrap(), vector());
        // an unknown kind (3) or the reserved low bit refuse the stream; the high half is ignored
        for (flags, want) in [
            (0x07u8, Err(Header2Error::Refused)),
            (0x09, Err(Header2Error::Refused)),
            (0xf1, Ok(())),
        ] {
            let got = with_flags(flags);
            assert_eq!(got.map(|_| ()), want, "flags {flags:02x}");
        }
        // another version with a valid envelope is reported, not guessed at
        let mut other = enc;
        other[2] = 9;
        let crc = crc32c(&other[..28]);
        other[28..32].copy_from_slice(&crc.to_be_bytes());
        let mut parity = [0u8; 32];
        codec().unwrap().encode(&other[..32], &mut parity).unwrap();
        other[32..].copy_from_slice(&parity);
        assert_eq!(Header2::decode(&other, &[]), Err(Header2Error::UnsupportedVersion(9)));
    }

    fn with_flags(flags: u8) -> Result<Header2, Header2Error> {
        let mut raw = vector().encode().unwrap();
        raw[19] = flags;
        let crc = crc32c(&raw[..28]);
        raw[28..32].copy_from_slice(&crc.to_be_bytes());
        let mut parity = [0u8; 32];
        codec().unwrap().encode(&raw[..32], &mut parity).unwrap();
        raw[32..].copy_from_slice(&parity);
        Header2::decode(&raw, &[])
    }

    #[test]
    fn refuses_impossible_fields() {
        for bad in [
            Header2 { k: 0, ..vector() },
            Header2 { m: 0, ..vector() },
            Header2 { k: 255, m: 1, ..vector() },
            Header2 { k: 223, m: 33, ..vector() },
            Header2 { depth: 0, ..vector() },
            Header2 { depth: 2, ..vector() },
            Header2 { depth: 8, ..vector() },
            Header2 { depth: 17, ..vector() },
            Header2 { hold: 0, ..vector() },
            Header2 { hold: 31, ..vector() },
            Header2 { stream_len: Some(1 << 40), ..vector() },
            Header2 { kind: Kind::HeaderCopy, stream_len: None, ..vector() },
        ] {
            assert!(matches!(bad.encode(), Err(Header2Error::Invalid(_))), "{bad:?}");
        }
    }

    #[test]
    fn a_version_1_header_is_not_a_version_2_header() {
        let v1 = crate::Header {
            profile: 8,
            stream_id: [0; 8],
            sequence: 0,
            group_data: 223,
            group_parity: 32,
            stream_len: None,
        }
        .encode()
        .unwrap();
        assert_eq!(Header2::decode(&v1, &[]), Err(Header2Error::UnsupportedVersion(1)));
    }
}
