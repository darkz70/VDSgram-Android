//! Minimal gzip (RFC 1952) / DEFLATE (RFC 1951) decoder.
//!
//! Telegram servers may wrap large responses in `gzip_packed`, so a client
//! has to be able to decompress them. Only decompression is implemented.

use crate::error::TlError;
use vdsgram_crypto::crc32;

/// Upper bound for decompressed data, as a zip-bomb guard.
pub const MAX_INFLATED_SIZE: usize = 64 * 1024 * 1024;

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u64,
    cnt: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        BitReader { data, pos: 0, buf: 0, cnt: 0 }
    }

    /// Reads `n` bits (0..=32), least significant bit first.
    fn bits(&mut self, n: u32) -> Result<u32, TlError> {
        debug_assert!(n <= 32);
        while self.cnt < n {
            let byte = *self.data.get(self.pos).ok_or(TlError::UnexpectedEof)?;
            self.pos += 1;
            self.buf |= (byte as u64) << self.cnt;
            self.cnt += 8;
        }
        let mask = if n == 0 { 0 } else { (1u64 << n) - 1 };
        let out = (self.buf & mask) as u32;
        self.buf >>= n;
        self.cnt -= n;
        Ok(out)
    }

    /// Discards the remaining bits of the current byte.
    fn align(&mut self) {
        let drop = self.cnt % 8;
        self.buf >>= drop;
        self.cnt -= drop;
    }

    /// Reads `n` whole bytes; the reader must be byte aligned.
    fn aligned_bytes(&mut self, n: usize) -> Result<Vec<u8>, TlError> {
        debug_assert!(self.cnt % 8 == 0);
        let mut out = Vec::with_capacity(n);
        while out.len() < n && self.cnt >= 8 {
            out.push((self.buf & 0xff) as u8);
            self.buf >>= 8;
            self.cnt -= 8;
        }
        while out.len() < n {
            let byte = *self.data.get(self.pos).ok_or(TlError::UnexpectedEof)?;
            self.pos += 1;
            out.push(byte);
        }
        Ok(out)
    }
}

/// Canonical Huffman decoding table (counts per length plus sorted symbols).
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Self {
        let mut counts = [0u16; 16];
        for &l in lengths {
            counts[l as usize] += 1;
        }
        counts[0] = 0;
        let mut offs = [0u16; 16];
        for i in 1..16 {
            offs[i] = offs[i - 1] + counts[i - 1];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[offs[l as usize] as usize] = sym as u16;
                offs[l as usize] += 1;
            }
        }
        Huffman { counts, symbols }
    }

    fn decode(&self, br: &mut BitReader) -> Result<u16, TlError> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for len in 1..16 {
            code |= br.bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                let idx = (index + (code - first)) as usize;
                return self
                    .symbols
                    .get(idx)
                    .copied()
                    .ok_or(TlError::InvalidGzip("huffman symbol out of range"));
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err(TlError::InvalidGzip("invalid huffman code"))
    }
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

