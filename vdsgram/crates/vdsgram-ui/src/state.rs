//! The state of the application and the reducer that updates it.

use std::collections::{BTreeMap, BTreeSet};

use crate::event::{Action, Command, ConnectionState, Event};
use crate::model::{Chat, ChatKind, Message, MessagePreview, MessageStatus, PeerId, PeerKind, User};
use crate::text::FormattedText;
use crate::theme::Theme;

/// How many chats one page of the chat list holds.
pub const DIALOGS_LIMIT: i32 = 40;
/// How many messages one page of a conversation holds.
pub const HISTORY_LIMIT: i32 = 40;
/// How long a typing indicator stays without a new event.
pub const TYPING_SECONDS: i32 = 6;

/// What the user sees.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Screen {
    /// The sign in flow.
    Auth,
    /// The list of chats.
    ChatList,
    /// One conversation.
    Chat { peer: PeerId },
    /// The settings of the account.
    Settings,
}

/// The step of the sign in flow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthStep {
    /// Waiting for a phone number.
    Phone,
    /// A code was sent; `phone_code_hash` identifies it.
    Code { phone_code_hash: String },
    /// The account requires two-step verification.
    Password { hint: Option<String> },
    /// The number has no account yet.
    SignUp { phone_code_hash: String },
    /// Signed in.
    Ready,
}

/// A short message at the bottom of the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Toast {
    pub message: String,
    pub error: bool,
    /// When the toast disappears; errors stay until they are dismissed.
    pub until: Option<i32>,
}

impl Toast {
    pub fn info(message: impl Into<String>, now: i32) -> Self {
        Toast { message: message.into(), error: false, until: Some(now + 5) }
    }

    pub fn error(message: impl Into<String>) -> Self {
        Toast { message: message.into(), error: true, until: None }
    }
}

/// Someone who is typing in a chat.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Typing {
    pub name: Option<String>,
    pub until: i32,
}

/// Everything the interface knows.
#[derive(Clone, Debug)]
pub struct AppState {
    pub theme: Theme,
    /// The current time, as the server counts it.
    pub now: i32,
    pub connection: ConnectionState,
    pub auth: AuthStep,
    pub user: Option<User>,
    pub screen: Screen,
    /// A request is on its way.
    pub busy: bool,
    pub phone: String,
    pub code: String,
    pub password: String,
    pub first_name: String,
    pub last_name: String,
    pub search: String,
    pub chats: Vec<Chat>,
    /// The messages of every chat, oldest first.
    pub messages: BTreeMap<PeerId, Vec<Message>>,
    pub drafts: BTreeMap<PeerId, String>,
    pub typing: BTreeMap<PeerId, Typing>,
    /// Chats whose history is being loaded.
    pub loading: BTreeSet<PeerId>,
    /// Chats that have older messages on the server.
    pub more: BTreeMap<PeerId, bool>,
    pub toast: Option<Toast>,
    next_local_id: i64,
}

impl Default for AppState {
    fn default() -> Self {
        AppState::new()
    }
}

/// Keeps the digits of a phone number and a leading plus.
pub fn normalize_phone(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_digit() {
            out.push(ch);
        } else if ch == '+' && out.is_empty() {
            out.push('+');
        }
    }
    out
}

fn default_kind(peer: PeerId) -> ChatKind {
    match peer.kind {
        PeerKind::User => ChatKind::Private,
        PeerKind::Chat => ChatKind::Group,
        PeerKind::Channel => ChatKind::Channel,
    }
}

fn preview_of(message: &Message, kind: ChatKind) -> MessagePreview {
    let mut text = match &message.attachment {
        Some(attachment) => attachment.preview(),
        None => message.text.preview(120),
    };
    if kind.shows_senders() && !message.out {
        if let Some(name) = &message.from_name {
            text = format!("{}: {}", name, text);
        }
    }
    MessagePreview {
        text,
        date: message.date,
        out: message.out,
        status: message.status,
        sender: message.from_name.clone(),
    }
}

