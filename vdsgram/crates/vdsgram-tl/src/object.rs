//! Traits implemented by the generated Telegram API types.

use crate::error::TlError;
use crate::reader::TlReader;
use crate::writer::{TlWriter, BOOL_FALSE_ID, BOOL_TRUE_ID, VECTOR_ID};

/// A TL value that can be written: its constructor id followed by its
/// fields. Implemented by every constructor and every request.
pub trait Encodable {
    /// The constructor id of this value.
    fn constructor_id(&self) -> u32;

    /// Writes the boxed representation (constructor id followed by fields).
    fn serialize(&self, w: &mut TlWriter);
}

/// A boxed TL value that can also be read back. Implemented by every
/// constructor, by the abstract type enums and by the primitive types.
pub trait TlObject: Encodable + Sized {
    /// Reads a boxed representation.
    fn deserialize(r: &mut TlReader) -> Result<Self, TlError>;
}

/// A TL function (an API request) together with the type of its result.
pub trait Request: Encodable {
    type Result: TlObject;
}

/// Writes any [`Encodable`] into a fresh buffer.
pub fn to_bytes<T: Encodable + ?Sized>(value: &T) -> Vec<u8> {
    let mut w = TlWriter::new();
    value.serialize(&mut w);
    w.into_bytes()
}

// The primitive TL types are not boxed, so they have no constructor id; they
// report 0 and are only used through the typed reader/writer methods (and as
// vector elements).

macro_rules! impl_primitive {
    ($ty:ty, $write:ident, $read:ident) => {
        impl Encodable for $ty {
            fn constructor_id(&self) -> u32 {
                0
            }
            fn serialize(&self, w: &mut TlWriter) {
                w.$write(*self);
            }
        }

        impl TlObject for $ty {
            fn deserialize(r: &mut TlReader) -> Result<Self, TlError> {
                r.$read()
            }
        }
    };
}

impl_primitive!(i32, write_i32, read_i32);
impl_primitive!(i64, write_i64, read_i64);
impl_primitive!(f64, write_f64, read_f64);

/// TL `string`.
impl Encodable for String {
    fn constructor_id(&self) -> u32 {
        0
    }
    fn serialize(&self, w: &mut TlWriter) {
        w.write_string(self);
    }
}

impl TlObject for String {
    fn deserialize(r: &mut TlReader) -> Result<Self, TlError> {
        r.read_string()
    }
}

/// TL `bytes`.
impl Encodable for Vec<u8> {
    fn constructor_id(&self) -> u32 {
        0
    }
    fn serialize(&self, w: &mut TlWriter) {
        w.write_bytes(self);
    }
}

impl TlObject for Vec<u8> {
    fn deserialize(r: &mut TlReader) -> Result<Self, TlError> {
        r.read_bytes()
    }
}

/// TL `Bool` (boxed: `boolTrue` / `boolFalse`).
impl Encodable for bool {
    fn constructor_id(&self) -> u32 {
        if *self {
            BOOL_TRUE_ID
        } else {
            BOOL_FALSE_ID
        }
    }
    fn serialize(&self, w: &mut TlWriter) {
        w.write_bool(*self);
    }
}

impl TlObject for bool {
    fn deserialize(r: &mut TlReader) -> Result<Self, TlError> {
        r.read_bool()
    }
}

impl<T: TlObject> Encodable for Box<T> {
    fn constructor_id(&self) -> u32 {
        (**self).constructor_id()
    }
    fn serialize(&self, w: &mut TlWriter) {
        (**self).serialize(w);
    }
}

impl<T: TlObject> TlObject for Box<T> {
    fn deserialize(r: &mut TlReader) -> Result<Self, TlError> {
        Ok(Box::new(T::deserialize(r)?))
    }
}

/// A TL `vector` of boxed values. `Vec<u8>` is the separate TL `bytes` type,
/// which is why `u8` deliberately has no `TlObject` impl.
impl<T: TlObject> Encodable for Vec<T> {
    fn constructor_id(&self) -> u32 {
        VECTOR_ID
    }
    fn serialize(&self, w: &mut TlWriter) {
        w.write_vector(self);
    }
}

impl<T: TlObject> TlObject for Vec<T> {
    fn deserialize(r: &mut TlReader) -> Result<Self, TlError> {
        r.read_vector()
    }
}

/// TL `int256`.
impl Encodable for [u8; 32] {
    fn constructor_id(&self) -> u32 {
        0
    }
    fn serialize(&self, w: &mut TlWriter) {
        w.write_i256(self);
    }
}

impl TlObject for [u8; 32] {
    fn deserialize(r: &mut TlReader) -> Result<Self, TlError> {
        r.read_i256()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primitives_round_trip() {
        let values: Vec<Box<dyn Encodable>> = vec![
            Box::new(7i32),
            Box::new(-7i64),
            Box::new(1.5f64),
            Box::new("строка".to_string()),
            Box::new(vec![1u8, 2, 3]),
            Box::new(true),
        ];
        for v in &values {
            let bytes = to_bytes(v.as_ref());
            let mut r = TlReader::new(&bytes);
            match v.constructor_id() {
                0 => {}
                id => assert_eq!(r.read_u32().unwrap(), id),
            }
        }
        assert_eq!(to_bytes(&true), vec![0xb5, 0x75, 0x72, 0x99]);
        assert_eq!(to_bytes(&Box::new(1i32)), vec![1, 0, 0, 0]);
    }

    #[test]
    fn vectors_and_int256_round_trip() {
        let values = vec![1i64, -2, 3];
        let bytes = to_bytes(&values);
        assert_eq!(
            bytes,
            vec![
                0x15, 0xc4, 0xb5, 0x1c, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0xfe, 0xff, 0xff, 0xff,
                0xff, 0xff, 0xff, 0xff, 3, 0, 0, 0, 0, 0, 0, 0
            ]
        );
        assert_eq!(Vec::<i64>::deserialize(&mut TlReader::new(&bytes)).unwrap(), values);
        assert_eq!(Vec::<i64>::new().constructor_id(), VECTOR_ID);
        // An empty vector still has its header.
        assert_eq!(to_bytes(&Vec::<String>::new()), vec![0x15, 0xc4, 0xb5, 0x1c, 0, 0, 0, 0]);

        let hash = [7u8; 32];
        let bytes = to_bytes(&hash);
        assert_eq!(bytes.len(), 32);
        assert_eq!(<[u8; 32]>::deserialize(&mut TlReader::new(&bytes)).unwrap(), hash);

        // `Vec<u8>` is TL bytes, not a vector.
        assert_eq!(to_bytes(&vec![1u8, 2, 3]), vec![3, 1, 2, 3]);
    }
}
