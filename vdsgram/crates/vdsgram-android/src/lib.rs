//! The JNI bridge between the VDSgram client and the Android app.
//!
//! The crate is built as `libvdsgram.so` and is loaded by
//! `org.vdsgram.bridge.VdsgramNative`. It ties three things together:
//!
//! * [`convert`] translates the objects of the Telegram API into the small
//!   model of the interface;
//! * [`backend`] is what the interface needs from a client, and the client
//!   that talks to a datacenter;
//! * [`runtime`] applies the actions of the user to the state of the
//!   interface, carries out the commands they produce and feeds the
//!   events of the client back.
//!
//! [`session`] runs a runtime on a worker thread; [`jni`] is the thin
//! layer the Java side calls. Nothing here knows about Android views: the
//! interface is handed over as the JSON view tree of `vdsgram-ui`.

#![deny(unsafe_code)]

pub mod backend;
pub mod config;
pub mod convert;
pub mod jni;
pub mod grammers_worker;
pub mod runtime;
pub mod session;

pub use backend::{Backend, ClientBackend};
pub use config::Config;
pub use runtime::{Runtime, Shared};
pub use session::{Job, Session};

/// The client the bridge is built on, for hosts that need its types.
pub use vdsgram_client;

#[cfg(test)]
mod tests;
