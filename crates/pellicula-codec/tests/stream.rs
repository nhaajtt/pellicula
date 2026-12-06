//! End-to-end behaviour of the stream encoder and decoder on raw frames.

#![allow(clippy::unwrap_used, clippy::cast_possible_truncation, clippy::as_conversions)]

use pellicula_codec::{
    DecodeError, DecodeStats, EncodeParams, FRAME_LEN, Layout, StreamDecoder, StreamEncoder,
};

const DATA: usize = 4;
const PARITY: usize = 2;
const GROUP: usize = DATA + PARITY;

fn params(id: u8) -> EncodeParams {
    EncodeParams {
        layout: Layout::from_profile(16).unwrap(),
        group_data: DATA as u8,
        group_parity: PARITY as u8,
        stream_id: [id; 8],
    }
}

fn payload_len() -> usize {
    params(0).layout.payload_len()
}

fn bytes(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

fn encode(data: &[u8], id: u8) -> Vec<Vec<u8>> {
    let mut encoder = StreamEncoder::new(data, params(id)).unwrap();
    let mut frames = Vec::new();
    while let Some(frame) = encoder.next_frame().unwrap() {
        assert_eq!(frame.len(), FRAME_LEN);
        frames.push(frame);
    }
    frames
}

fn decode<'a>(
    frames: impl IntoIterator<Item = &'a Vec<u8>>,
) -> Result<(Vec<u8>, DecodeStats), DecodeError> {
    let mut decoder = StreamDecoder::new(Vec::new());
    for frame in frames {
        decoder.push_frame(frame)?;
    }
    decoder.finish()
}

#[test]
fn every_length_around_frame_and_group_boundaries_round_trips() {
    let p = payload_len();
    for len in [0, 1, p - 1, p, p + 1, DATA * p - 1, DATA * p, DATA * p + 1, 2 * DATA * p + 5] {
        let data = bytes(len, 7);
        let frames = encode(&data, 1);
        let groups = len.div_ceil(DATA * p).max(1);
        let last = len - (groups - 1) * DATA * p;
        let expected = (groups - 1) * GROUP + last.div_ceil(p).max(1) + PARITY;
        assert_eq!(frames.len(), expected, "frame count for {len} bytes");

        let (out, stats) = decode(&frames).unwrap();
        assert_eq!(out, data, "{len} bytes");
        assert_eq!(stats.bytes, len as u64);
        assert_eq!(stats.good_frames, expected as u64);
        assert_eq!((stats.bad_frames, stats.rebuilt_frames, stats.unreadable_headers), (0, 0, 0));
    }
}

#[test]
fn repeated_frames_count_once() {
    let data = bytes(3 * payload_len(), 3);
    let frames = encode(&data, 1);
    let held: Vec<&Vec<u8>> = frames.iter().flat_map(|f| [f, f, f]).collect();
    let (out, stats) = decode(held).unwrap();
    assert_eq!(out, data);
    assert_eq!(stats.video_frames, 3 * frames.len() as u64);
    assert_eq!(stats.good_frames, frames.len() as u64);
}

#[test]
fn any_two_frames_per_group_may_vanish() {
    let data = bytes(2 * DATA * payload_len() + 100, 11);
    let frames = encode(&data, 1);
    assert_eq!(frames.len(), 2 * GROUP + 1 + PARITY);
    // Group 0 loses two data frames, group 1 a data and a parity frame,
    // the short final group its only data frame and one parity frame.
    let dropped = [0, 3, GROUP + 1, GROUP + 5, 2 * GROUP, 2 * GROUP + 2];
    let kept = frames.iter().enumerate().filter(|(i, _)| !dropped.contains(i)).map(|(_, f)| f);
    let (out, stats) = decode(kept).unwrap();
    assert_eq!(out, data);
    assert_eq!(stats.rebuilt_frames, 4);
    assert_eq!(stats.worst_group_missing, 2);
}

#[test]
fn three_lost_frames_in_a_group_is_an_error_naming_the_group() {
    let frames = encode(&bytes(2 * DATA * payload_len() + 100, 5), 1);
    let dropped = [GROUP, GROUP + 1, GROUP + 4];
    let kept = frames.iter().enumerate().filter(|(i, _)| !dropped.contains(i)).map(|(_, f)| f);
    assert!(matches!(decode(kept), Err(DecodeError::GroupLost { group: 1, .. })));
}

#[test]
fn a_missing_whole_group_is_an_error() {
    let frames = encode(&bytes(2 * DATA * payload_len() + 100, 5), 1);
    let kept = frames.iter().enumerate().filter(|(i, _)| !(GROUP..2 * GROUP).contains(i));
    assert!(matches!(decode(kept.map(|(_, f)| f)), Err(DecodeError::GroupLost { group: 1, .. })));
}

#[test]
fn a_video_cut_short_is_an_error() {
    let frames = encode(&bytes(2 * DATA * payload_len() + 100, 5), 1);
    assert!(matches!(decode(&frames[..2 * GROUP]), Err(DecodeError::Truncated)));
    assert!(matches!(decode(&frames[..GROUP + 2]), Err(DecodeError::Truncated)));
}

#[test]
fn pictures_without_data_are_reported() {
    assert!(matches!(decode([]), Err(DecodeError::NoStream)));
    let blank = vec![16u8; FRAME_LEN];
    assert!(matches!(decode([&blank, &blank]), Err(DecodeError::NoStream)));
    let mut decoder = StreamDecoder::new(Vec::new());
    assert!(matches!(decoder.push_frame(&[0; 100]), Err(DecodeError::WrongFrameSize)));
}

#[test]
fn frames_of_another_stream_are_ignored() {
    let data = bytes(DATA * payload_len() + 9, 21);
    let ours = encode(&data, 1);
    let theirs = encode(&bytes(DATA * payload_len() + 9, 22), 2);
    let mixed: Vec<&Vec<u8>> = ours.iter().zip(&theirs).flat_map(|(a, b)| [a, b]).collect();
    let (out, stats) = decode(mixed).unwrap();
    assert_eq!(out, data);
    assert_eq!(stats.foreign_frames, theirs.len() as u64);
}

#[test]
fn frames_after_the_end_are_ignored() {
    let data = bytes(100, 1);
    let mut frames = encode(&data, 1);
    frames.extend(encode(&bytes(100, 2), 1)); // same id, a second stream appended
    assert_eq!(decode(&frames).unwrap().0, data);
}

#[test]
fn heavy_pixel_noise_is_tolerated() {
    let data = bytes(2 * payload_len(), 9);
    let mut noise = bytes(FRAME_LEN, 99);
    let frames: Vec<Vec<u8>> = encode(&data, 1)
        .into_iter()
        .map(|frame| {
            noise.rotate_left(7919);
            // Up to +-64 on every pixel, against a 208-level swing.
            frame
                .iter()
                .zip(&noise)
                .map(|(&p, &n)| p.saturating_add(n / 2).saturating_sub(64))
                .collect()
        })
        .collect();
    let (out, stats) = decode(&frames).unwrap();
    assert_eq!(out, data);
    assert_eq!(stats.bad_frames, 0);
}

#[test]
fn a_destroyed_frame_body_is_rebuilt_from_parity() {
    let data = bytes(DATA * payload_len(), 13);
    let mut frames = encode(&data, 1);
    // Keep the header bands, grey out everything between them.
    let band = 24 * 1920;
    frames[1][band..FRAME_LEN - band].fill(128);
    let (out, stats) = decode(&frames).unwrap();
    assert_eq!(out, data);
    assert_eq!((stats.bad_frames, stats.rebuilt_frames), (1, 1));
}
