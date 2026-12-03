//! Writing TL values into a byte buffer.

use crate::object::TlObject;

/// Constructor id of `vector`.
pub const VECTOR_ID: u32 = 0x1cb5_c415;
/// Constructor id of `boolFalse`.
pub const BOOL_FALSE_ID: u32 = 0xbc79_9737;
/// Constructor id of `boolTrue`.
pub const BOOL_TRUE_ID: u32 = 0x9972_75b5;
/// Constructor id of the bare `true` type.
pub const TRUE_ID: u32 = 0x3fed_d339;

/// Appends TL encoded values to a `Vec<u8>`.
#[derive(Default, Clone, Debug)]
pub struct TlWriter {
    buf: Vec<u8>,
}

impl TlWriter {
    pub fn new() -> Self {
        TlWriter { buf: Vec::new() }
    }

    pub fn with_capacity(capacity: usize) -> Self {
        TlWriter { buf: Vec::with_capacity(capacity) }
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.buf
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    pub fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_i32(&mut self, v: i32) {
        self.write_u32(v as u32);
    }

    pub fn write_i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    pub fn write_f64(&mut self, v: f64) {
        self.buf.extend_from_slice(&v.to_bits().to_le_bytes());
    }

    /// Writes a raw 128-bit value (16 bytes, no length prefix).
    pub fn write_i128(&mut self, v: &[u8; 16]) {
        self.buf.extend_from_slice(v);
    }

    /// Writes a raw 256-bit value (32 bytes, no length prefix).
    pub fn write_i256(&mut self, v: &[u8; 32]) {
        self.buf.extend_from_slice(v);
    }

    pub fn write_raw(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// Writes a TL `bytes` value: length prefix, data, zero padding to a
    /// multiple of four bytes.
    pub fn write_bytes(&mut self, data: &[u8]) {
        let len = data.len();
        let header = if len <= 253 {
            self.buf.push(len as u8);
            1
        } else {
            self.buf.push(254);
            self.buf.extend_from_slice(&(len as u32).to_le_bytes()[..3]);
            4
        };
        self.buf.extend_from_slice(data);
        let written = header + len;
        for _ in 0..(4 - written % 4) % 4 {
            self.buf.push(0);
        }
    }

    /// Writes a TL `string` value (identical on the wire to `bytes`).
    pub fn write_string(&mut self, s: &str) {
        self.write_bytes(s.as_bytes());
    }

    /// Writes a boxed `Bool`.
    pub fn write_bool(&mut self, v: bool) {
        self.write_u32(if v { BOOL_TRUE_ID } else { BOOL_FALSE_ID });
    }

    /// Writes the `vector` header (constructor id and element count).
    pub fn write_vector_header(&mut self, len: usize) {
        self.write_u32(VECTOR_ID);
        self.write_u32(len as u32);
    }

    /// Writes a vector of boxed values.
    pub fn write_vector<T: TlObject>(&mut self, items: &[T]) {
        self.write_vector_header(items.len());
        for item in items {
            item.serialize(self);
        }
    }

    /// Writes a boxed object.
    pub fn write_object<T: TlObject>(&mut self, obj: &T) {
        obj.serialize(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitives_are_little_endian() {
        let mut w = TlWriter::new();
        w.write_u32(0x1234_5678);
        w.write_i32(-2);
        w.write_i64(0x0102_0304_0506_0708);
        w.write_f64(1.0);
        assert_eq!(
            w.as_bytes(),
            &[
                0x78, 0x56, 0x34, 0x12, 0xfe, 0xff, 0xff, 0xff, 0x08, 0x07, 0x06, 0x05, 0x04, 0x03,
                0x02, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xf0, 0x3f
            ]
        );
    }

    #[test]
    fn bytes_padding() {
        let mut w = TlWriter::new();
        w.write_bytes(&[]);
        assert_eq!(w.as_bytes(), &[0, 0, 0, 0]);
        let mut w = TlWriter::new();
        w.write_bytes(&[1, 2, 3]);
        assert_eq!(w.as_bytes(), &[3, 1, 2, 3]);
        let mut w = TlWriter::new();
        w.write_bytes(&[1, 2, 3, 4]);
        assert_eq!(w.as_bytes(), &[4, 1, 2, 3, 4, 0, 0, 0]);
        let mut w = TlWriter::new();
        w.write_bytes(&[1, 2, 3, 4, 5]);
        assert_eq!(w.as_bytes(), &[5, 1, 2, 3, 4, 5, 0, 0]);
        let mut w = TlWriter::new();
        w.write_bytes(&[0xab; 253]);
        assert_eq!(w.as_bytes().len(), 256);
        assert_eq!(w.as_bytes()[0], 253);
        let mut w = TlWriter::new();
        w.write_bytes(&[0xab; 254]);
        assert_eq!(&w.as_bytes()[..4], &[254, 254, 0, 0]);
        assert_eq!(w.as_bytes().len(), 4 + 254 + 2);
        let mut w = TlWriter::new();
        w.write_bytes(&[0xab; 256]);
        assert_eq!(&w.as_bytes()[..4], &[254, 0, 1, 0]);
        assert_eq!(w.as_bytes().len(), 260);
    }

    #[test]
    fn bool_and_vector_headers() {
        let mut w = TlWriter::new();
        w.write_bool(true);
        w.write_bool(false);
        assert_eq!(w.as_bytes(), &[0xb5, 0x75, 0x72, 0x99, 0x37, 0x97, 0x79, 0xbc]);
        let mut w = TlWriter::new();
        w.write_vector(&[1i32, 2, 3]);
        assert_eq!(
            w.as_bytes(),
            &[0x15, 0xc4, 0xb5, 0x1c, 3, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]
        );
    }
}
