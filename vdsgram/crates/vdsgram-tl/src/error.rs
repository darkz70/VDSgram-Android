//! Errors produced while reading or decoding TL data.

use core::fmt;

/// A TL decoding error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TlError {
    /// The input ended before the value was complete.
    UnexpectedEof,
    /// A boxed value had a different constructor id than expected.
    UnexpectedConstructor { expected: u32, found: u32 },
    /// A constructor id that is not part of the generated schema.
    UnknownConstructor(u32),
    /// A `string` field was not valid UTF-8.
    InvalidUtf8,
    /// A length prefix was malformed (for example the reserved 255 byte).
    InvalidLength(u8),
    /// Compressed (`gzip_packed`) data could not be decoded.
    InvalidGzip(&'static str),
    /// A field-specific failure reported by generated code.
    Custom(&'static str),
}

impl fmt::Display for TlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TlError::UnexpectedEof => write!(f, "unexpected end of TL data"),
            TlError::UnexpectedConstructor { expected, found } => write!(
                f,
                "unexpected constructor id {:#010x}, expected {:#010x}",
                found, expected
            ),
            TlError::UnknownConstructor(id) => write!(f, "unknown constructor id {:#010x}", id),
            TlError::InvalidUtf8 => write!(f, "TL string is not valid UTF-8"),
            TlError::InvalidLength(b) => write!(f, "invalid TL bytes length prefix {}", b),
            TlError::InvalidGzip(why) => write!(f, "invalid gzip data: {}", why),
            TlError::Custom(why) => write!(f, "{}", why),
        }
    }
}

impl std::error::Error for TlError {}
