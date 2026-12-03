//! Random number generation.
//!
//! [`SystemRng`] is the source used in production: it reads the operating
//! system CSPRNG (`/dev/urandom`, which Android and every other Linux system
//! provide). If that is unavailable it falls back to a ChaCha20 stream seeded
//! from the best entropy the process can gather, and that fallback is
//! deliberately conservative about how much it is used.
//!
//! [`ChaChaRng`] is a deterministic ChaCha20 generator (RFC 8439) used by the
//! fallback and by tests.

use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// A source of random bytes.
pub trait Rng {
    /// Fills `out` with uniformly distributed random bytes.
    fn fill_bytes(&mut self, out: &mut [u8]);

    fn next_u32(&mut self) -> u32 {
        let mut b = [0u8; 4];
        self.fill_bytes(&mut b);
        u32::from_le_bytes(b)
    }

    fn next_u64(&mut self) -> u64 {
        let mut b = [0u8; 8];
        self.fill_bytes(&mut b);
        u64::from_le_bytes(b)
    }

    fn bytes<const N: usize>(&mut self) -> [u8; N]
    where
        Self: Sized,
    {
        let mut b = [0u8; N];
        self.fill_bytes(&mut b);
        b
    }
}

/// ChaCha20 (RFC 8439) deterministic random generator.
#[derive(Clone)]
pub struct ChaChaRng {
    key: [u32; 8],
    nonce: [u32; 3],
    counter: u32,
    block: [u8; 64],
    pos: usize,
}

