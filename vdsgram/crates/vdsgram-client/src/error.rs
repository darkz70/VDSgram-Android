//! Errors of the client layer.

use std::fmt;
use std::io;

use vdsgram_mtproto::MtprotoError;
use vdsgram_tl::TlError;

/// An `rpc_error` answer of the server, with its message classified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RpcError {
    pub code: i32,
    pub message: String,
    pub kind: RpcErrorKind,
}

impl RpcError {
    pub fn new(code: i32, message: impl Into<String>) -> Self {
        let message = message.into();
        let kind = RpcErrorKind::parse(&message);
        RpcError { code, message, kind }
    }
}

impl fmt::Display for RpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "rpc error {}: {}", self.code, self.message)
    }
}

/// What an `rpc_error` means. The server communicates most of its errors as
/// a text with an optional numeric suffix, so they are classified here once.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RpcErrorKind {
    /// Too many requests: wait this many seconds.
    FloodWait(u32),
    /// The account belongs to another datacenter.
    PhoneMigrateTo(i32),
    NetworkMigrateTo(i32),
    UserMigrateTo(i32),
    /// The file is stored in another datacenter.
    FileMigrateTo(i32),
    PhoneCodeInvalid,
    PhoneCodeExpired,
    PhoneNumberInvalid,
    PhoneNumberBanned,
    /// Two step verification is on: `account.getPassword` and
    /// `auth.checkPassword` are needed.
    SessionPasswordNeeded,
    /// The auth key is not (or no longer) registered: the user has to sign
    /// in again.
    AuthKeyUnregistered,
    UserDeactivated,
    Other,
}

impl RpcErrorKind {
    fn parse(message: &str) -> Self {
        fn number(message: &str, prefix: &str) -> Option<i32> {
            message.strip_prefix(prefix)?.parse().ok()
        }
        fn seconds(message: &str, prefix: &str) -> Option<u32> {
            message.strip_prefix(prefix)?.parse().ok()
        }

        if let Some(wait) = seconds(message, "FLOOD_WAIT_")
            .or_else(|| seconds(message, "FLOOD_PREMIUM_WAIT_"))
        {
            return RpcErrorKind::FloodWait(wait);
        }
        if let Some(dc) = number(message, "PHONE_MIGRATE_") {
            return RpcErrorKind::PhoneMigrateTo(dc);
        }
        if let Some(dc) = number(message, "NETWORK_MIGRATE_") {
            return RpcErrorKind::NetworkMigrateTo(dc);
        }
        if let Some(dc) = number(message, "USER_MIGRATE_") {
            return RpcErrorKind::UserMigrateTo(dc);
        }
        if let Some(dc) = number(message, "FILE_MIGRATE_") {
            return RpcErrorKind::FileMigrateTo(dc);
        }
        match message {
            "PHONE_CODE_INVALID" => RpcErrorKind::PhoneCodeInvalid,
            "PHONE_CODE_EXPIRED" => RpcErrorKind::PhoneCodeExpired,
            "PHONE_NUMBER_INVALID" => RpcErrorKind::PhoneNumberInvalid,
            "PHONE_NUMBER_BANNED" => RpcErrorKind::PhoneNumberBanned,
            "SESSION_PASSWORD_NEEDED" => RpcErrorKind::SessionPasswordNeeded,
            "AUTH_KEY_UNREGISTERED" => RpcErrorKind::AuthKeyUnregistered,
            "USER_DEACTIVATED" => RpcErrorKind::UserDeactivated,
            _ => RpcErrorKind::Other,
        }
    }
}

