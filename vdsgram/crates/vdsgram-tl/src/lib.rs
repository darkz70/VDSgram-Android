//! TL (Type Language) serialization runtime for VDSgram.
//!
//! This crate contains the hand written part of the TL layer: the byte level
//! reader and writer, the traits implemented by generated types, and a gzip
//! decoder for `gzip_packed` payloads. The Telegram API schema itself is
//! turned into Rust by `vdsgram-tlgen` and lives in `vdsgram-api`.

#![forbid(unsafe_code)]

pub mod error;
pub mod gzip;
pub mod object;
pub mod reader;
pub mod writer;

pub use error::TlError;
pub use object::{to_bytes, Encodable, Request, TlObject};
pub use reader::TlReader;
pub use writer::{
    TlWriter, BOOL_FALSE_ID, BOOL_TRUE_ID, TRUE_ID, VECTOR_ID,
};
