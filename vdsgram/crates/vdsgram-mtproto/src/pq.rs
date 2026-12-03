//! Integer helpers for the key exchange: primality testing and the
//! factorization of `pq`.
//!
//! `pq` is at most 64 bits wide and is the product of two 32 bit primes, so
//! the factorization runs in native `u64` arithmetic (Pollard's rho with
//! Brent's cycle detection). The Diffie-Hellman prime is 2048 bits wide, so
//! its primality test runs on [`BigUint`] (Miller-Rabin).

use std::sync::OnceLock;

use vdsgram_crypto::{BigUint, Rng};

/// Greatest common divisor (Euclid).
pub fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

#[inline]
fn mul_mod(a: u64, b: u64, m: u64) -> u64 {
    ((a as u128 * b as u128) % m as u128) as u64
}

fn pow_mod_u64(mut base: u64, mut exp: u64, m: u64) -> u64 {
    let mut result = 1u64 % m;
    base %= m;
    while exp > 0 {
        if exp & 1 == 1 {
            result = mul_mod(result, base, m);
        }
        base = mul_mod(base, base, m);
        exp >>= 1;
    }
    result
}

/// The first twelve primes. As Miller-Rabin bases they make the test
/// deterministic for every `n < 2^64`.
const MR_BASES: [u64; 12] = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37];

/// Deterministic primality test for 64 bit integers.
pub fn is_prime_u64(n: u64) -> bool {
    if n < 2 {
        return false;
    }
    for &p in &MR_BASES {
        if n == p {
            return true;
        }
        if n % p == 0 {
            return false;
        }
    }
    let n_minus_one = n - 1;
    let mut d = n_minus_one;
    let mut s = 0u32;
    while d & 1 == 0 {
        d >>= 1;
        s += 1;
    }
    for &a in &MR_BASES {
        let mut x = pow_mod_u64(a, d, n);
        if x == 1 || x == n_minus_one {
            continue;
        }
        let mut passed = false;
        for _ in 1..s {
            x = mul_mod(x, x, n);
            if x == n_minus_one {
                passed = true;
                break;
            }
        }
        if !passed {
            return false;
        }
    }
    true
}

/// Pollard's rho with Brent's cycle detection. `n` must be odd and
/// composite; returns a non trivial divisor of `n`.
fn pollard_brent(n: u64, c: u64) -> Option<u64> {
    const BATCH: u64 = 128;
    // x^2 + c (mod n), computed without intermediate overflow.
    let f = |x: u64| ((mul_mod(x, x, n) as u128 + c as u128) % n as u128) as u64;

    let mut y = 2u64;
    let mut r = 1u64;
    let mut g = 1u64;
    let mut x = 2u64;
    let mut ys = 2u64;

    while g == 1 {
        x = y;
        for _ in 0..r {
            y = f(y);
        }
        let mut k = 0u64;
        while k < r && g == 1 {
            ys = y;
            let limit = BATCH.min(r - k);
            let mut q = 1u64;
            for _ in 0..limit {
                y = f(y);
                let diff = if x > y { x - y } else { y - x };
                q = mul_mod(q, diff, n);
            }
            g = gcd_u64(q, n);
            k += limit;
        }
        r *= 2;
        if r > (1 << 40) {
            return None;
        }
    }

    if g == n {
        // The batched product hid the factor: replay the last batch one
        // element at a time.
        loop {
            ys = f(ys);
            let diff = if x > ys { x - ys } else { ys - x };
            g = gcd_u64(diff, n);
            if g > 1 {
                break;
            }
        }
    }

    if g == n {
        None
    } else {
        Some(g)
    }
}

