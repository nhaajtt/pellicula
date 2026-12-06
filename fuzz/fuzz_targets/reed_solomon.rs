//! Arbitrary codewords, parity counts and erasure lists: no panic, and a
//! reported success is always a valid codeword.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pellicula_fec::ReedSolomon;

fuzz_target!(|data: &[u8]| {
    let [parity, erasure_count, rest @ ..] = data else { return };
    let Ok(rs) = ReedSolomon::new(usize::from(*parity)) else { return };
    let split = usize::from(*erasure_count).min(rest.len());
    let (erasures, word) = rest.split_at(split);
    let erasures: Vec<usize> = erasures.iter().map(|&e| usize::from(e)).collect();
    let mut word = word.to_vec();
    if rs.decode(&mut word, &erasures).is_ok() {
        assert_eq!(rs.decode(&mut word, &[]), Ok(0), "a repaired word must be clean");
    }
});
