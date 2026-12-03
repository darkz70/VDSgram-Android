//! RSA as used by the MTProto key exchange.
//!
//! The client encrypts `p_q_inner_data` with one of the server's public keys
//! using the padding scheme of the protocol:
//!
//! ```text
//! data_with_padding = reverse(data || random)            (192 bytes)
//! data_with_hash    = data_with_padding || SHA256(temp_key || data_with_padding)
//! ciphertext        = AES-256-IGE(temp_key, zero IV, data_with_hash)
//! key_and_data      = (temp_key XOR SHA256(ciphertext)) || ciphertext   (256 bytes)
//! encrypted         = key_and_data^e mod n
//! ```
//!
//! The random padding makes the block unpredictable, the reversed layout puts
//! the fixed structure at the end of the big-endian number (where the server
//! reads it after reversing the block back), and the `key_and_data < n` retry
//! keeps the modular exponentiation from changing the value.

use vdsgram_crypto::{encrypt_ige, rsa_key_fingerprint, sha256, sha256_parts, BigUint, Rng};

use crate::error::MtprotoError;

/// Size of an RSA block (2048 bit keys).
pub const KEY_BYTES: usize = 256;
/// Size of the padded inner data.
pub const PADDED_LEN: usize = 192;
/// Largest inner data that still fits into one block.
pub const MAX_INNER_DATA: usize = 144;
/// Number of padding attempts before giving up. Each attempt succeeds with
/// probability about 1/2, so even a few attempts are practically enough.
const MAX_ATTEMPTS: usize = 64;

/// An RSA public key together with its MTProto fingerprint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RsaPublicKey {
    n: BigUint,
    e: BigUint,
    fingerprint: i64,
}

impl RsaPublicKey {
    pub fn new(n: BigUint, e: BigUint) -> Self {
        let fingerprint = rsa_key_fingerprint(&n.to_bytes_be_minimal(), &e.to_bytes_be_minimal());
        RsaPublicKey { n, e, fingerprint }
    }

    /// Builds a key from a hexadecimal modulus and a public exponent.
    pub fn from_hex(n_hex: &str, e: u64) -> Option<Self> {
        Some(Self::new(BigUint::from_hex(n_hex)?, BigUint::from_u64(e)))
    }

    pub fn modulus(&self) -> &BigUint {
        &self.n
    }

    pub fn exponent(&self) -> &BigUint {
        &self.e
    }

    /// Lower 64 bits of `SHA1(tl_bytes(n) || tl_bytes(e))`.
    pub fn fingerprint(&self) -> i64 {
        self.fingerprint
    }

    /// Encrypts `data` (at most [`MAX_INNER_DATA`] bytes) with the protocol's
    /// padding. The result is always [`KEY_BYTES`] bytes long.
    pub fn encrypt(&self, data: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, MtprotoError> {
        if data.len() > MAX_INNER_DATA {
            return Err(MtprotoError::RsaMessageTooLong { len: data.len(), max: MAX_INNER_DATA });
        }
        let mut data_with_padding = vec![0u8; PADDED_LEN];
        let mut data_with_hash = Vec::with_capacity(PADDED_LEN + 32);
        let mut key_and_data = [0u8; KEY_BYTES];

        for _ in 0..MAX_ATTEMPTS {
            data_with_padding[..data.len()].copy_from_slice(data);
            rng.fill_bytes(&mut data_with_padding[data.len()..]);
            data_with_padding.reverse();

            let mut temp_key = [0u8; 32];
            rng.fill_bytes(&mut temp_key);
            let hash = sha256_parts(&[&temp_key, &data_with_padding]);
            data_with_hash.clear();
            data_with_hash.extend_from_slice(&data_with_padding);
            data_with_hash.extend_from_slice(&hash);
            encrypt_ige(&temp_key, &[0u8; 32], &mut data_with_hash);

            let sha_aes = sha256(&data_with_hash);
            for i in 0..32 {
                key_and_data[i] = temp_key[i] ^ sha_aes[i];
            }
            key_and_data[32..].copy_from_slice(&data_with_hash);

            let value = BigUint::from_bytes_be(&key_and_data);
            if value < self.n {
                let encrypted = BigUint::mod_pow(&value, &self.e, &self.n);
                return Ok(encrypted.to_bytes_be(KEY_BYTES));
            }
        }
        Err(MtprotoError::RsaPaddingFailed)
    }
}

/// An RSA private key. Only the server side of the exchange needs it; it is
/// here for the test server and for diagnostic tools.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RsaPrivateKey {
    pub n: BigUint,
    pub d: BigUint,
}

