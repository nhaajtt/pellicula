//! Arithmetic in GF(2^8) with the primitive polynomial `x^8 + x^4 + x^3 + x^2 + 1`.
//!
//! Elements are bytes. Addition is XOR. Multiplication goes through
//! logarithm tables built at compile time, with `2` as the generator.

/// The reducing polynomial, without its `x^8` term.
const POLY: u8 = 0x1D;

/// Number of non-zero elements, which is also the order of the generator.
pub(crate) const ORDER: usize = 255;

struct Tables {
    /// `exp[i] = 2^i`, doubled in length so that sums of two logs need no reduction.
    exp: [u8; 2 * ORDER],
    /// `log[x]` for `x != 0`; `log[0]` is unused.
    log: [u8; 256],
}

const TABLES: Tables = build_tables();

const fn build_tables() -> Tables {
    let mut exp = [0u8; 2 * ORDER];
    let mut log = [0u8; 256];
    let mut x: u8 = 1;
    let mut i = 0;
    while i < ORDER {
        exp[i] = x;
        exp[i + ORDER] = x;
        #[allow(clippy::cast_possible_truncation, clippy::as_conversions)] // i < 255
        {
            log[x as usize] = i as u8;
        }
        let carry = x & 0x80 != 0;
        x <<= 1;
        if carry {
            x ^= POLY;
        }
        i += 1;
    }
    Tables { exp, log }
}

/// `2^power`, for any `power`.
#[inline]
pub(crate) fn exp(power: usize) -> u8 {
    TABLES.exp[power % ORDER]
}

/// Product of two elements.
#[inline]
pub(crate) fn mul(a: u8, b: u8) -> u8 {
    if a == 0 || b == 0 {
        return 0;
    }
    let sum = usize::from(TABLES.log[usize::from(a)]) + usize::from(TABLES.log[usize::from(b)]);
    TABLES.exp[sum]
}

/// Quotient `a / b`. Returns `None` when `b` is zero.
#[inline]
pub(crate) fn div(a: u8, b: u8) -> Option<u8> {
    if b == 0 {
        return None;
    }
    if a == 0 {
        return Some(0);
    }
    let diff =
        usize::from(TABLES.log[usize::from(a)]) + ORDER - usize::from(TABLES.log[usize::from(b)]);
    Some(TABLES.exp[diff])
}

/// Value of a polynomial at `x`. Coefficients are lowest degree first.
#[inline]
pub(crate) fn poly_eval(poly: &[u8], x: u8) -> u8 {
    poly.iter().rev().fold(0, |acc, &coef| mul(acc, x) ^ coef)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generator_has_full_order() {
        let mut seen = [false; 256];
        for i in 0..ORDER {
            let v = usize::from(exp(i));
            assert_ne!(v, 0);
            assert!(!seen[v], "2^{i} repeats an earlier power");
            seen[v] = true;
        }
        assert_eq!(exp(ORDER), 1);
    }

    #[test]
    fn mul_matches_carryless_reference() {
        fn slow(mut a: u8, mut b: u8) -> u8 {
            let mut r = 0;
            while b != 0 {
                if b & 1 != 0 {
                    r ^= a;
                }
                let carry = a & 0x80 != 0;
                a <<= 1;
                if carry {
                    a ^= POLY;
                }
                b >>= 1;
            }
            r
        }
        for a in 0..=255u8 {
            for b in 0..=255u8 {
                assert_eq!(mul(a, b), slow(a, b), "{a} * {b}");
            }
        }
    }

    #[test]
    fn div_inverts_mul() {
        for a in 0..=255u8 {
            assert_eq!(div(a, 0), None);
            for b in 1..=255u8 {
                assert_eq!(div(mul(a, b), b), Some(a));
            }
        }
    }

    #[test]
    fn poly_eval_is_lowest_degree_first() {
        // 3 + 2x + x^2 at x = 2: 3 ^ 4 ^ 4 = 3
        assert_eq!(poly_eval(&[3, 2, 1], 2), 3);
        assert_eq!(poly_eval(&[], 7), 0);
    }
}
