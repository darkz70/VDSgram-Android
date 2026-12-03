//! AES-256 in Infinite Garble Extension (IGE) mode, as used by MTProto.
//!
//! With `c_{-1} = iv[0..16]`, `m_{-1} = iv[16..32]`:
//!
//! ```text
//! c_i = E(m_i XOR c_{i-1}) XOR m_{i-1}
//! m_i = D(c_i XOR m_{i-1}) XOR c_{i-1}
//! ```

use crate::aes::Aes256;

pub const BLOCK_SIZE: usize = 16;

/// Encrypts `data` in place. `data.len()` must be a multiple of 16.
pub fn encrypt_ige(key: &[u8; 32], iv: &[u8; 32], data: &mut [u8]) {
    assert!(
        data.len() % BLOCK_SIZE == 0,
        "IGE data length must be a multiple of 16, got {}",
        data.len()
    );
    let cipher = Aes256::new(key);
    let mut c_prev = [0u8; 16];
    let mut m_prev = [0u8; 16];
    c_prev.copy_from_slice(&iv[0..16]);
    m_prev.copy_from_slice(&iv[16..32]);
    for chunk in data.chunks_exact_mut(BLOCK_SIZE) {
        let mut m = [0u8; 16];
        m.copy_from_slice(chunk);
        let mut block = [0u8; 16];
        for i in 0..16 {
            block[i] = m[i] ^ c_prev[i];
        }
        cipher.encrypt_block(&mut block);
        let mut c = [0u8; 16];
        for i in 0..16 {
            c[i] = block[i] ^ m_prev[i];
        }
        chunk.copy_from_slice(&c);
        m_prev = m;
        c_prev = c;
    }
}

/// Decrypts `data` in place. `data.len()` must be a multiple of 16.
pub fn decrypt_ige(key: &[u8; 32], iv: &[u8; 32], data: &mut [u8]) {
    assert!(
        data.len() % BLOCK_SIZE == 0,
        "IGE data length must be a multiple of 16, got {}",
        data.len()
    );
    let cipher = Aes256::new(key);
    let mut c_prev = [0u8; 16];
    let mut m_prev = [0u8; 16];
    c_prev.copy_from_slice(&iv[0..16]);
    m_prev.copy_from_slice(&iv[16..32]);
    for chunk in data.chunks_exact_mut(BLOCK_SIZE) {
        let mut c = [0u8; 16];
        c.copy_from_slice(chunk);
        let mut block = [0u8; 16];
        for i in 0..16 {
            block[i] = c[i] ^ m_prev[i];
        }
        cipher.decrypt_block(&mut block);
        let mut m = [0u8; 16];
        for i in 0..16 {
            m[i] = block[i] ^ c_prev[i];
        }
        chunk.copy_from_slice(&m);
        m_prev = m;
        c_prev = c;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let key = [7u8; 32];
        let iv = [9u8; 32];
        let plaintext: Vec<u8> = (0..160u32).map(|i| (i * 31 % 251) as u8).collect();
        let mut data = plaintext.clone();
        encrypt_ige(&key, &iv, &mut data);
        assert_ne!(data, plaintext);
        decrypt_ige(&key, &iv, &mut data);
        assert_eq!(data, plaintext);
    }

    #[test]
    fn chaining_changes_every_block() {
        // In IGE every block depends on the previous plaintext and ciphertext
        // blocks, so flipping one plaintext byte changes all following blocks.
        let key = [1u8; 32];
        let iv = [2u8; 32];
        let mut a = vec![0u8; 64];
        let mut b = vec![0u8; 64];
        b[0] = 1;
        encrypt_ige(&key, &iv, &mut a);
        encrypt_ige(&key, &iv, &mut b);
        assert_ne!(a[0..16], b[0..16]);
        assert_ne!(a[16..32], b[16..32]);
        assert_ne!(a[32..48], b[32..48]);
    }

    #[test]
    fn known_vector() {
        // Vector cross-checked against an independent Python AES-IGE implementation.
        let key: [u8; 32] = [
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d,
            0x0e, 0x0f, 0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b,
            0x1c, 0x1d, 0x1e, 0x1f,
        ];
        let iv: [u8; 32] = [
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00,
        ];
        let mut data: Vec<u8> = (0..32u8).collect();
        encrypt_ige(&key, &iv, &mut data);
        let expected: Vec<u8> = vec![
            0x5a, 0x6e, 0x04, 0x57, 0x08, 0xfb, 0x71, 0x96, 0xf0, 0x2e, 0x55, 0x3d, 0x02, 0xc3,
            0xa6, 0x92, 0xc7, 0x70, 0x45, 0xe8, 0xd1, 0x17, 0x1b, 0xef, 0xd8, 0xf3, 0xed, 0x7d,
            0x28, 0x2e, 0xb8, 0xb0,
        ];
        assert_eq!(data, expected);
        decrypt_ige(&key, &iv, &mut data);
        let plain: Vec<u8> = (0..32u8).collect();
        assert_eq!(data, plain);
    }
}