/// Splits `n` into two factors `(p, q)` with `p <= q` and `p * q == n`.
///
/// Returns `None` when `n` is prime (or smaller than 4): such a value cannot
/// be a valid `pq`.
pub fn factorize(n: u64) -> Option<(u64, u64)> {
    if n < 4 {
        return None;
    }
    if n % 2 == 0 {
        return Some((2, n / 2));
    }
    if is_prime_u64(n) {
        return None;
    }
    const SEEDS: [u64; 16] =
        [1, 2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47];
    for &c in &SEEDS {
        if let Some(f) = pollard_brent(n, c) {
            if f > 1 && f < n && n % f == 0 {
                let other = n / f;
                return Some(if f <= other { (f, other) } else { (other, f) });
            }
        }
    }
    None
}

fn small_primes() -> &'static [u64] {
    static PRIMES: OnceLock<Vec<u64>> = OnceLock::new();
    PRIMES.get_or_init(|| {
        const LIMIT: usize = 1024;
        let mut is_prime = [true; LIMIT];
        is_prime[0] = false;
        is_prime[1] = false;
        let mut i = 2;
        while i * i < LIMIT {
            if is_prime[i] {
                let mut j = i * i;
                while j < LIMIT {
                    is_prime[j] = false;
                    j += i;
                }
            }
            i += 1;
        }
        (2..LIMIT).filter(|&i| is_prime[i]).map(|i| i as u64).collect()
    })
}

