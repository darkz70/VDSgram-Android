//! An interactive preview of the VDSgram interface.
//!
//! The preview needs no network: a small demo backend answers the commands
//! of the interface with canned data, and [`html`] draws the view tree as a
//! web page. It exists to look at the interface on a desktop before it is
//! wired to a real client.
//!
//! ```text
//! vdsgram-preview html [--screen auth|chats|chat|settings] [--dark]
//! vdsgram-preview text [--screen ...] [--width 80]
//! vdsgram-preview serve [--port 8080]
//! ```

#![forbid(unsafe_code)]

pub mod demo;
pub mod html;
pub mod server;

#[cfg(test)]
mod tests;
