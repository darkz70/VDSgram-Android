//! Diffie-Hellman helpers of the key exchange.
//!
//! The server chooses the 2048 bit safe prime `p` and the generator `g`; the
//! client checks both before spending any exponentiation on them, exactly the
//! way the reference client does:
//!
//! * `g` is in `2..=7` and `p` has exactly 2048 bits;
//! * `p` is the well known good prime, or `p mod 4g` has the right residue
//!   and both `p` and `(p - 1) / 2` are prime;
//! * `g_a` is at most 256 bytes, at least 1984 bits, smaller than `p`, and
//!   `p - g_a` is at least 1984 bits.
//!
//! The last two conditions keep both `g_a` and `p - g_a` far from the small
//! values that would leak bits of the shared secret.

use vdsgram_crypto::{sha1, sha1_parts, BigUint, Rng};

use crate::pq::is_probable_prime;

/// Length of an auth key in bytes.
pub const AUTH_KEY_LEN: usize = 256;
/// Miller-Rabin rounds used for the server's prime and for `(p - 1) / 2`.
pub const PRIME_ROUNDS: usize = 64;

/// The prime Telegram's servers normally send. It is accepted without a
/// primality test, which keeps the common handshake fast.
pub const GOOD_PRIME_HEX: &str = concat!(
    "c71caeb9c6b1c9048e6c522f70f13f73980d40238e3e21c14934d037563d930f",
    "48198a0aa7c14058229493d22530f4dbfa336f6e0ac925139543aed44cce7c37",
    "20fd51f69458705ac68cd4fe6b6b13abdc9746512969328454f18faf8c595f64",
    "2477fe96bb2a941d5bcd1d4ac8cc49880708fa9b378e3c4f3a9060bee67cf9a4",
    "a4a695811051907e162753b56b0f6b410dba74d8a84b2a14b3144e0ef1284754",
    "fd17ed950d5965b4b9dd46582db1178d169c6bc465b0d6ff9ca3928fef5b9ae4",
    "e418fc15e83ebea0f87fa9ff5eed70050ded2849f47bf959d956850ce929851f",
    "0d8115f635b105ee2e4e15d04b2454bf6f4fadf034b10403119cd8e3b92fcc5b",
);

/// Derives the temporary AES-256 key and IV that protect the DH messages.
///
/// This is the derivation of the official client (and of TDLib):
///
/// ```text
/// key = SHA1(new_nonce + server_nonce) || SHA1(server_nonce + new_nonce)[0..12]
/// iv  = SHA1(server_nonce + new_nonce)[12..20] || SHA1(new_nonce + new_nonce)
///       || new_nonce[0..4]
/// ```
pub fn temp_aes_key_iv(new_nonce: &[u8; 32], server_nonce: &[u8; 16]) -> ([u8; 32], [u8; 32]) {
    let nn_sn = sha1_parts(&[new_nonce, server_nonce]);
    let sn_nn = sha1_parts(&[server_nonce, new_nonce]);
    let nn_nn = sha1_parts(&[new_nonce, new_nonce]);

    let mut key = [0u8; 32];
    key[..20].copy_from_slice(&nn_sn);
    key[20..].copy_from_slice(&sn_nn[..12]);

    let mut iv = [0u8; 32];
    iv[..8].copy_from_slice(&sn_nn[12..]);
    iv[8..28].copy_from_slice(&nn_nn);
    iv[28..].copy_from_slice(&new_nonce[..4]);

    (key, iv)
}

fn low_u64(value: &BigUint) -> u64 {
    let bytes = value.to_bytes_be_minimal();
    let n = bytes.len().min(8);
    let mut out = [0u8; 8];
    out[8 - n..].copy_from_slice(&bytes[bytes.len() - n..]);
    u64::from_be_bytes(out)
}

fn good_prime() -> BigUint {
    BigUint::from_hex(GOOD_PRIME_HEX).expect("built-in good prime is valid")
}

/// Checks the server's prime and generator.
pub fn is_good_prime(p: &BigUint, g: u32, rng: &mut dyn Rng) -> bool {
    if !(2..=7).contains(&g) || p.bits() != 2048 {
        return false;
    }
    if *p == good_prime() {
        return true;
    }

    let x = low_u64(&p.rem(&BigUint::from_u64(4 * g as u64)));
    let residue_ok = match g {
        2 => x == 7,
        3 => x % 3 == 2,
        5 => x % 5 == 1 || x % 5 == 4,
        6 => x == 19 || x == 23,
        7 => x % 7 == 3 || x % 7 == 5 || x % 7 == 6,
        // g == 4 has no residue requirement in the reference client.
        _ => true,
    };
    if !residue_ok {
        return false;
    }

    if !is_probable_prime(p, PRIME_ROUNDS, rng) {
        return false;
    }
    let two = BigUint::from_u64(2);
    let q = p.sub(&BigUint::one()).div_rem(&two).0;
    is_probable_prime(&q, PRIME_ROUNDS, rng)
}