impl RsaPrivateKey {
    pub fn new(n: BigUint, d: BigUint) -> Self {
        RsaPrivateKey { n, d }
    }

    /// Reverses [`RsaPublicKey::encrypt`]: decrypts the block, verifies the
    /// embedded hash and returns the original inner data.
    pub fn decrypt(&self, encrypted: &[u8]) -> Option<Vec<u8>> {
        if encrypted.len() != KEY_BYTES {
            return None;
        }
        let value = BigUint::from_bytes_be(encrypted);
        if value >= self.n {
            return None;
        }
        let key_and_data =
            BigUint::mod_pow(&value, &self.d, &self.n).to_bytes_be(KEY_BYTES);
        let mut ciphertext = key_and_data[32..].to_vec();
        let sha_aes = sha256(&ciphertext);
        let mut temp_key = [0u8; 32];
        for i in 0..32 {
            temp_key[i] = key_and_data[i] ^ sha_aes[i];
        }
        vdsgram_crypto::decrypt_ige(&temp_key, &[0u8; 32], &mut ciphertext);
        if ciphertext.len() != PADDED_LEN + 32 {
            return None;
        }
        let expected = sha256_parts(&[&temp_key, &ciphertext[..PADDED_LEN]]);
        if expected != ciphertext[PADDED_LEN..] {
            return None;
        }
        let mut data_with_padding = ciphertext[..PADDED_LEN].to_vec();
        data_with_padding.reverse();
        // The inner data is a TL object followed by random padding; its own
        // length is not known here, so the padding is left in place.
        Some(data_with_padding)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{self, test_pair};
    use vdsgram_crypto::ChaChaRng;

    fn pair() -> (RsaPublicKey, RsaPrivateKey) {
        (test_pair::public(), test_pair::private())
    }

    #[test]
    fn builtin_fingerprints_match_the_reference_client() {
        assert_eq!(keys::test_key().fingerprint(), 0xb258_98df_208d_2603u64 as i64);
        assert_eq!(keys::prod_key().fingerprint(), 0xd09d_1d85_de64_fd85u64 as i64);
        assert_eq!(keys::test_key().modulus().bits(), 2048);
        assert_eq!(keys::prod_key().modulus().bits(), 2048);
        assert_eq!(keys::test_key().exponent(), &BigUint::from_u64(65537));
    }

    #[test]
    fn encrypt_decrypt_round_trip() {
        let (public, private) = pair();
        let mut rng = ChaChaRng::from_seed([1; 32]);
        for len in [1usize, 100, MAX_INNER_DATA] {
            let data: Vec<u8> = (0..len).map(|i| (i * 31 + 7) as u8).collect();
            let encrypted = public.encrypt(&data, &mut rng).unwrap();
            assert_eq!(encrypted.len(), KEY_BYTES);
            let decrypted = private.decrypt(&encrypted).unwrap();
            // The inner data is followed by random padding.
            assert_eq!(&decrypted[..len], &data[..]);
            assert_eq!(decrypted.len(), PADDED_LEN);
        }
    }

    #[test]
    fn encryption_is_randomized() {
        let (public, _) = pair();
        let mut rng = ChaChaRng::from_seed([2; 32]);
        let a = public.encrypt(b"same input", &mut rng).unwrap();
        let b = public.encrypt(b"same input", &mut rng).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn rejects_oversized_inner_data() {
        let (public, _) = pair();
        let mut rng = ChaChaRng::from_seed([3; 32]);
        let data = vec![0u8; MAX_INNER_DATA + 1];
        assert_eq!(
            public.encrypt(&data, &mut rng),
            Err(MtprotoError::RsaMessageTooLong { len: MAX_INNER_DATA + 1, max: MAX_INNER_DATA })
        );
    }

    #[test]
    fn decrypt_rejects_garbage() {
        let (public, private) = pair();
        let mut rng = ChaChaRng::from_seed([4; 32]);
        let mut encrypted = public.encrypt(b"payload", &mut rng).unwrap();
        encrypted[100] ^= 0x01;
        assert_eq!(private.decrypt(&encrypted), None);
        assert_eq!(private.decrypt(&encrypted[..255]), None);
        assert_eq!(private.decrypt(&[0u8; KEY_BYTES]), None);
        assert_eq!(private.decrypt(&[0xffu8; KEY_BYTES]), None);
    }
}
