//! Speed budgets. They are generous (about a tenth of what a laptop does), so
//! they fail only when something became many times slower, and they run only
//! in release builds: `cargo test --release -p pellicula-codec --test budget -- --ignored`.

#![allow(clippy::unwrap_used, clippy::cast_precision_loss, clippy::as_conversions)]

use std::time::Instant;

use pellicula_codec::{EncodeParams, Layout, StreamDecoder, StreamEncoder};

/// Frames per second the encoder and the decoder must each manage, one thread.
const BUDGET_FPS: f64 = 15.0;

#[test]
#[ignore = "timing: run in release"]
fn drawing_and_reading_frames_stay_within_the_budget() {
    let layout = Layout::from_profile(4).unwrap();
    let params = EncodeParams { layout, group_data: 20, group_parity: 6, stream_id: [3; 8] };
    let data = vec![0xA5_u8; layout.payload_len() * 60];

    let start = Instant::now();
    let mut encoder = StreamEncoder::new(&data[..], params).unwrap();
    let mut frames = Vec::new();
    while let Some(frame) = encoder.next_frame().unwrap() {
        frames.push(frame);
    }
    let drawn = frames.len() as f64 / start.elapsed().as_secs_f64();

    let start = Instant::now();
    let mut decoder = StreamDecoder::new(Vec::new());
    for frame in &frames {
        decoder.push_frame(frame).unwrap();
    }
    let (out, _) = decoder.finish().unwrap();
    let read = frames.len() as f64 / start.elapsed().as_secs_f64();

    assert_eq!(out.len(), data.len());
    assert!(drawn >= BUDGET_FPS, "drawing: {drawn:.1} frames per second");
    assert!(read >= BUDGET_FPS, "reading: {read:.1} frames per second");
}
