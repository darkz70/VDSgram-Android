//! Reading TL values from a byte slice.

use crate::error::TlError;
use crate::object::TlObject;
use crate::writer::{BOOL_FALSE_ID, BOOL_TRUE_ID, VECTOR_ID};

/// Decodes TL values from a byte slice.
#[derive(Clone, Debug)]
pub struct TlReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> TlReader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        TlReader { buf, pos: 0 }
    }

    /// Current offset from the start of the input.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Number of bytes left.
    pub fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }

    pub fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    /// Borrows the unread part of the input without consuming it.
    pub fn peek_rest(&self) -> &'a [u8] {
        &self.buf[self.pos..]
    }

    /// Consumes and returns exactly `n` bytes.
    pub fn read_exact(&mut self, n: usize) -> Result<&'a [u8], TlError> {
        if self.remaining() < n {
            return Err(TlError::UnexpectedEof);
        }
        let out = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    pub fn skip(&mut self, n: usize) -> Result<(), TlError> {
        self.read_exact(n).map(|_| ())
    }

    pub fn read_u8(&mut self) -> Result<u8, TlError> {
        Ok(self.read_exact(1)?[0])
    }

    pub fn read_u32(&mut self) -> Result<u32, TlError> {
        let b = self.read_exact(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_i32(&mut self) -> Result<i32, TlError> {
        Ok(self.read_u32()? as i32)
    }

    pub fn read_i64(&mut self) -> Result<i64, TlError> {
        let b = self.read_exact(8)?;
        Ok(i64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]))
    }

    pub fn read_f64(&mut self) -> Result<f64, TlError> {
        Ok(f64::from_bits(self.read_u64()?))
    }

    pub fn read_u64(&mut self) -> Result<u64, TlError> {
        Ok(self.read_i64()? as u64)
    }

    /// Reads a raw 128-bit value.
    pub fn read_i128(&mut self) -> Result<[u8; 16], TlError> {
        let b = self.read_exact(16)?;
        let mut out = [0u8; 16];
        out.copy_from_slice(b);
        Ok(out)
    }

    /// Reads a raw 256-bit value.
    pub fn read_i256(&mut self) -> Result<[u8; 32], TlError> {
        let b = self.read_exact(32)?;
        let mut out = [0u8; 32];
        out.copy_from_slice(b);
        Ok(out)
    }

    /// Reads a TL `bytes` value.
    pub fn read_bytes(&mut self) -> Result<Vec<u8>, TlError> {
        let first = self.read_u8()?;
        let (len, header) = if first <= 253 {
            (first as usize, 1usize)
        } else if first == 254 {
            let b = self.read_exact(3)?;
            (u32::from_le_bytes([b[0], b[1], b[2], 0]) as usize, 4usize)
        } else {
            return Err(TlError::InvalidLength(first));
        };
        let data = self.read_exact(len)?.to_vec();
        let pad = (4 - (header + len) % 4) % 4;
        self.skip(pad)?;
        Ok(data)
    }

    /// Reads a TL `string` value.
    pub fn read_string(&mut self) -> Result<String, TlError> {
        let bytes = self.read_bytes()?;
        String::from_utf8(bytes).map_err(|_| TlError::InvalidUtf8)
    }

    /// Reads a boxed `Bool`.
    pub fn read_bool(&mut self) -> Result<bool, TlError> {
        match self.read_u32()? {
            BOOL_TRUE_ID => Ok(true),
            BOOL_FALSE_ID => Ok(false),
            other => Err(TlError::UnexpectedConstructor { expected: BOOL_TRUE_ID, found: other }),
        }
    }

    /// Reads a constructor id without interpreting it.
    pub fn read_constructor_id(&mut self) -> Result<u32, TlError> {
        self.read_u32()
    }

    /// Reads a boxed object.
    pub fn read_object<T: TlObject>(&mut self) -> Result<T, TlError> {
        T::deserialize(self)
    }

    /// Reads a vector of boxed values.
    pub fn read_vector<T: TlObject>(&mut self) -> Result<Vec<T>, TlError> {
        let id = self.read_u32()?;
        if id != VECTOR_ID {
            return Err(TlError::UnexpectedConstructor { expected: VECTOR_ID, found: id });
        }
        let len = self.read_u32()? as usize;
        // Guard against absurd lengths before allocating: every element needs
        // at least one byte.
        if len > self.remaining() {
            return Err(TlError::UnexpectedEof);
        }
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(T::deserialize(self)?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writer::TlWriter;

    #[test]
    fn primitives_round_trip() {
        let mut w = TlWriter::new();
        w.write_i32(-7);
        w.write_i64(i64::MIN);
        w.write_f64(-2.5);
        w.write_i128(&[1u8; 16]);
        w.write_i256(&[2u8; 32]);
        w.write_bytes(b"abc");
        w.write_string("привет");
        w.write_bool(true);
        let bytes = w.into_bytes();

        let mut r = TlReader::new(&bytes);
        assert_eq!(r.read_i32().unwrap(), -7);
        assert_eq!(r.read_i64().unwrap(), i64::MIN);
        assert_eq!(r.read_f64().unwrap(), -2.5);
        assert_eq!(r.read_i128().unwrap(), [1u8; 16]);
        assert_eq!(r.read_i256().unwrap(), [2u8; 32]);
        assert_eq!(r.read_bytes().unwrap(), b"abc");
        assert_eq!(r.read_string().unwrap(), "привет");
        assert!(r.read_bool().unwrap());
        assert!(r.is_empty());
    }

    #[test]
    fn eof_is_reported() {
        let mut r = TlReader::new(&[1, 2, 3]);
        assert_eq!(r.read_u32(), Err(TlError::UnexpectedEof));
        assert_eq!(r.position(), 0);
        let mut r = TlReader::new(&[3, 1, 2]);
        assert_eq!(r.read_bytes(), Err(TlError::UnexpectedEof));
    }

    #[test]
    fn invalid_length_prefix() {
        let mut r = TlReader::new(&[255, 0, 0, 0]);
        assert_eq!(r.read_bytes(), Err(TlError::InvalidLength(255)));
    }

    #[test]
    fn invalid_utf8() {
        let mut r = TlReader::new(&[2, 0xff, 0xfe, 0, 0]);
        assert_eq!(r.read_string(), Err(TlError::InvalidUtf8));
    }

    #[test]
    fn unexpected_bool() {
        let mut r = TlReader::new(&[0, 0, 0, 0]);
        assert!(matches!(r.read_bool(), Err(TlError::UnexpectedConstructor { .. })));
    }

    #[test]
    fn vector_round_trip_and_guards() {
        let mut w = TlWriter::new();
        w.write_vector(&[10i64, -20, 30]);
        let bytes = w.into_bytes();
        let mut r = TlReader::new(&bytes);
        assert_eq!(r.read_vector::<i64>().unwrap(), vec![10, -20, 30]);

        // A vector header claiming more elements than there are bytes must
        // fail instead of allocating gigabytes.
        let mut r = TlReader::new(&[0x15, 0xc4, 0xb5, 0x1c, 0xff, 0xff, 0xff, 0x7f]);
        assert_eq!(r.read_vector::<i32>(), Err(TlError::UnexpectedEof));

        // Wrong constructor id.
        let mut r = TlReader::new(&[0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(matches!(r.read_vector::<i32>(), Err(TlError::UnexpectedConstructor { .. })));
    }

    #[test]
    fn long_bytes_round_trip() {
        for len in [0usize, 1, 3, 4, 5, 253, 254, 255, 256, 1000] {
            let data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let mut w = TlWriter::new();
            w.write_bytes(&data);
            assert_eq!(w.len() % 4, 0, "len {}", len);
            let bytes = w.into_bytes();
            let mut r = TlReader::new(&bytes);
            assert_eq!(r.read_bytes().unwrap(), data, "len {}", len);
            assert!(r.is_empty(), "len {}", len);
        }
    }
}