impl AppState {
    pub fn new() -> Self {
        AppState {
            theme: Theme::light(),
            now: 0,
            connection: ConnectionState::Idle,
            auth: AuthStep::Phone,
            user: None,
            screen: Screen::Auth,
            busy: false,
            phone: String::new(),
            code: String::new(),
            password: String::new(),
            first_name: String::new(),
            last_name: String::new(),
            search: String::new(),
            chats: Vec::new(),
            messages: BTreeMap::new(),
            drafts: BTreeMap::new(),
            typing: BTreeMap::new(),
            loading: BTreeSet::new(),
            more: BTreeMap::new(),
            toast: None,
            next_local_id: 1,
        }
    }

    pub fn set_now(&mut self, now: i32) {
        self.now = now;
    }

    pub fn chat(&self, peer: PeerId) -> Option<&Chat> {
        self.chats.iter().find(|chat| chat.peer == peer)
    }

    fn chat_mut(&mut self, peer: PeerId) -> Option<&mut Chat> {
        self.chats.iter_mut().find(|chat| chat.peer == peer)
    }

    /// The messages of a chat, oldest first.
    pub fn messages(&self, peer: PeerId) -> &[Message] {
        self.messages.get(&peer).map(|list| list.as_slice()).unwrap_or(&[])
    }

    /// The unsent text of a chat.
    pub fn draft(&self, peer: PeerId) -> &str {
        self.drafts.get(&peer).map(|text| text.as_str()).unwrap_or("")
    }

    /// The chats the search filter lets through, in display order.
    pub fn visible_chats(&self) -> Vec<&Chat> {
        let query = self.search.trim().to_lowercase();
        self.chats
            .iter()
            .filter(|chat| {
                query.is_empty()
                    || chat.title.to_lowercase().contains(&query)
                    || chat
                        .last_message
                        .as_ref()
                        .map(|message| message.text.to_lowercase().contains(&query))
                        .unwrap_or(false)
            })
            .collect()
    }