/// Decompresses a raw DEFLATE stream.
pub fn inflate(data: &[u8]) -> Result<Vec<u8>, TlError> {
    let mut br = BitReader::new(data);
    let mut out: Vec<u8> = Vec::new();
    loop {
        let last = br.bits(1)?;
        let btype = br.bits(2)?;
        match btype {
            0 => {
                br.align();
                let header = br.aligned_bytes(4)?;
                let len = u16::from_le_bytes([header[0], header[1]]) as usize;
                let nlen = u16::from_le_bytes([header[2], header[3]]) as usize;
                if len ^ 0xffff != nlen {
                    return Err(TlError::InvalidGzip("stored block length mismatch"));
                }
                if out.len() + len > MAX_INFLATED_SIZE {
                    return Err(TlError::InvalidGzip("decompressed data too large"));
                }
                let block = br.aligned_bytes(len)?;
                out.extend_from_slice(&block);
            }
            1 => {
                let mut lit_lengths = [0u8; 288];
                for (i, l) in lit_lengths.iter_mut().enumerate() {
                    *l = match i {
                        0..=143 => 8,
                        144..=255 => 9,
                        256..=279 => 7,
                        _ => 8,
                    };
                }
                let lit = Huffman::new(&lit_lengths);
                let dist = Huffman::new(&[5u8; 30]);
                inflate_block(&mut br, &lit, &dist, &mut out)?;
            }
            2 => {
                let hlit = br.bits(5)? as usize + 257;
                let hdist = br.bits(5)? as usize + 1;
                let hclen = br.bits(4)? as usize + 4;
                if hlit > 286 || hdist > 30 {
                    return Err(TlError::InvalidGzip("invalid dynamic block header"));
                }
                let mut code_lengths = [0u8; 19];
                for &idx in CODE_LENGTH_ORDER.iter().take(hclen) {
                    code_lengths[idx] = br.bits(3)? as u8;
                }
                let code_huff = Huffman::new(&code_lengths);
                let total = hlit + hdist;
                let mut lengths = vec![0u8; total];
                let mut i = 0;
                while i < total {
                    let sym = code_huff.decode(&mut br)?;
                    match sym {
                        0..=15 => {
                            lengths[i] = sym as u8;
                            i += 1;
                        }
                        16 => {
                            if i == 0 {
                                return Err(TlError::InvalidGzip("repeat with no previous length"));
                            }
                            let prev = lengths[i - 1];
                            let rep = 3 + br.bits(2)? as usize;
                            if i + rep > total {
                                return Err(TlError::InvalidGzip("length repeat overflow"));
                            }
                            for _ in 0..rep {
                                lengths[i] = prev;
                                i += 1;
                            }
                        }
                        17 => {
                            let rep = 3 + br.bits(3)? as usize;
                            if i + rep > total {
                                return Err(TlError::InvalidGzip("length repeat overflow"));
                            }
                            i += rep;
                        }
                        18 => {
                            let rep = 11 + br.bits(7)? as usize;
                            if i + rep > total {
                                return Err(TlError::InvalidGzip("length repeat overflow"));
                            }
                            i += rep;
                        }
                        _ => return Err(TlError::InvalidGzip("invalid code length symbol")),
                    }
                }
                let lit = Huffman::new(&lengths[..hlit]);
                let dist = Huffman::new(&lengths[hlit..]);
                inflate_block(&mut br, &lit, &dist, &mut out)?;
            }
            _ => return Err(TlError::InvalidGzip("invalid block type")),
        }
        if last == 1 {
            break;
        }
    }
    Ok(out)
}

