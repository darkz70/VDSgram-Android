//! VDSgram for the terminal.
//!
//! The client is a thin shell around the pieces that already exist: the
//! state and the text renderer of `vdsgram-ui`, and the runtime and the
//! backend of `vdsgram-android`. Every command applies actions to the
//! state, lets the runtime carry them out and prints the screen.
//!
//! ```text
//! vdsgram [options] auth | chats | history <peer> | send <peer> <text>
//!         | read <peer> | logout | repl | help | version
//! ```

#![forbid(unsafe_code)]

pub mod app;
pub mod options;
pub mod repl;

/// The version of the client.
pub const VERSION: &str = match option_env!("CARGO_PKG_VERSION") {
    Some(version) => version,
    None => "0.1.0",
};

#[cfg(test)]
mod tests;