    /// Applies something the user did and returns what the client has to do.
    pub fn dispatch(&mut self, action: Action) -> Vec<Command> {
        let mut out = Vec::new();
        match action {
            Action::InputChanged { id, value } => self.set_input(&id, value),
            Action::SubmitPhone => {
                let phone = normalize_phone(&self.phone);
                if phone.len() < 5 {
                    self.toast = Some(Toast::error("Enter a phone number"));
                } else {
                    self.busy = true;
                    self.toast = None;
                    out.push(Command::SendCode { phone });
                }
            }
            Action::SubmitCode => {
                let code = self.code.trim().to_string();
                match self.auth.clone() {
                    AuthStep::Code { phone_code_hash } if !code.is_empty() => {
                        self.busy = true;
                        self.toast = None;
                        out.push(Command::SignIn {
                            phone: normalize_phone(&self.phone),
                            phone_code_hash,
                            code,
                        });
                    }
                    AuthStep::Code { .. } => self.toast = Some(Toast::error("Enter the code")),
                    _ => {}
                }
            }
            Action::SubmitPassword => {
                if matches!(self.auth, AuthStep::Password { .. }) {
                    if self.password.is_empty() {
                        self.toast = Some(Toast::error("Enter your password"));
                    } else {
                        self.busy = true;
                        self.toast = None;
                        let password = std::mem::take(&mut self.password);
                        out.push(Command::CheckPassword { password });
                    }
                }
            }
            Action::SubmitName => {
                let first_name = self.first_name.trim().to_string();
                match self.auth.clone() {
                    AuthStep::SignUp { phone_code_hash } if !first_name.is_empty() => {
                        self.busy = true;
                        self.toast = None;
                        out.push(Command::SignUp {
                            phone: normalize_phone(&self.phone),
                            phone_code_hash,
                            first_name,
                            last_name: self.last_name.trim().to_string(),
                        });
                    }
                    AuthStep::SignUp { .. } => {
                        self.toast = Some(Toast::error("Enter your first name"))
                    }
                    _ => {}
                }
            }
            Action::OpenChat { peer } => {
                self.screen = Screen::Chat { peer };
                let max_id = self.messages(peer).last().map(|message| message.id).unwrap_or(0);
                if let Some(chat) = self.chat_mut(peer) {
                    chat.unread = 0;
                }
                self.loading.insert(peer);
                out.push(Command::LoadHistory { peer, limit: HISTORY_LIMIT, offset_id: 0 });
                if max_id > 0 {
                    out.push(Command::ReadHistory { peer, max_id });
                }
            }
            Action::Back => match self.screen {
                Screen::Chat { .. } | Screen::Settings => self.screen = Screen::ChatList,
                Screen::Auth => {
                    if !matches!(self.auth, AuthStep::Phone | AuthStep::Ready) {
                        self.auth = AuthStep::Phone;
                        self.code.clear();
                        self.password.clear();
                    }
                }
                Screen::ChatList => {}
            },
            Action::Refresh => out.push(Command::LoadDialogs { limit: DIALOGS_LIMIT }),
            Action::LoadMore { peer } => {
                let offset_id = self.messages(peer).first().map(|message| message.id).unwrap_or(0);
                self.loading.insert(peer);
                out.push(Command::LoadHistory { peer, limit: HISTORY_LIMIT, offset_id });
            }
            Action::SendMessage { peer } => {
                let text = self.drafts.remove(&peer).unwrap_or_default();
                let text = text.trim().to_string();
                if text.is_empty() {
                    return out;
                }
                let local_id = self.next_local_id;
                self.next_local_id += 1;
                let message = Message {
                    id: 0,
                    local_id,
                    peer,
                    from_id: self.user.as_ref().map(|user| user.id),
                    from_name: self.user.as_ref().map(|user| user.display_name()),
                    text: FormattedText::plain(text.clone()),
                    date: self.now,
                    edit_date: None,
                    out: true,
                    status: MessageStatus::Sending,
                    reply_to: None,
                    attachment: None,
                    forward_from: None,
                };
                self.upsert_message(message.clone());
                self.note_message(&message, true);
                out.push(Command::SendMessage { peer, text, local_id });
            }
            Action::RetryMessage { peer, local_id } => {
                let text = self
                    .messages(peer)
                    .iter()
                    .find(|message| message.local_id == local_id)
                    .map(|message| message.text.text.clone());
                if let Some(text) = text {
                    if let Some(list) = self.messages.get_mut(&peer) {
                        if let Some(message) =
                            list.iter_mut().find(|message| message.local_id == local_id)
                        {
                            message.status = MessageStatus::Sending;
                            message.date = self.now;
                        }
                    }
                    self.toast = None;
                    out.push(Command::SendMessage { peer, text, local_id });
                }
            }
            Action::DeleteMessage { peer, id } => {
                if let Some(list) = self.messages.get_mut(&peer) {
                    list.retain(|message| message.id != id);
                }
                let last = self.messages.get(&peer).and_then(|list| list.last()).cloned();
                match last {
                    Some(message) => self.note_message(&message, true),
                    None => {
                        if let Some(chat) = self.chat_mut(peer) {
                            chat.last_message = None;
                        }
                    }
                }
                out.push(Command::DeleteMessages { peer, ids: vec![id] });
            }
            Action::OpenSettings => self.screen = Screen::Settings,
            Action::SwitchTheme => {
                self.theme = if self.theme.dark { Theme::light() } else { Theme::dark() };
            }
            Action::LogOut => {
                self.password.clear();
                self.busy = true;
                out.push(Command::LogOut);
            }
            Action::DismissToast => self.toast = None,
        }
        out
    }

