//! The VDSgram client: everything between a socket and the Telegram API.
//!
//! * [`transport`] - the MTProto wire formats (abridged, intermediate, full)
//!   and a blocking connection that speaks them;
//! * [`keyexchange`] - drives the Diffie-Hellman exchange of
//!   `vdsgram-mtproto` over a connection and restarts it when the server
//!   asks for a retry;
//! * [`engine`] - one datacenter connection: requests, answers, resends,
//!   salts and acknowledgements, without any I/O;
//! * [`net`] - ties the two together into a blocking [`Client`];
//! * [`api`] - typed calls of the Telegram API;
//! * [`updates`] - turns the many shapes of `Updates` into one list of
//!   events;
//! * [`dc`], [`store`] - datacenter addresses and auth key storage.
//!
//! The engine is sans-IO: it never reads a clock or a socket, which is what
//! makes it testable against a simulated server. [`Client`] owns the socket
//! and supplies the time.

#![forbid(unsafe_code)]

pub mod api;
pub mod dc;
pub mod engine;
pub mod error;
pub mod keyexchange;
pub mod net;
pub mod store;
pub mod transport;
pub mod updates;

pub use api::{AppInfo, LAYER};
pub use dc::{builtin_dcs, dcs_from_config, DcAddress, DcConfig};
pub use engine::{DcConnection, Incoming};
pub use error::{ClientError, RpcError, RpcErrorKind};
pub use keyexchange::{ExchangeOutput, KeyExchange};
pub use net::{system_now_ms, Client, ClientOptions};
pub use store::{AuthKeyStore, FileKeyStore, MemoryKeyStore};
pub use transport::{memory_pair, ByteStream, Connection, Frame, MemoryStream, TransportKind};
pub use updates::{parse_updates, ParsedUpdates, UpdateEvent};

#[cfg(test)]
mod tests;