/// Checks the server's `g_a` against the prime `p`.
pub fn is_good_ga_gb(g_a: &BigUint, p: &BigUint) -> bool {
    const MIN_BITS: usize = 2048 - 64;
    if g_a.to_bytes_be_minimal().len() > AUTH_KEY_LEN || g_a.bits() < MIN_BITS || p <= g_a {
        return false;
    }
    match p.checked_sub(g_a) {
        Some(diff) => diff.bits() >= MIN_BITS,
        None => false,
    }
}

/// A fresh 2048 bit secret exponent.
pub fn random_exponent(rng: &mut dyn Rng) -> BigUint {
    let mut bytes = [0u8; AUTH_KEY_LEN];
    rng.fill_bytes(&mut bytes);
    BigUint::from_bytes_be(&bytes)
}

/// `base^exp mod modulus` for a small base.
pub fn pow_mod(base: u32, exp: &BigUint, modulus: &BigUint) -> BigUint {
    BigUint::mod_pow(&BigUint::from_u64(base as u64), exp, modulus)
}

/// The shared secret `g_a^b mod p`, left padded to 256 bytes.
pub fn compute_auth_key(g_a: &BigUint, b: &BigUint, p: &BigUint) -> [u8; AUTH_KEY_LEN] {
    let bytes = BigUint::mod_pow(g_a, b, p).to_bytes_be(AUTH_KEY_LEN);
    let mut key = [0u8; AUTH_KEY_LEN];
    key.copy_from_slice(&bytes);
    key
}

/// The identifier of an auth key: `SHA1(auth_key)[12..20]` as a little
/// endian 64 bit integer.
pub fn auth_key_id(auth_key: &[u8]) -> i64 {
    let digest = sha1(auth_key);
    let mut tail = [0u8; 8];
    tail.copy_from_slice(&digest[12..20]);
    i64::from_le_bytes(tail)
}