    /// Applies something that happened on the client side.
    pub fn apply(&mut self, event: Event) -> Vec<Command> {
        let mut out = Vec::new();
        match event {
            Event::Tick { now } => {
                self.now = now;
                self.typing.retain(|_, typing| typing.until > now);
                if self.toast.as_ref().map(|toast| toast.until).flatten().map_or(false, |until| until <= now)
                {
                    self.toast = None;
                }
            }
            Event::Connection(state) => self.connection = state,
            Event::CodeSent { phone_code_hash } => {
                self.busy = false;
                self.auth = AuthStep::Code { phone_code_hash };
                self.code.clear();
            }
            Event::PasswordRequired { hint } => {
                self.busy = false;
                self.code.clear();
                self.password.clear();
                self.auth = AuthStep::Password { hint };
            }
            Event::SignUpRequired { phone_code_hash } => {
                self.busy = false;
                self.auth = AuthStep::SignUp { phone_code_hash };
            }
            Event::SignedIn { user } | Event::SignedUp { user } => {
                self.busy = false;
                self.auth = AuthStep::Ready;
                self.code.clear();
                self.password.clear();
                self.user = Some(user);
                self.screen = Screen::ChatList;
                self.chats.clear();
                self.messages.clear();
                self.toast = None;
                out.push(Command::LoadDialogs { limit: DIALOGS_LIMIT });
            }
            Event::LoggedOut => {
                self.busy = false;
                self.auth = AuthStep::Phone;
                self.user = None;
                self.screen = Screen::Auth;
                self.chats.clear();
                self.messages.clear();
                self.drafts.clear();
                self.typing.clear();
                self.loading.clear();
                self.more.clear();
                self.code.clear();
                self.password.clear();
                self.search.clear();
                self.toast = Some(Toast::info("Signed out", self.now));
            }
            Event::Dialogs { chats } => {
                self.chats = chats;
                self.sort_chats();
            }
            Event::History { peer, messages, more } => {
                self.loading.remove(&peer);
                self.more.insert(peer, more);
                for message in messages {
                    self.upsert_message(message);
                }
                if let Some(list) = self.messages.get_mut(&peer) {
                    list.sort_by(|a, b| {
                        a.date
                            .cmp(&b.date)
                            .then(a.id.cmp(&b.id))
                            .then(a.local_id.cmp(&b.local_id))
                    });
                }
                let newest = self.messages.get(&peer).and_then(|list| list.last()).cloned();
                if let Some(message) = newest {
                    self.note_message(&message, false);
                }
            }
            Event::NewMessage { message, chat } => {
                let peer = message.peer;
                let is_open = self.screen == Screen::Chat { peer };
                let counts = !message.out && !is_open;
                self.upsert_message(message.clone());
                if self.chat(peer).is_none() {
                    let mut chat = chat.unwrap_or(Chat {
                        peer,
                        title: peer.to_string(),
                        kind: default_kind(peer),
                        last_message: None,
                        unread: 0,
                        pinned: false,
                        muted: false,
                        online: None,
                        members: None,
                    });
                    chat.last_message = Some(preview_of(&message, chat.kind));
                    self.chats.push(chat);
                }
                self.note_message(&message, true);
                if let Some(chat) = self.chat_mut(peer) {
                    if counts {
                        chat.unread += 1;
                    }
                }
                self.sort_chats();
                if is_open && !message.out {
                    out.push(Command::ReadHistory { peer, max_id: message.id });
                }
            }
            Event::MessageSent { peer, local_id, id, date } => {
                let mut updated = None;
                if let Some(list) = self.messages.get_mut(&peer) {
                    if let Some(message) =
                        list.iter_mut().find(|message| message.local_id == local_id)
                    {
                        message.id = id;
                        message.date = date;
                        message.status = MessageStatus::Sent;
                        updated = Some(message.clone());
                    }
                }
                if let Some(message) = updated {
                    self.note_message(&message, true);
                }
            }
            Event::MessageFailed { peer, local_id, error } => {
                let mut updated = None;
                if let Some(list) = self.messages.get_mut(&peer) {
                    if let Some(message) =
                        list.iter_mut().find(|message| message.local_id == local_id)
                    {
                        message.status = MessageStatus::Failed;
                        updated = Some(message.clone());
                    }
                }
                if let Some(message) = updated {
                    self.note_message(&message, true);
                }
                self.busy = false;
                self.toast = Some(Toast::error(error));
            }
            Event::MessageEdited { message } => {
                self.upsert_message(message.clone());
                self.note_message(&message, false);
            }
            Event::MessagesDeleted { peer, ids } => {
                if let Some(list) = self.messages.get_mut(&peer) {
                    list.retain(|message| !ids.contains(&message.id));
                }
                let last = self.messages.get(&peer).and_then(|list| list.last()).cloned();
                match last {
                    Some(message) => self.note_message(&message, true),
                    None => {
                        if let Some(chat) = self.chat_mut(peer) {
                            chat.last_message = None;
                        }
                    }
                }
            }
            Event::ReadHistory { peer, max_id, outbox, unread } => {
                if outbox {
                    if let Some(list) = self.messages.get_mut(&peer) {
                        for message in list.iter_mut() {
                            if message.out && message.id != 0 && message.id <= max_id {
                                message.status = MessageStatus::Read;
                            }
                        }
                    }
                    let last = self.messages.get(&peer).and_then(|list| list.last()).cloned();
                    if let Some(message) = last {
                        if message.out {
                            self.note_message(&message, true);
                        }
                    }
                } else if let Some(chat) = self.chat_mut(peer) {
                    chat.unread = unread.unwrap_or(0);
                }
            }
            Event::UserStatus { user_id, online } => {
                if let Some(chat) = self.chat_mut(PeerId::user(user_id)) {
                    chat.online = Some(online);
                }
                if let Some(user) = self.user.as_mut() {
                    if user.id == user_id {
                        user.online = Some(online);
                    }
                }
            }
            Event::Typing { peer, name, .. } => {
                self.typing.insert(peer, Typing { name, until: self.now + TYPING_SECONDS });
            }
            Event::Error { message } => {
                self.busy = false;
                self.toast = Some(Toast::error(message));
            }
        }
        out
    }

