//! Whole frames of arbitrary pixels pushed into the stream decoder: no panic,
//! no unbounded memory, and never a success that is not the stored data.
//!
//! The frames of the stored stream are drawn once per process, not on every
//! run, and an input drives at most `MAX_FRAMES` frames: drawing and reading
//! 1080p pictures is what costs time here, not the input.
#![no_main]

use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use pellicula_codec::{EncodeParams, FRAME_LEN, Layout, StreamDecoder, StreamEncoder};

/// Frames one input may push; each is read in full, so this bounds the time of a run.
const MAX_FRAMES: usize = 12;

struct Stream {
    stored: Vec<u8>,
    frames: Vec<Vec<u8>>,
}

fn streams() -> &'static [Stream] {
    static STREAMS: OnceLock<Vec<Stream>> = OnceLock::new();
    STREAMS.get_or_init(|| {
        Layout::CELLS
            .iter()
            .map(|&cell| {
                let layout = Layout::from_profile(cell).expect("listed profile");
                let params =
                    EncodeParams { layout, group_data: 3, group_parity: 2, stream_id: [7; 8] };
                let stored = vec![0x5A_u8; layout.payload_len() * 2];
                let mut encoder = StreamEncoder::new(&stored[..], params).expect("valid parameters");
                let mut frames = Vec::new();
                while let Some(frame) = encoder.next_frame().expect("encodes") {
                    frames.push(frame);
                }
                Stream { stored, frames }
            })
            .collect()
    })
}

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else { return };
    let streams = streams();
    let Stream { stored, frames } = &streams[usize::from(pick) % streams.len()];
    // The input says which bytes of which frames to overwrite, and which
    // frames to drop or repeat.
    let mut decoder = StreamDecoder::new(Vec::new());
    for (i, chunk) in rest.chunks(4).take(MAX_FRAMES).enumerate() {
        let frame = &frames[i % frames.len()];
        let pushed = if let [a, b, c, d] = *chunk {
            let mut frame = frame.clone();
            let at = (usize::from(a) << 16 | usize::from(b) << 8 | usize::from(c)) % FRAME_LEN;
            for p in frame.iter_mut().skip(at).take(usize::from(d) * 64) {
                *p = d;
            }
            decoder.push_frame(&frame)
        } else {
            decoder.push_frame(frame)
        };
        if pushed.is_err() {
            return;
        }
    }
    if let Ok((out, _)) = decoder.finish() {
        assert_eq!(&out, stored, "accepted bytes that were not stored");
    }
});