/// Miller-Rabin primality test for arbitrarily large integers.
///
/// `rounds` random bases are tried after trial division by the primes below
/// 1024; a composite is accepted with probability at most `4^-rounds`.
pub fn is_probable_prime(n: &BigUint, rounds: usize, rng: &mut dyn Rng) -> bool {
    let one = BigUint::one();
    let two = BigUint::from_u64(2);
    if n < &two {
        return false;
    }
    if !n.bit(0) {
        return n == &two;
    }
    for &p in small_primes() {
        let p = BigUint::from_u64(p);
        if n == &p {
            return true;
        }
        if n.rem(&p).is_zero() {
            return false;
        }
    }

    let n_minus_one = n.sub(&one);
    let mut d = n_minus_one.clone();
    let mut s = 0u32;
    while !d.bit(0) {
        d = d.div_rem(&two).0;
        s += 1;
    }

    // Bases are drawn uniformly from [2, n - 2].
    let range = n.sub(&two);
    let mut bytes = [0u8; 256];
    for _ in 0..rounds {
        rng.fill_bytes(&mut bytes);
        let base = BigUint::from_bytes_be(&bytes).rem(&range).add(&two);
        let mut x = BigUint::mod_pow(&base, &d, n);
        if x == one || x == n_minus_one {
            continue;
        }
        let mut passed = false;
        for _ in 1..s {
            x = x.mul(&x).rem(n);
            if x == n_minus_one {
                passed = true;
                break;
            }
        }
        if !passed {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use vdsgram_crypto::ChaChaRng;

    #[test]
    fn gcd_is_correct() {
        assert_eq!(gcd_u64(1071, 462), 21);
        assert_eq!(gcd_u64(0, 5), 5);
        assert_eq!(gcd_u64(5, 0), 5);
        assert_eq!(gcd_u64(1_000_000_007, 998_244_353), 1);
    }

    #[test]
    fn small_primality() {
        for n in [0u64, 1, 4, 6, 9, 15, 21, 25, 49, 561, 1105, 1729, 2465, 2821, 6601, 41041, 3215_031_751] {
            assert!(!is_prime_u64(n), "{} is composite", n);
        }
        for n in [2u64, 3, 5, 7, 97, 65537, 2_147_483_647, 4_294_967_291, 6_700_417] {
            assert!(is_prime_u64(n), "{} is prime", n);
        }
        // 2^61 - 1 is prime, 2^61 - 3 is not.
        assert!(is_prime_u64((1 << 61) - 1));
        assert!(!is_prime_u64((1 << 61) - 3));
        assert!(is_prime_u64(u64::MAX - 58)); // largest prime below 2^64
        assert!(!is_prime_u64(u64::MAX));
    }

    #[test]
    fn factors_known_values() {
        assert_eq!(factorize(8051), Some((83, 97)));
        assert_eq!(factorize(4), Some((2, 2)));
        // 0x17ED48941A08F1FA = 2 * 3 * 5 * 57470467776064051: any non
        // trivial split is acceptable.
        let (a, b) = factorize(1_724_114_033_281_921_530).unwrap();
        assert!(a > 1 && a <= b && a * b == 1_724_114_033_281_921_530);
        assert_eq!(factorize(9_790_765_170_742_681_277), Some((2_767_054_501, 3_538_334_777)));
        assert_eq!(factorize(9_226_406_561_054_105_321), Some((2_315_877_527, 3_983_978_623)));
        assert_eq!(factorize(8_783_886_326_016_595_709), Some((2_735_576_959, 3_210_981_251)));
        assert_eq!(factorize(10_990_305_239_573_765_081), Some((2_795_684_029, 3_931_168_589)));
        assert_eq!(factorize(14_655_873_447_523_420_573), Some((3_486_879_167, 4_203_149_219)));
        assert_eq!(factorize(9_405_991_747_710_268_709), Some((3_028_875_383, 3_105_440_323)));
    }

    #[test]
    fn rejects_primes_and_degenerate_values() {
        assert_eq!(factorize(0), None);
        assert_eq!(factorize(1), None);
        assert_eq!(factorize(2), None);
        assert_eq!(factorize(3), None);
        assert_eq!(factorize(97), None);
        assert_eq!(factorize(4_294_967_291), None);
    }

    #[test]
    fn factors_random_semiprimes() {
        let mut rng = ChaChaRng::from_seed([7; 32]);
        for _ in 0..24 {
            let mut pick_prime = || loop {
                let candidate = (rng.next_u64() % (1 << 31)) + (1 << 31) | 1;
                if is_prime_u64(candidate) {
                    return candidate;
                }
            };
            let p = pick_prime();
            let mut q = pick_prime();
            while q == p {
                q = pick_prime();
            }
            let n = p * q;
            let (a, b) = factorize(n).expect("semiprime is factorizable");
            assert_eq!(a, p.min(q));
            assert_eq!(b, p.max(q));
            assert_eq!(a * b, n);
        }
    }

    #[test]
    fn big_primality_agrees_with_u64() {
        let mut rng = ChaChaRng::from_seed([3; 32]);
        for n in 0..200u64 {
            assert_eq!(
                is_probable_prime(&BigUint::from_u64(n), 12, &mut rng),
                is_prime_u64(n),
                "mismatch for {}",
                n
            );
        }
        for n in [561u64, 1729, 41041, 3215_031_751, 4_294_967_291, 6_700_417, u64::MAX] {
            assert_eq!(
                is_probable_prime(&BigUint::from_u64(n), 12, &mut rng),
                is_prime_u64(n),
                "mismatch for {}",
                n
            );
        }
    }

    #[test]
    fn big_primality_on_255_bit_numbers() {
        let mut rng = ChaChaRng::from_seed([9; 32]);
        // 2^255 - 19, the Curve25519 field prime.
        let p = BigUint::from_hex("7fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffed")
            .unwrap();
        assert!(is_probable_prime(&p, 8, &mut rng));
        // (2^127 - 1) * (2^61 - 1): a product of two primes.
        let composite = BigUint::from_hex("0fffffffffffffff7fffffffffffffffe000000000000001")
            .unwrap();
        assert!(!is_probable_prime(&composite, 8, &mut rng));
        // Small factors are caught before the expensive rounds: p + 1 is
        // even and p + 2 is divisible by 3.
        let even = p.add(&BigUint::one());
        assert!(!is_probable_prime(&even, 8, &mut rng));
        let multiple_of_three = p.add(&BigUint::from_u64(2));
        assert!(!is_probable_prime(&multiple_of_three, 8, &mut rng));
    }
}