fn inflate_block(
    br: &mut BitReader,
    lit: &Huffman,
    dist: &Huffman,
    out: &mut Vec<u8>,
) -> Result<(), TlError> {
    loop {
        let sym = lit.decode(br)?;
        match sym {
            0..=255 => {
                if out.len() >= MAX_INFLATED_SIZE {
                    return Err(TlError::InvalidGzip("decompressed data too large"));
                }
                out.push(sym as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let idx = sym as usize - 257;
                let len = LEN_BASE[idx] as usize + br.bits(LEN_EXTRA[idx] as u32)? as usize;
                let dsym = dist.decode(br)? as usize;
                if dsym >= DIST_BASE.len() {
                    return Err(TlError::InvalidGzip("invalid distance symbol"));
                }
                let distance = DIST_BASE[dsym] as usize + br.bits(DIST_EXTRA[dsym] as u32)? as usize;
                if distance > out.len() {
                    return Err(TlError::InvalidGzip("distance too far back"));
                }
                if out.len() + len > MAX_INFLATED_SIZE {
                    return Err(TlError::InvalidGzip("decompressed data too large"));
                }
                let start = out.len() - distance;
                for k in 0..len {
                    let b = out[start + k];
                    out.push(b);
                }
            }
            _ => return Err(TlError::InvalidGzip("invalid literal/length symbol")),
        }
    }
}

/// Decompresses a single-member gzip stream and verifies its CRC-32 and size.
pub fn gunzip(data: &[u8]) -> Result<Vec<u8>, TlError> {
    if data.len() < 18 || data[0] != 0x1f || data[1] != 0x8b {
        return Err(TlError::InvalidGzip("bad magic"));
    }
    if data[2] != 8 {
        return Err(TlError::InvalidGzip("unsupported compression method"));
    }
    let flg = data[3];
    if flg & 0xe0 != 0 {
        return Err(TlError::InvalidGzip("reserved flag bits set"));
    }
    let mut pos = 10usize;
    let len = data.len();
    if flg & 0x04 != 0 {
        if pos + 2 > len {
            return Err(TlError::UnexpectedEof);
        }
        let xlen = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
        pos += 2 + xlen;
    }
    if flg & 0x08 != 0 {
        while pos < len && data[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if flg & 0x10 != 0 {
        while pos < len && data[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if flg & 0x02 != 0 {
        pos += 2;
    }
    if pos + 8 > len {
        return Err(TlError::UnexpectedEof);
    }
    let deflate = &data[pos..len - 8];
    let trailer = &data[len - 8..];
    let out = inflate(deflate)?;
    let expected_crc = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    let expected_len = u32::from_le_bytes([trailer[4], trailer[5], trailer[6], trailer[7]]);
    if crc32(&out) != expected_crc {
        return Err(TlError::InvalidGzip("crc mismatch"));
    }
    if out.len() as u32 != expected_len {
        return Err(TlError::InvalidGzip("size mismatch"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    const EMPTY_GZ: &str = "1f8b08000000000002ff03000000000000000000";
    const EMPTY: &[u8] = b"";
    const SHORT_GZ: &str = "1f8b08000000000002ffcb48cdc9c9070086a6103605000000";
    const SHORT: &[u8] = b"hello";
    const ZEROS_GZ: &str = "1f8b08000000000002ff63601805a360140c77000080170b06e8030000";
    const ZEROS_LEN: usize = 1000;
    const REPEAT_GZ: &str =
        "1f8b08000000000002ffedc2010900000002a0adf57f443b02d134000000000000000000706f00bc587c10270000";
    const TEXT_GZ: &str =
        "1f8b08000000000002ff0bc94855282ccd4cce56482aca2fcf5348cbaf50c82acd2d2856c82f4b2d5228014ae7245655\
2aa4e4a7eb29848c2a1e553caa7854f1a8e251c5c34b3100e6c3956408070000";
    const TEXT_UNIT: &str = "The quick brown fox jumps over the lazy dog. ";
    const STORED_GZ: &str = "1f8b08000000000000ff0164009bff00254a6f94b9de082d52779cc1e610355a7fa4c9ee183d6287acd1f620456a8fb4\
d903284d7297bce10b30557a9fc4e913385d82a7ccf11b40658aafd4f923486d92b7dc062b50759abfe40e33587da2c7\
ec163b6085aacff41e43688db2d701264b709506a66f6164000000";
    const RANDOM_GZ: &str = "1f8b08000000000002ff010001fffe004992db246db6ff4891da236cb5fe4790d9226bb4fd468fd8216ab3fc458ed720\
69b2fb448dd61f68b1fa438cd51e67b0f9428bd41d66aff8418ad31c65aef74089d21b64adf63f88d11a63acf53e87d0\
1962abf43d86cf1861aaf33c85ce1760a9f23b84cd165fa8f13a83cc155ea7f03982cb145da6ef3881ca135ca5ee3780\
c9125ba4ed367fc8115aa3ec357ec71059a2eb347dc60f58a1ea337cc50e57a0e9327bc40d569fe8317ac30c559ee730\
79c20b549de62f78c10a539ce52e77c009529be42d76bf08519ae32c75be075099e22b74bd064f98e12a73bc054e97e0\
2972bb044d96df2871ba034c95de2770b9024b94dd266fb8014a93dc256eb70152d03b00010000";

    #[test]
    fn vectors() {
        let text: Vec<u8> = TEXT_UNIT.repeat(40).into_bytes();
        let repeat: Vec<u8> = b"ab".repeat(5000);
        let stored: Vec<u8> = (0..100u32).map(|i| (i * 37 % 251) as u8).collect();
        let random: Vec<u8> = (0..256u32).map(|i| (i * 73 % 256) as u8).collect();
        for (name, gz_hex, expected) in [
            ("empty", EMPTY_GZ, EMPTY.to_vec()),
            ("short", SHORT_GZ, SHORT.to_vec()),
            ("zeros", ZEROS_GZ, vec![0u8; ZEROS_LEN]),
            ("repeat", REPEAT_GZ, repeat),
            ("text", TEXT_GZ, text),
            ("stored", STORED_GZ, stored),
            ("random", RANDOM_GZ, random),
        ] {
            let out = gunzip(&unhex(gz_hex)).unwrap_or_else(|e| panic!("{}: {}", name, e));
            assert_eq!(out, expected, "{}", name);
        }
    }

    #[test]
    fn rejects_corrupt_input() {
        assert!(gunzip(b"not gzip at all!!!!!").is_err());
        let mut good = unhex(SHORT_GZ);
        assert!(gunzip(&good).is_ok());
        // Flip a payload bit: the CRC check must catch it.
        let n = good.len();
        good[n - 5] ^= 0x40;
        assert!(gunzip(&good).is_err());
        // Truncated stream.
        assert!(gunzip(&unhex(SHORT_GZ)[..10]).is_err());
    }

    #[test]
    fn raw_inflate_handles_truncation() {
        let gz = unhex(TEXT_GZ);
        assert!(inflate(&gz[10..gz.len() - 8]).is_ok());
        assert!(inflate(&gz[10..20]).is_err());
        assert!(inflate(&[0b111, 0, 0, 0]).is_err());
    }
}
