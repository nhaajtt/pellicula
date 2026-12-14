//! Whole frames of arbitrary pixels pushed into the stream decoder: no panic,
//! no unbounded memory, and never a success that is not the stored data.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pellicula_codec::{EncodeParams, FRAME_LEN, Layout, StreamDecoder, StreamEncoder};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else { return };
    let layout = Layout::from_profile(Layout::CELLS[usize::from(pick) % Layout::CELLS.len()])
        .expect("listed profile");
    let params = EncodeParams { layout, group_data: 3, group_parity: 2, stream_id: [7; 8] };
    let stored = vec![0x5A_u8; layout.payload_len() * 2];
    let mut encoder = StreamEncoder::new(&stored[..], params).expect("valid parameters");
    let mut frames = Vec::new();
    while let Some(frame) = encoder.next_frame().expect("encodes") {
        frames.push(frame);
    }
    // The input says which bytes of which frames to overwrite, and which
    // frames to drop or repeat.
    let mut decoder = StreamDecoder::new(Vec::new());
    for (i, chunk) in rest.chunks(4).enumerate() {
        let mut frame = frames[i % frames.len()].clone();
        if let [a, b, c, d] = *chunk {
            let at = (usize::from(a) << 16 | usize::from(b) << 8 | usize::from(c)) % FRAME_LEN;
            for p in frame.iter_mut().skip(at).take(usize::from(d) * 64) {
                *p = d;
            }
        }
        if decoder.push_frame(&frame).is_err() {
            return;
        }
    }
    if let Ok((out, _)) = decoder.finish() {
        assert_eq!(out, stored, "accepted bytes that were not stored");
    }
});
