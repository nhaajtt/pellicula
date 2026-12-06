//! Any 64 bytes with any reliability hints: no panic, and whatever is
//! accepted must encode back to a header that decodes to the same value.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pellicula_format::Header;
use pellicula_format::header::ENCODED_LEN;

fuzz_target!(|data: &[u8]| {
    let Some((bytes, hints)) = data.split_first_chunk::<ENCODED_LEN>() else { return };
    let hints: Vec<usize> = hints.iter().map(|&h| usize::from(h)).collect();
    if let Ok(header) = Header::decode(bytes, &hints) {
        let again = header.encode().expect("an accepted header must be encodable");
        assert_eq!(Header::decode(&again, &[]), Ok(header));
    }
});