/// Everything that can go wrong while talking to a datacenter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClientError {
    /// A socket or file system error.
    Io(String),
    /// A packet violated the transport's framing.
    Transport(&'static str),
    /// The connection was closed by the peer.
    Closed,
    /// Nothing arrived within the timeout.
    Timeout,
    /// The MTProto layer rejected something.
    Mtproto(MtprotoError),
    /// A TL object could not be parsed or serialized.
    Tl(TlError),
    /// The server answered with `rpc_error`.
    Rpc(RpcError),
    /// An encrypted message was needed but no auth key is known.
    NoAuthKey,
    /// The server did something the protocol does not allow.
    Protocol(&'static str),
    /// The operation is not possible in the current state.
    State(&'static str),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::Io(why) => write!(f, "I/O error: {}", why),
            ClientError::Transport(why) => write!(f, "transport error: {}", why),
            ClientError::Closed => write!(f, "the connection was closed"),
            ClientError::Timeout => write!(f, "the operation timed out"),
            ClientError::Mtproto(e) => write!(f, "{}", e),
            ClientError::Tl(e) => write!(f, "TL error: {}", e),
            ClientError::Rpc(e) => write!(f, "{}", e),
            ClientError::NoAuthKey => write!(f, "no auth key for this datacenter"),
            ClientError::Protocol(why) => write!(f, "protocol error: {}", why),
            ClientError::State(why) => write!(f, "invalid state: {}", why),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<io::Error> for ClientError {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => ClientError::Timeout,
            io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::BrokenPipe => ClientError::Closed,
            _ => ClientError::Io(e.to_string()),
        }
    }
}

impl From<MtprotoError> for ClientError {
    fn from(e: MtprotoError) -> Self {
        ClientError::Mtproto(e)
    }
}

impl From<TlError> for ClientError {
    fn from(e: TlError) -> Self {
        ClientError::Tl(e)
    }
}

impl From<RpcError> for ClientError {
    fn from(e: RpcError) -> Self {
        ClientError::Rpc(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpc_error_messages_are_classified() {
        assert_eq!(RpcError::new(420, "FLOOD_WAIT_17").kind, RpcErrorKind::FloodWait(17));
        assert_eq!(RpcError::new(420, "FLOOD_PREMIUM_WAIT_3").kind, RpcErrorKind::FloodWait(3));
        assert_eq!(RpcError::new(303, "PHONE_MIGRATE_2").kind, RpcErrorKind::PhoneMigrateTo(2));
        assert_eq!(RpcError::new(303, "NETWORK_MIGRATE_4").kind, RpcErrorKind::NetworkMigrateTo(4));
        assert_eq!(RpcError::new(303, "USER_MIGRATE_5").kind, RpcErrorKind::UserMigrateTo(5));
        assert_eq!(RpcError::new(303, "FILE_MIGRATE_3").kind, RpcErrorKind::FileMigrateTo(3));
        assert_eq!(RpcError::new(400, "PHONE_CODE_INVALID").kind, RpcErrorKind::PhoneCodeInvalid);
        assert_eq!(RpcError::new(400, "PHONE_CODE_EXPIRED").kind, RpcErrorKind::PhoneCodeExpired);
        assert_eq!(RpcError::new(400, "PHONE_NUMBER_INVALID").kind, RpcErrorKind::PhoneNumberInvalid);
        assert_eq!(RpcError::new(400, "PHONE_NUMBER_BANNED").kind, RpcErrorKind::PhoneNumberBanned);
        assert_eq!(RpcError::new(401, "SESSION_PASSWORD_NEEDED").kind, RpcErrorKind::SessionPasswordNeeded);
        assert_eq!(RpcError::new(401, "AUTH_KEY_UNREGISTERED").kind, RpcErrorKind::AuthKeyUnregistered);
        assert_eq!(RpcError::new(401, "USER_DEACTIVATED").kind, RpcErrorKind::UserDeactivated);
        assert_eq!(RpcError::new(400, "PEER_ID_INVALID").kind, RpcErrorKind::Other);
        // A suffix that is not a number is not a migration.
        assert_eq!(RpcError::new(303, "PHONE_MIGRATE_X").kind, RpcErrorKind::Other);
        assert_eq!(RpcError::new(420, "FLOOD_WAIT_").kind, RpcErrorKind::Other);
    }

    #[test]
    fn io_errors_map_to_client_errors() {
        let timeout: ClientError = io::Error::new(io::ErrorKind::WouldBlock, "x").into();
        assert_eq!(timeout, ClientError::Timeout);
        let closed: ClientError = io::Error::new(io::ErrorKind::ConnectionReset, "x").into();
        assert_eq!(closed, ClientError::Closed);
        let other: ClientError = io::Error::new(io::ErrorKind::PermissionDenied, "denied").into();
        assert_eq!(other, ClientError::Io("denied".to_string()));
    }
}
