//! The grammers network engine of the stock Telegram for Android client.
//!
//! The stock client keeps its own UI, storage and TL schema. This library
//! replaces only the engine below its `ConnectionsManager`: grammers performs
//! the transport encryption, the authorization-key negotiation and the MTProto
//! framing, and the client's serialized request bodies and the raw answers are
//! passed through untouched.
//!
//! The engine is loaded only when the host asks for it
//! (`VdsgramEngine.isAvailable()`); otherwise the stock library is used.
//!
//! Sessions are never shared with the high-level VDSgram client: the engine
//! keeps its own database in the app's private storage.

pub mod engine;
mod jni;
pub mod tgnet;

pub use engine::Engine;

/// The version of this engine, shown in the host's settings for support.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
