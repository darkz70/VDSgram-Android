//! What happens: the actions of the user, the events of the client and the
//! commands the client has to carry out.

use crate::model::{Chat, Message, PeerId, User};

/// How far the connection got.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    /// Nothing was started yet.
    Idle,
    /// The socket is opening.
    Connecting,
    /// The key exchange is running.
    Handshaking,
    /// The session is encrypted and usable.
    Ready,
    /// The client catches up with the updates it missed.
    Updating,
    /// The connection is gone.
    Disconnected,
}

impl ConnectionState {
    pub fn name(self) -> &'static str {
        match self {
            ConnectionState::Idle => "idle",
            ConnectionState::Connecting => "connecting",
            ConnectionState::Handshaking => "handshaking",
            ConnectionState::Ready => "ready",
            ConnectionState::Updating => "updating",
            ConnectionState::Disconnected => "disconnected",
        }
    }

    pub fn parse(name: &str) -> Option<ConnectionState> {
        Some(match name {
            "idle" => ConnectionState::Idle,
            "connecting" => ConnectionState::Connecting,
            "handshaking" => ConnectionState::Handshaking,
            "ready" => ConnectionState::Ready,
            "updating" => ConnectionState::Updating,
            "disconnected" => ConnectionState::Disconnected,
            _ => return None,
        })
    }

    /// The label of the status bar.
    pub fn label(self) -> &'static str {
        match self {
            ConnectionState::Idle => "Not connected",
            ConnectionState::Connecting => "Connecting…",
            ConnectionState::Handshaking => "Establishing a secure connection…",
            ConnectionState::Ready => "Connected",
            ConnectionState::Updating => "Syncing…",
            ConnectionState::Disconnected => "Offline",
        }
    }
}

/// Something the user did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// The text of an input changed; `id` names the input.
    InputChanged { id: String, value: String },
    /// The phone number was submitted.
    SubmitPhone,
    /// The login code was submitted.
    SubmitCode,
    /// The two-step verification password was submitted.
    SubmitPassword,
    /// The name of a new account was submitted.
    SubmitName,
    /// A chat was opened.
    OpenChat { peer: PeerId },
    /// The back button was pressed.
    Back,
    /// The chat list was pulled down.
    Refresh,
    /// Older messages of a chat were requested.
    LoadMore { peer: PeerId },
    /// The draft of a chat was sent.
    SendMessage { peer: PeerId },
    /// A failed message is sent again.
    RetryMessage { peer: PeerId, local_id: i64 },
    /// A message was deleted.
    DeleteMessage { peer: PeerId, id: i32 },
    OpenSettings,
    SwitchTheme,
    LogOut,
    DismissToast,
}

/// Something the client has to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    SendCode { phone: String },
    SignIn { phone: String, phone_code_hash: String, code: String },
    CheckPassword { password: String },
    SignUp { phone: String, phone_code_hash: String, first_name: String, last_name: String },
    LogOut,
    LoadDialogs { limit: i32 },
    LoadHistory { peer: PeerId, limit: i32, offset_id: i32 },
    SendMessage { peer: PeerId, text: String, local_id: i64 },
    ReadHistory { peer: PeerId, max_id: i32 },
    DeleteMessages { peer: PeerId, ids: Vec<i32> },
}

/// Something that happened on the client side.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The clock moved on.
    Tick { now: i32 },
    Connection(ConnectionState),
    /// A login code was sent.
    CodeSent { phone_code_hash: String },
    PasswordRequired { hint: Option<String> },
    /// The phone number has no account yet.
    SignUpRequired { phone_code_hash: String },
    SignedIn { user: User },
    SignedUp { user: User },
    LoggedOut,
    /// The chat list arrived.
    Dialogs { chats: Vec<Chat> },
    /// Messages of a chat arrived; `more` tells whether older ones exist.
    History { peer: PeerId, messages: Vec<Message>, more: bool },
    /// A message arrived. `chat` describes the chat when it is new.
    NewMessage { message: Message, chat: Option<Chat> },
    /// An optimistic message got its real id.
    MessageSent { peer: PeerId, local_id: i64, id: i32, date: i32 },
    /// An optimistic message could not be sent.
    MessageFailed { peer: PeerId, local_id: i64, error: String },
    MessageEdited { message: Message },
    MessagesDeleted { peer: PeerId, ids: Vec<i32> },
    /// Messages were read; `outbox` is set when the other side read ours.
    ReadHistory { peer: PeerId, max_id: i32, outbox: bool, unread: Option<i32> },
    UserStatus { user_id: i64, online: bool },
    Typing { peer: PeerId, user_id: i64, name: Option<String> },
    Error { message: String },
}
