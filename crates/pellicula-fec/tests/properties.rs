//! Randomised checks of the repair guarantee and of the failure behaviour.

#![allow(
    clippy::unwrap_used,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap
)]

use pellicula_fec::{Error, MAX_CODEWORD, ReedSolomon};
use proptest::prelude::*;

/// A code, a data block that fits it, and a damage pattern within its limits.
#[derive(Debug)]
struct Case {
    parity: usize,
    data: Vec<u8>,
    /// Distinct positions with a non-zero value to XOR in.
    errors: Vec<(usize, u8)>,
    /// Distinct positions, disjoint from `errors`, with junk to write.
    erasures: Vec<(usize, u8)>,
}

fn case(within_limit: bool) -> impl Strategy<Value = Case> {
    (1usize..=64)
        .prop_flat_map(|parity| (Just(parity), 1usize..=MAX_CODEWORD - parity))
        .prop_flat_map(move |(parity, data_len)| {
            let n = data_len + parity;
            let budget = if within_limit { parity } else { parity + 1 + parity / 2 };
            (
                Just(parity),
                prop::collection::vec(any::<u8>(), data_len),
                Just(n).prop_shuffle_positions(),
                0..=budget.min(n),
                any::<u64>(),
            )
        })
        .prop_map(move |(parity, data, order, damage, seed)| {
            // Split `damage` budget units between errors (cost 2) and erasures (cost 1).
            let mut rng = seed;
            let mut next = move || {
                rng = rng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                (rng >> 33) as usize
            };
            let errors_count = if damage == 0 { 0 } else { next() % (damage / 2 + 1) };
            let erasures_count = (damage - 2 * errors_count).min(order.len() - errors_count);
            let errors =
                order[..errors_count].iter().map(|&p| (p, (next() % 255 + 1) as u8)).collect();
            let erasures = order[errors_count..errors_count + erasures_count]
                .iter()
                .map(|&p| (p, next() as u8))
                .collect();
            Case { parity, data, errors, erasures }
        })
}

trait ShufflePositions {
    fn prop_shuffle_positions(self) -> BoxedStrategy<Vec<usize>>;
}

impl ShufflePositions for Just<usize> {
    fn prop_shuffle_positions(self) -> BoxedStrategy<Vec<usize>> {
        self.prop_flat_map(|n| Just((0..n).collect::<Vec<_>>()).prop_shuffle()).boxed()
    }
}

fn encode(rs: &ReedSolomon, data: &[u8]) -> Vec<u8> {
    let mut word = data.to_vec();
    word.resize(data.len() + rs.parity(), 0);
    let (d, p) = word.split_at_mut(data.len());
    rs.encode(d, p).unwrap();
    word
}

fn damage(word: &mut [u8], case: &Case) -> Vec<usize> {
    for &(pos, flip) in &case.errors {
        word[pos] ^= flip;
    }
    for &(pos, junk) in &case.erasures {
        word[pos] = junk;
    }
    case.erasures.iter().map(|&(pos, _)| pos).collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    /// Damage inside the guarantee `2 * errors + erasures <= parity` is always repaired.
    #[test]
    fn repairs_everything_within_the_limit(case in case(true)) {
        let rs = ReedSolomon::new(case.parity).unwrap();
        let clean = encode(&rs, &case.data);
        let mut word = clean.clone();
        let erased = damage(&mut word, &case);
        prop_assume!(2 * case.errors.len() + erased.len() <= case.parity);

        let repaired = rs.decode(&mut word, &erased).unwrap();
        prop_assert_eq!(&word, &clean);
        prop_assert!(repaired <= case.errors.len() + erased.len());
    }

    /// Beyond the guarantee the decoder either refuses and leaves the input
    /// untouched, or lands on some valid codeword. It never panics and never
    /// returns a word that fails its own check.
    #[test]
    fn never_returns_a_non_codeword(case in case(false)) {
        let rs = ReedSolomon::new(case.parity).unwrap();
        let mut word = encode(&rs, &case.data);
        let erased = damage(&mut word, &case);
        let before = word.clone();

        match rs.decode(&mut word, &erased) {
            Ok(_) => {
                let mut again = word.clone();
                prop_assert_eq!(rs.decode(&mut again, &[]), Ok(0));
                let (data, parity) = word.split_at(case.data.len());
                let mut expected = vec![0; case.parity];
                rs.encode(data, &mut expected).unwrap();
                prop_assert_eq!(parity, &expected[..]);
            }
            Err(Error::TooManyErrors) => prop_assert_eq!(&word, &before),
            Err(other) => prop_assert!(false, "unexpected error: {}", other),
        }
    }

    /// Arbitrary bytes with arbitrary erasure lists never panic.
    #[test]
    fn arbitrary_input_never_panics(
        parity in 1usize..=254,
        mut word in prop::collection::vec(any::<u8>(), 0..=300),
        erasures in prop::collection::vec(0usize..320, 0..40),
    ) {
        let rs = ReedSolomon::new(parity).unwrap();
        let _ = rs.decode(&mut word, &erasures);
    }
}
