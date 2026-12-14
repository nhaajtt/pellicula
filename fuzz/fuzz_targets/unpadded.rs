//! Arbitrary bytes read as the padded stream a video holds: no panic, no
//! unbounded memory.
#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    pellicula::fuzz_unpadded(data);
});
