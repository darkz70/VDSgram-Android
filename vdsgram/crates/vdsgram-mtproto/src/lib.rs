//! MTProto 2.0 for VDSgram.
//!
//! This crate implements the protocol that carries the Telegram API:
//!
//! * [`handshake`] - the Diffie-Hellman key exchange that creates an auth key;
//! * [`message`] - `msg_key` derivation, encryption, containers and the
//!   unencrypted envelope;
//! * [`session`] - salts, message ids, sequence numbers and acknowledgements;
//! * [`tl`] - the hand written TL types of the protocol;
//! * [`rsa`], [`dh`], [`pq`], [`keys`] - the number theory and the server
//!   keys the exchange is built on.
//!
//! Everything here is sans-IO: no sockets, no clocks, no global state. The
//! transport layer (`vdsgram-client`) owns the connections and supplies the
//! current time and random bytes.

#![forbid(unsafe_code)]

pub mod dh;
pub mod error;
pub mod handshake;
pub mod keys;
pub mod message;
pub mod pq;
pub mod rsa;
pub mod session;
pub mod tl;

pub use dh::AUTH_KEY_LEN;
pub use error::MtprotoError;
pub use handshake::{
    BindTempAuthKey, Handshake, HandshakeOutput, HandshakeResult, HandshakeType,
    TEMP_AUTH_KEY_EXPIRE_TIME,
};
pub use keys::{builtin_keys, prod_key, test_key};
pub use message::{
    decode_unencrypted, encode_unencrypted, AuthKey, Direction, IncomingMessage,
    OutgoingMessage, PlainMessage,
};
pub use rsa::{RsaPrivateKey, RsaPublicKey};
pub use session::{DecryptedPayload, ServerEvent, Session};
pub use tl::FutureSalt;