/// `SHA1(new_nonce || number || SHA1(auth_key)[0..8])[4..20]`, the value the
/// server sends in `dh_gen_ok` (1), `dh_gen_retry` (2) and `dh_gen_fail` (3).
pub fn new_nonce_hash(new_nonce: &[u8; 32], auth_key: &[u8], number: u8) -> [u8; 16] {
    let aux = sha1(auth_key);
    let digest = sha1_parts(&[new_nonce, &[number], &aux[..8]]);
    let mut out = [0u8; 16];
    out.copy_from_slice(&digest[4..20]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An RNG that must never be asked for bytes: proves that a check
    /// returned before the (expensive) primality test.
    struct PanicRng;

    impl Rng for PanicRng {
        fn fill_bytes(&mut self, _out: &mut [u8]) {
            panic!("the primality test must not run for this input");
        }
    }

    fn unhex<const N: usize>(s: &str) -> [u8; N] {
        let mut out = [0u8; N];
        for i in 0..N {
            out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap();
        }
        out
    }

    fn test_auth_key() -> [u8; 256] {
        unhex("030a11181f262d343b424950575e656c737a81888f969da4abb2b9c0c7ced5dce3eaf1f8ff060d141b222930373e454c535a61686f767d848b9299a0a7aeb5bcc3cad1d8dfe6edf4fb020910171e252c333a41484f565d646b727980878e959ca3aab1b8bfc6cdd4dbe2e9f0f7fe050c131a21282f363d444b525960676e757c838a91989fa6adb4bbc2c9d0d7dee5ecf3fa01080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3dae1e8eff6fd040b121920272e353c434a51585f666d747b828990979ea5acb3bac1c8cfd6dde4ebf2f900070e151c232a31383f464d545b626970777e858c939aa1a8afb6bdc4cbd2d9e0e7eef5fc")
    }

    #[test]
    fn temp_key_iv_matches_reference_vector() {
        let new_nonce: [u8; 32] = unhex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        let server_nonce: [u8; 16] = unhex("6465666768696a6b6c6d6e6f70717273");
        let (key, iv) = temp_aes_key_iv(&new_nonce, &server_nonce);
        assert_eq!(key, unhex("712f8fa051fa2182c9f0092e4a4a03cdfe8d31ea8511ee48b1376fcebfc89896"));
        assert_eq!(iv, unhex("b1000d81f5b44f4de864070e166e6218f6783e8511471a5ab7802cf200010203"));
    }

    #[test]
    fn good_prime_is_accepted_for_every_generator() {
        let p = good_prime();
        assert_eq!(p.bits(), 2048);
        for g in 2..=7 {
            assert!(is_good_prime(&p, g, &mut PanicRng), "g = {}", g);
        }
    }

    #[test]
    fn rejects_bad_generators_and_sizes() {
        let p = good_prime();
        assert!(!is_good_prime(&p, 1, &mut PanicRng));
        assert!(!is_good_prime(&p, 8, &mut PanicRng));
        assert!(!is_good_prime(&p, 0, &mut PanicRng));
        // 2047 bits.
        let smaller = p.div_rem(&BigUint::from_u64(2)).0;
        assert_eq!(smaller.bits(), 2047);
        assert!(!is_good_prime(&smaller, 3, &mut PanicRng));
        // 2049 bits.
        let larger = p.mul(&BigUint::from_u64(2)).add(&BigUint::one());
        assert_eq!(larger.bits(), 2049);
        assert!(!is_good_prime(&larger, 3, &mut PanicRng));
    }

    #[test]
    fn rejects_primes_with_the_wrong_residue() {
        // p mod 8 = 3, p mod 12 = 11, p mod 28 = 27, so p + 8 has residues
        // 3 (mod 8), 7 (mod 12) and 7 (mod 28): all wrong for g = 2, 3, 7.
        let shifted = good_prime().add(&BigUint::from_u64(8));
        assert_eq!(shifted.bits(), 2048);
        assert!(!is_good_prime(&shifted, 2, &mut PanicRng));
        assert!(!is_good_prime(&shifted, 3, &mut PanicRng));
        assert!(!is_good_prime(&shifted, 7, &mut PanicRng));
    }

    #[test]
    fn ga_gb_range_checks() {
        let p = good_prime();
        let one = BigUint::one();
        let two = BigUint::from_u64(2);
        let power_of_two = |bits: usize| {
            let mut v = BigUint::one();
            for _ in 0..(bits - 1) {
                v = v.mul(&two);
            }
            v
        };
        // 2^2047: 2048 bits, smaller than p, and p - 2^2047 has 2048 bits.
        assert!(is_good_ga_gb(&power_of_two(2048), &p));
        // Fewer than 2048 - 64 bits.
        assert!(!is_good_ga_gb(&one, &p));
        assert_eq!(power_of_two(1984).bits(), 1984);
        assert!(!is_good_ga_gb(&power_of_two(1983), &p));
        // Not smaller than p.
        assert!(!is_good_ga_gb(&p, &p));
        assert!(!is_good_ga_gb(&p.add(&one), &p));
        // Too close to p: p - g_a must have at least 1984 bits.
        assert!(!is_good_ga_gb(&p.sub(&one), &p));
        assert!(!is_good_ga_gb(&p.sub(&power_of_two(1983)), &p));
        assert!(is_good_ga_gb(&p.sub(&power_of_two(1984)), &p));
        // More than 256 bytes.
        let mut big = p.clone();
        for _ in 0..8 {
            big = big.mul(&two);
        }
        assert_eq!(big.to_bytes_be_minimal().len(), 257);
        assert!(!is_good_ga_gb(&big, &p));
    }

    #[test]
    fn small_exponentiations() {
        let m = BigUint::from_u64(7);
        assert_eq!(pow_mod(3, &BigUint::from_u64(5), &m), BigUint::from_u64(5));
        let m = BigUint::from_u64(1000);
        assert_eq!(pow_mod(2, &BigUint::from_u64(10), &m), BigUint::from_u64(24));
        assert_eq!(pow_mod(5, &BigUint::zero(), &m), BigUint::one());
        // Fermat: a^(p-1) = 1 (mod p).
        let p = BigUint::from_u64(1_000_003);
        let e = p.sub(&BigUint::one());
        assert_eq!(pow_mod(7, &e, &p), BigUint::one());
    }

    #[test]
    fn auth_key_is_left_padded() {
        let p = BigUint::from_u64(1_000_003);
        let key = compute_auth_key(&BigUint::from_u64(7), &BigUint::from_u64(3), &p);
        assert!(key[..254].iter().all(|&b| b == 0));
        assert_eq!(&key[254..], &[0x01, 0x57]); // 343
    }

    #[test]
    fn auth_key_id_and_nonce_hashes_match_reference_vector() {
        let auth_key = test_auth_key();
        assert_eq!(auth_key_id(&auth_key), 3_587_517_436_832_175_774i64);
        let new_nonce: [u8; 32] = unhex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        assert_eq!(
            new_nonce_hash(&new_nonce, &auth_key, 1),
            unhex("12811471ddb38ecd4f79c28eaa588522")
        );
        assert_eq!(
            new_nonce_hash(&new_nonce, &auth_key, 2),
            unhex("0e29d4711fb4975c828055065d8a5ac7")
        );
        assert_eq!(
            new_nonce_hash(&new_nonce, &auth_key, 3),
            unhex("8bd4764c9e6fbbbdda409eee97f0fd34")
        );
    }
}