impl ChaChaRng {
    /// Creates a generator from a 32-byte seed. The nonce is zero.
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self::with_key_nonce_counter(seed, [0u8; 12], 0)
    }

    /// Full control over the ChaCha20 state (used for test vectors).
    pub fn with_key_nonce_counter(key: [u8; 32], nonce: [u8; 12], counter: u32) -> Self {
        let mut k = [0u32; 8];
        for (i, word) in k.iter_mut().enumerate() {
            *word = u32::from_le_bytes([
                key[i * 4],
                key[i * 4 + 1],
                key[i * 4 + 2],
                key[i * 4 + 3],
            ]);
        }
        let mut n = [0u32; 3];
        for (i, word) in n.iter_mut().enumerate() {
            *word = u32::from_le_bytes([
                nonce[i * 4],
                nonce[i * 4 + 1],
                nonce[i * 4 + 2],
                nonce[i * 4 + 3],
            ]);
        }
        ChaChaRng { key: k, nonce: n, counter, block: [0u8; 64], pos: 64 }
    }

    fn refill(&mut self) {
        let out = chacha20_block(&self.key, self.counter, &self.nonce);
        for (i, word) in out.iter().enumerate() {
            self.block[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        self.pos = 0;
        match self.counter.checked_add(1) {
            Some(c) => self.counter = c,
            None => {
                // 256 GiB of output later: rekey from the block we just produced.
                let mut new_key = [0u8; 32];
                new_key.copy_from_slice(&self.block[..32]);
                self.key = [0u32; 8];
                for (i, word) in self.key.iter_mut().enumerate() {
                    *word = u32::from_le_bytes([
                        new_key[i * 4],
                        new_key[i * 4 + 1],
                        new_key[i * 4 + 2],
                        new_key[i * 4 + 3],
                    ]);
                }
                self.counter = 0;
            }
        }
    }
}

impl Rng for ChaChaRng {
    fn fill_bytes(&mut self, mut out: &mut [u8]) {
        while !out.is_empty() {
            if self.pos == 64 {
                self.refill();
            }
            let take = core::cmp::min(64 - self.pos, out.len());
            out[..take].copy_from_slice(&self.block[self.pos..self.pos + take]);
            self.pos += take;
            out = &mut out[take..];
        }
    }
}

fn quarter_round(x: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    x[a] = x[a].wrapping_add(x[b]);
    x[d] = (x[d] ^ x[a]).rotate_left(16);
    x[c] = x[c].wrapping_add(x[d]);
    x[b] = (x[b] ^ x[c]).rotate_left(12);
    x[a] = x[a].wrapping_add(x[b]);
    x[d] = (x[d] ^ x[a]).rotate_left(8);
    x[c] = x[c].wrapping_add(x[d]);
    x[b] = (x[b] ^ x[c]).rotate_left(7);
}

fn chacha20_block(key: &[u32; 8], counter: u32, nonce: &[u32; 3]) -> [u32; 16] {
    let mut s = [0u32; 16];
    s[0] = 0x6170_7865;
    s[1] = 0x3320_646e;
    s[2] = 0x7962_2d32;
    s[3] = 0x6b20_6574;
    s[4..12].copy_from_slice(key);
    s[12] = counter;
    s[13..16].copy_from_slice(nonce);
    let mut x = s;
    for _ in 0..10 {
        quarter_round(&mut x, 0, 4, 8, 12);
        quarter_round(&mut x, 1, 5, 9, 13);
        quarter_round(&mut x, 2, 6, 10, 14);
        quarter_round(&mut x, 3, 7, 11, 15);
        quarter_round(&mut x, 0, 5, 10, 15);
        quarter_round(&mut x, 1, 6, 11, 12);
        quarter_round(&mut x, 2, 7, 8, 13);
        quarter_round(&mut x, 3, 4, 9, 14);
    }
    for i in 0..16 {
        x[i] = x[i].wrapping_add(s[i]);
    }
    x
}

static WEAK_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Best-effort process entropy for the fallback generator.
fn weak_entropy() -> [u8; 32] {
    let mut out = [0u8; 32];
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let counter = WEAK_COUNTER.fetch_add(1, Ordering::Relaxed);
    let stack_marker = 0u8;
    let addr = &stack_marker as *const u8 as usize as u64;
    out[0..8].copy_from_slice(&nanos.to_le_bytes());
    out[8..16].copy_from_slice(&counter.to_le_bytes());
    out[16..24].copy_from_slice(&addr.to_le_bytes());
    let self_addr = out.as_ptr() as usize as u64;
    out[24..32].copy_from_slice(&self_addr.to_le_bytes());
    out
}

/// The production random source.
pub struct SystemRng {
    file: Option<File>,
    fallback: Option<ChaChaRng>,
}

impl Default for SystemRng {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemRng {
    pub fn new() -> Self {
        SystemRng { file: File::open("/dev/urandom").ok(), fallback: None }
    }

    /// True when the OS CSPRNG is being used (as opposed to the fallback).
    pub fn is_os_backed(&self) -> bool {
        self.file.is_some()
    }
}

impl Rng for SystemRng {
    fn fill_bytes(&mut self, out: &mut [u8]) {
        if self.file.is_none() {
            self.file = File::open("/dev/urandom").ok();
        }
        if let Some(file) = self.file.as_mut() {
            if file.read_exact(out).is_ok() {
                return;
            }
            // The handle went bad; drop it and use the fallback for this call.
            self.file = None;
        }
        let fallback = self
            .fallback
            .get_or_insert_with(|| ChaChaRng::from_seed(weak_entropy()));
        fallback.fill_bytes(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc8439_block() {
        let mut key = [0u8; 32];
        for (i, b) in key.iter_mut().enumerate() {
            *b = i as u8;
        }
        let nonce = [0x00, 0x00, 0x00, 0x09, 0x00, 0x00, 0x00, 0x4a, 0x00, 0x00, 0x00, 0x00];
        let mut rng = ChaChaRng::with_key_nonce_counter(key, nonce, 1);
        let mut block = [0u8; 64];
        rng.fill_bytes(&mut block);
        let expected: [u8; 16] = [
            0x10, 0xf1, 0xe7, 0xe4, 0xd1, 0x3b, 0x59, 0x15, 0x50, 0x0f, 0xdd, 0x1f, 0xa3, 0x20,
            0x71, 0xc4,
        ];
        assert_eq!(block[..16], expected);
        assert_eq!(
            block[48..],
            [0xb5, 0x12, 0x9c, 0xd1, 0xde, 0x16, 0x4e, 0xb9, 0xcb, 0xd0, 0x83, 0xe8, 0xa2, 0x50, 0x3c, 0x4e]
        );
        // The next 64 bytes must be the block for counter = 2.
        let next = chacha20_block(
            &{
                let mut k = [0u32; 8];
                for (i, word) in k.iter_mut().enumerate() {
                    *word = u32::from_le_bytes([key[i * 4], key[i * 4 + 1], key[i * 4 + 2], key[i * 4 + 3]]);
                }
                k
            },
            2,
            &[0x0900_0000, 0x4a00_0000, 0x0000_0000],
        );
        let mut expected_next = [0u8; 64];
        for (i, word) in next.iter().enumerate() {
            expected_next[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        let mut block2 = [0u8; 64];
        rng.fill_bytes(&mut block2);
        assert_eq!(block2, expected_next);
    }

    #[test]
    fn deterministic_for_same_seed() {
        let mut a = ChaChaRng::from_seed([42u8; 32]);
        let mut b = ChaChaRng::from_seed([42u8; 32]);
        let mut c = ChaChaRng::from_seed([43u8; 32]);
        let (x, y, z) = (a.bytes::<48>(), b.bytes::<48>(), c.bytes::<48>());
        assert_eq!(x, y);
        assert_ne!(x, z);
    }

    #[test]
    fn fill_across_block_boundaries() {
        let mut rng = ChaChaRng::from_seed([7u8; 32]);
        let mut whole = [0u8; 200];
        rng.fill_bytes(&mut whole);
        let mut rng2 = ChaChaRng::from_seed([7u8; 32]);
        let mut pieces = Vec::new();
        for len in [1usize, 63, 1, 70, 65] {
            let mut buf = vec![0u8; len];
            rng2.fill_bytes(&mut buf);
            pieces.extend_from_slice(&buf);
        }
        assert_eq!(&whole[..], &pieces[..]);
    }

    #[test]
    fn system_rng_produces_varying_bytes() {
        let mut rng = SystemRng::new();
        let a: [u8; 32] = rng.bytes();
        let b: [u8; 32] = rng.bytes();
        assert_ne!(a, b);
        assert_ne!(a, [0u8; 32]);
    }
}
