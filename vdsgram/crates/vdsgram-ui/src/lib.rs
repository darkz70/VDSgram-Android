//! The user interface of VDSgram, independent of any platform.
//!
//! The crate has no dependencies and does no I/O. It holds
//!
//! * [`model`] - what the interface shows: chats, messages, users;
//! * [`event`] - the [`Action`]s of the user, the [`Event`]s of the client
//!   and the [`Command`]s the client has to carry out;
//! * [`state`] - [`AppState`], the reducer that turns both into the next
//!   state;
//! * [`node`] and [`view`] - the view tree, a plain description of the
//!   screen that a platform renders (Android views, a terminal, HTML);
//! * [`render`] - a text renderer for terminals;
//! * [`json`] and [`protocol`] - the JSON form of all of the above, which
//!   crosses the JNI boundary.
//!
//! Everything is a pure function of the state, which is what makes the
//! interface testable without a device.

#![forbid(unsafe_code)]

pub mod event;
pub mod json;
pub mod model;
pub mod node;
pub mod protocol;
pub mod render;
pub mod state;
pub mod text;
pub mod theme;
pub mod time;
pub mod view;

pub use event::{Action, Command, ConnectionState, Event};
pub use json::{Json, JsonError};
pub use model::{
    Attachment, Chat, ChatKind, Message, MessagePreview, MessageStatus, PeerId, PeerKind, User,
};
pub use node::{Align, Edges, FontWeight, Justify, Node, Size, Style};
pub use protocol::{
    action_from_json, action_to_json, command_to_json, event_from_json, event_to_json,
    node_to_json,
};
pub use render::{render_text, TextOptions};
pub use state::{AppState, AuthStep, Screen, Toast, Typing};
pub use text::{Entity, EntityKind, FormattedText, Span, SpanStyle};
pub use theme::{avatar_color, Color, Theme};
pub use time::DateTime;
pub use view::view;

#[cfg(test)]
mod tests;
