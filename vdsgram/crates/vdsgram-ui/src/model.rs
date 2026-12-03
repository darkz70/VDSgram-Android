//! What the interface shows: peers, chats, messages and users.

use std::fmt;

use crate::text::FormattedText;
use crate::time;

/// The kind of a peer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PeerKind {
    User,
    Chat,
    Channel,
}

/// A user, a basic group or a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PeerId {
    pub kind: PeerKind,
    pub id: i64,
}

impl PeerId {
    pub const fn user(id: i64) -> Self {
        PeerId { kind: PeerKind::User, id }
    }

    pub const fn chat(id: i64) -> Self {
        PeerId { kind: PeerKind::Chat, id }
    }

    pub const fn channel(id: i64) -> Self {
        PeerId { kind: PeerKind::Channel, id }
    }

    /// Parses `u123`, `c456`, `ch789`, or a bare number (a user).
    pub fn parse(text: &str) -> Option<PeerId> {
        let text = text.trim();
        if let Some(id) = text.strip_prefix("ch") {
            return Some(PeerId::channel(id.parse().ok()?));
        }
        if let Some(id) = text.strip_prefix('u') {
            return Some(PeerId::user(id.parse().ok()?));
        }
        if let Some(id) = text.strip_prefix('c') {
            return Some(PeerId::chat(id.parse().ok()?));
        }
        Some(PeerId::user(text.parse().ok()?))
    }
}

impl fmt::Display for PeerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            PeerKind::User => write!(f, "u{}", self.id),
            PeerKind::Chat => write!(f, "c{}", self.id),
            PeerKind::Channel => write!(f, "ch{}", self.id),
        }
    }
}

/// What a chat is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatKind {
    Private,
    Bot,
    Group,
    Channel,
}

impl ChatKind {
    pub fn name(self) -> &'static str {
        match self {
            ChatKind::Private => "private",
            ChatKind::Bot => "bot",
            ChatKind::Group => "group",
            ChatKind::Channel => "channel",
        }
    }

    pub fn parse(name: &str) -> Option<ChatKind> {
        Some(match name {
            "private" => ChatKind::Private,
            "bot" => ChatKind::Bot,
            "group" => ChatKind::Group,
            "channel" => ChatKind::Channel,
            _ => return None,
        })
    }

    /// Whether messages of a chat show the name of their sender.
    pub fn shows_senders(self) -> bool {
        matches!(self, ChatKind::Group | ChatKind::Channel)
    }
}

/// How far an outgoing message got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageStatus {
    Sending,
    Sent,
    Read,
    Failed,
}

impl MessageStatus {
    pub fn name(self) -> &'static str {
        match self {
            MessageStatus::Sending => "sending",
            MessageStatus::Sent => "sent",
            MessageStatus::Read => "read",
            MessageStatus::Failed => "failed",
        }
    }

    pub fn parse(name: &str) -> Option<MessageStatus> {
        Some(match name {
            "sending" => MessageStatus::Sending,
            "sent" => MessageStatus::Sent,
            "read" => MessageStatus::Read,
            "failed" => MessageStatus::Failed,
            _ => return None,
        })
    }

    /// The mark the interface shows next to an outgoing message.
    pub fn mark(self) -> &'static str {
        match self {
            MessageStatus::Sending => "…",
            MessageStatus::Sent => "✓",
            MessageStatus::Read => "✓✓",
            MessageStatus::Failed => "!",
        }
    }
}

/// Something that is not text.
#[derive(Clone, Debug, PartialEq)]
pub enum Attachment {
    Photo { width: u32, height: u32, caption: Option<FormattedText> },
    Video { duration: u32, width: u32, height: u32 },
    Voice { duration: u32 },
    Sticker { emoji: String },
    File { name: String, size: u64 },
    Contact { name: String, phone: String },
    Location { latitude: f64, longitude: f64 },
    Poll { question: String },
    /// A kind of attachment this client does not know.
    Unsupported { name: String },
}

impl Attachment {
    /// The one line description of the attachment.
    pub fn preview(&self) -> String {
        match self {
            Attachment::Photo { .. } => "Photo".to_string(),
            Attachment::Video { duration, .. } => {
                format!("Video ({})", time::format_duration(*duration))
            }
            Attachment::Voice { duration } => {
                format!("Voice message ({})", time::format_duration(*duration))
            }
            Attachment::Sticker { emoji } => format!("Sticker {}", emoji),
            Attachment::File { name, size } => {
                format!("File: {} ({})", name, time::format_size(*size))
            }
            Attachment::Contact { name, .. } => format!("Contact: {}", name),
            Attachment::Location { .. } => "Location".to_string(),
            Attachment::Poll { question } => format!("Poll: {}", question),
            Attachment::Unsupported { name } => format!("Unsupported: {}", name),
        }
    }
}

/// One message of a chat.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    /// The id the server assigned; 0 while the message is only local.
    pub id: i32,
    /// The id of the optimistic copy, for messages that are being sent.
    pub local_id: i64,
    pub peer: PeerId,
    pub from_id: Option<i64>,
    pub from_name: Option<String>,
    pub text: FormattedText,
    pub date: i32,
    pub edit_date: Option<i32>,
    pub out: bool,
    pub status: MessageStatus,
    pub reply_to: Option<i32>,
    pub attachment: Option<Attachment>,
    pub forward_from: Option<String>,
}

/// The last message of a chat, as the chat list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessagePreview {
    pub text: String,
    pub date: i32,
    pub out: bool,
    pub status: MessageStatus,
    pub sender: Option<String>,
}

/// One entry of the chat list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chat {
    pub peer: PeerId,
    pub title: String,
    pub kind: ChatKind,
    pub last_message: Option<MessagePreview>,
    pub unread: i32,
    pub pinned: bool,
    pub muted: bool,
    pub online: Option<bool>,
    pub members: Option<i32>,
}

/// A user of the account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub id: i64,
    pub first_name: String,
    pub last_name: String,
    pub username: Option<String>,
    pub phone: Option<String>,
    pub bot: bool,
    pub online: Option<bool>,
}

impl User {
    pub fn display_name(&self) -> String {
        let name = format!("{} {}", self.first_name, self.last_name);
        let name = name.trim();
        if name.is_empty() {
            format!("User {}", self.id)
        } else {
            name.to_string()
        }
    }
}