    fn set_input(&mut self, id: &str, value: String) {
        match id {
            "phone" => self.phone = value,
            "code" => self.code = value,
            "password" => self.password = value,
            "first_name" => self.first_name = value,
            "last_name" => self.last_name = value,
            "search" => self.search = value,
            "composer" => {
                if let Screen::Chat { peer } = self.screen {
                    self.drafts.insert(peer, value);
                }
            }
            _ => {}
        }
    }

    /// Adds a message or replaces the one with the same id.
    fn upsert_message(&mut self, message: Message) {
        let list = self.messages.entry(message.peer).or_default();
        let existing = list.iter_mut().find(|known| {
            (message.id != 0 && known.id == message.id)
                || (message.local_id != 0 && known.local_id == message.local_id)
        });
        match existing {
            Some(slot) => *slot = message,
            None => list.push(message),
        }
    }

    /// Makes a message the last message of its chat, unless the chat has a
    /// newer one and `force` is not set.
    fn note_message(&mut self, message: &Message, force: bool) {
        let kind = self.chat(message.peer).map(|chat| chat.kind).unwrap_or(default_kind(message.peer));
        let preview = preview_of(message, kind);
        if let Some(chat) = self.chat_mut(message.peer) {
            let newer = force
                || chat.last_message.as_ref().map(|last| message.date >= last.date).unwrap_or(true);
            if newer {
                chat.last_message = Some(preview);
            }
        }
    }

    /// Pinned chats first, then the most recent ones.
    fn sort_chats(&mut self) {
        let date = |chat: &Chat| chat.last_message.as_ref().map(|last| last.date).unwrap_or(0);
        self.chats.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| date(b).cmp(&date(a)))
                .then_with(|| a.title.cmp(&b.title))
        });
    }
}
