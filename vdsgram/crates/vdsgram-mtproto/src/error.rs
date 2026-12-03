//! Errors produced by the MTProto layer.

use std::fmt;

use vdsgram_tl::TlError;

/// Everything that can go wrong while speaking MTProto.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MtprotoError {
    /// The TL layer could not parse or serialize a message.
    Tl(TlError),
    /// `pq` could not be split into two primes.
    FactorizationFailed,
    /// The server offered no RSA key that this client knows.
    NoKnownRsaKey,
    /// The inner data does not fit into one RSA block.
    RsaMessageTooLong { len: usize, max: usize },
    /// The RSA padding could not be produced (should never happen).
    RsaPaddingFailed,
    /// The server's answer was malformed.
    InvalidServerAnswer(&'static str),
    /// A nonce in the server's answer does not match the one we sent.
    NonceMismatch,
    /// The server's Diffie-Hellman prime or generator is not acceptable.
    BadPrime,
    /// The server's `g_a` is out of range.
    BadGaGb,
    /// The server asked to retry the exchange (`dh_gen_retry`).
    ServerDhRetry,
    /// The server rejected the exchange (`dh_gen_fail`).
    ServerDhFailed,
    /// An encrypted message is malformed or was not encrypted with our key.
    DecryptionFailed(&'static str),
    /// A container or a message header is malformed.
    InvalidMessage(&'static str),
}

impl fmt::Display for MtprotoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MtprotoError::Tl(e) => write!(f, "TL error: {}", e),
            MtprotoError::FactorizationFailed => write!(f, "cannot factorize pq"),
            MtprotoError::NoKnownRsaKey => write!(f, "the server offered no known RSA key"),
            MtprotoError::RsaMessageTooLong { len, max } => {
                write!(f, "RSA inner data of {} bytes exceeds {} bytes", len, max)
            }
            MtprotoError::RsaPaddingFailed => write!(f, "cannot build RSA padding"),
            MtprotoError::InvalidServerAnswer(why) => write!(f, "invalid server answer: {}", why),
            MtprotoError::NonceMismatch => write!(f, "server nonce mismatch"),
            MtprotoError::BadPrime => write!(f, "the server sent an unacceptable DH prime"),
            MtprotoError::BadGaGb => write!(f, "the server sent an unacceptable g_a"),
            MtprotoError::ServerDhRetry => write!(f, "the server asked to retry the DH exchange"),
            MtprotoError::ServerDhFailed => write!(f, "the server rejected the DH exchange"),
            MtprotoError::DecryptionFailed(why) => write!(f, "cannot decrypt message: {}", why),
            MtprotoError::InvalidMessage(why) => write!(f, "invalid message: {}", why),
        }
    }
}

impl std::error::Error for MtprotoError {}

impl From<TlError> for MtprotoError {
    fn from(e: TlError) -> Self {
        MtprotoError::Tl(e)
    }
}
