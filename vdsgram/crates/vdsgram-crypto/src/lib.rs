//! Cryptographic primitives used by VDSgram's MTProto implementation.
//!
//! Everything here is implemented from scratch on top of `core`/`std` so the
//! client has no third-party dependencies: SHA-1, SHA-256, AES-256 (IGE mode),
//! big integer modular exponentiation for Diffie-Hellman and RSA, CRC-32 for
//! TL constructor ids, and a ChaCha20 based random source.

#![forbid(unsafe_code)]

pub mod aes;
pub mod bigint;
pub mod crc32;
pub mod ige;
pub mod random;
pub mod sha1;
pub mod sha256;

pub use aes::Aes256;
pub use bigint::BigUint;
pub use crc32::crc32;
pub use ige::{decrypt_ige, encrypt_ige, BLOCK_SIZE};
pub use random::{ChaChaRng, Rng, SystemRng};
pub use sha1::{sha1, sha1_parts, Sha1};
pub use sha256::{sha256, sha256_parts, Sha256};

/// Computes the MTProto public key fingerprint: the lower 64 bits of the
/// SHA-1 hash of the TL-serialized RSA public key (`n` and `e` as TL byte
/// strings), read as a little-endian integer.
pub fn rsa_key_fingerprint(n: &[u8], e: &[u8]) -> i64 {
    let mut h = Sha1::new();
    h.update(&tl_bytes(n));
    h.update(&tl_bytes(e));
    let digest = h.finalize();
    let mut tail = [0u8; 8];
    tail.copy_from_slice(&digest[12..20]);
    i64::from_le_bytes(tail)
}

/// Encodes a byte string the way TL encodes `bytes`/`string` values.
fn tl_bytes(data: &[u8]) -> Vec<u8> {
    let len = data.len();
    let mut out = Vec::with_capacity(len + 8);
    if len <= 253 {
        out.push(len as u8);
    } else {
        out.push(254);
        out.extend_from_slice(&(len as u32).to_le_bytes()[..3]);
    }
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn production_key_fingerprint() {
        // Telegram production RSA key (2048 bit) and its published fingerprint.
        let n = unhex("e8bb3305c0b52c6cf2afdf7637313489e63e05268e5badb601af417786472e5f93b85438968e20e6729a301c0afc121bf7151f834436f7fda680847a66bf64accec78ee21c0b316f0edafe2f41908da7bd1f4a5107638eeb67040ace472a14f90d9f7c2b7def99688ba3073adb5750bb02964902a359fe745d8170e36876d4fd8a5d41b2a76cbff9a13267eb9580b2d06d10357448d20d9da2191cb5d8c93982961cdfdeda629e37f1fb09a0722027696032fe61ed663db7a37f6f263d370f69db53a0dc0a1748bdaaff6209d5645485e6e001d1953255757e4b8e42813347b11da6ab500fd0ace7e6dfa3736199ccaf9397ed0745a427dcfa6cd67bcb1acff3");
        let e = unhex("010001");
        assert_eq!(rsa_key_fingerprint(&n, &e) as u64, 0xd09d_1d85_de64_fd85);
    }

    #[test]
    fn test_key_fingerprint() {
        let n = unhex("c8c11d635691fac091dd9489aedced2932aa8a0bcefef05fa800892d9b52ed03200865c9e97211cb2ee6c7ae96d3fb0e15aeffd66019b44a08a240cfdd2868a85e1f54d6fa5deaa041f6941ddf302690d61dc476385c2fa655142353cb4e4b59f6e5b6584db76fe8b1370263246c010c93d011014113ebdf987d093f9d37c2be48352d69a1683f8f6e6c2167983c761e3ab169fde5daaa12123fa1beab621e4da5935e9c198f82f35eae583a99386d8110ea6bd1abb0f568759f62694419ea5f69847c43462abef858b4cb5edc84e7b9226cd7bd7e183aa974a712c079dde85b9dc063b8a5c08e8f859c0ee5dcd824c7807f20153361a7f63cfd2a433a1be7f5");
        let e = unhex("010001");
        assert_eq!(rsa_key_fingerprint(&n, &e) as u64, 0xb258_98df_208d_2603);
    }

    #[test]
    fn tl_bytes_encoding() {
        // TL pads byte strings with zeros to a multiple of four bytes.
        assert_eq!(tl_bytes(&[]), vec![0, 0, 0, 0]);
        assert_eq!(tl_bytes(&[1, 2, 3]), vec![3, 1, 2, 3]);
        assert_eq!(tl_bytes(&[1, 2, 3, 4]), vec![4, 1, 2, 3, 4, 0, 0, 0]);
        assert_eq!(tl_bytes(&[1, 2, 3, 4, 5]), vec![5, 1, 2, 3, 4, 5, 0, 0]);
        let long = vec![0xabu8; 256];
        let enc = tl_bytes(&long);
        assert_eq!(&enc[..4], &[254, 0, 1, 0]);
        assert_eq!(enc.len(), 260);
    }
}
