//! Arbitrary body bytes and trust hints for each profile: no panic, hints
//! never change a body that reads without them, and an accepted payload
//! re-encodes to a body that decodes to itself.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pellicula_format::{Layout, frame};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, rest)) = data.split_first() else { return };
    let profile = Layout::CELLS[usize::from(pick) % Layout::CELLS.len()];
    let layout = Layout::from_profile(profile).expect("listed profile");
    // Repeat the input to the body length so that short inputs still reach the decoder.
    if rest.is_empty() {
        return;
    }
    let body: Vec<u8> = rest.iter().copied().cycle().take(layout.body_len()).collect();
    // Hints may rescue a body or not, but whatever is accepted is a real payload.
    let trust: Vec<u8> = rest.iter().rev().copied().cycle().take(layout.body_len()).collect();
    let blind = frame::decode_body(layout, &body);
    let hinted = frame::decode_body_with_trust(layout, &body, &trust);
    if let Ok(payload) = &blind {
        assert_eq!(hinted.as_ref(), Ok(payload), "hints must not change a readable body");
    }
    if let Ok(payload) = hinted {
        let clean = frame::encode_body(layout, &payload).expect("payload has the right length");
        assert_eq!(frame::decode_body(layout, &clean).as_deref(), Ok(&payload[..]));
    }
});
