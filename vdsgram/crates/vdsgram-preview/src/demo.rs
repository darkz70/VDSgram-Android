//! Demo data and a demo backend.
//!
//! The preview has no network. A small backend answers the commands of the
//! interface with canned data, so every screen and every action can be
//! tried out. The state of a session is the list of the actions that were
//! applied, which is what [`replay`] does.

use std::collections::VecDeque;

use vdsgram_ui::json::Json;
use vdsgram_ui::protocol::action_from_json;
use vdsgram_ui::{
    Action, AppState, Attachment, Chat, ChatKind, Command, ConnectionState, Entity, EntityKind,
    Event, FormattedText, Message, MessagePreview, MessageStatus, PeerId, PeerKind, Theme, User,
};

/// The moment the demo takes place at: 2023-11-14 22:13:20 UTC.
pub const NOW: i32 = 1_700_000_000;

/// The screens the preview can start on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Auth,
    Chats,
    Chat,
    Settings,
}

impl Screen {
    pub fn name(self) -> &'static str {
        match self {
            Screen::Auth => "auth",
            Screen::Chats => "chats",
            Screen::Chat => "chat",
            Screen::Settings => "settings",
        }
    }

    pub fn parse(name: &str) -> Option<Screen> {
        Some(match name {
            "auth" => Screen::Auth,
            "chats" => Screen::Chats,
            "chat" => Screen::Chat,
            "settings" => Screen::Settings,
            _ => return None,
        })
    }
}

fn entity(kind: EntityKind, offset: usize, length: usize) -> Entity {
    Entity { kind, offset, length, url: None, language: None }
}

fn link(offset: usize, length: usize, url: &str) -> Entity {
    Entity { kind: EntityKind::TextUrl, offset, length, url: Some(url.to_string()), language: None }
}

fn message(
    id: i32,
    peer: PeerId,
    from: Option<(i64, &str)>,
    text: FormattedText,
    date: i32,
    out: bool,
) -> Message {
    Message {
        id,
        local_id: 0,
        peer,
        from_id: from.map(|(id, _)| id),
        from_name: from.map(|(_, name)| name.to_string()),
        text,
        date,
        edit_date: None,
        out,
        status: MessageStatus::Read,
        reply_to: None,
        attachment: None,
        forward_from: None,
    }
}

/// The account the demo signs in as.
pub fn demo_user() -> User {
    User {
        id: 1,
        first_name: "VDSgram".to_string(),
        last_name: "User".to_string(),
        username: Some("vdsgram".to_string()),
        phone: Some("+1 234 567 89 00".to_string()),
        bot: false,
        online: Some(true),
    }
}

/// The chats of the demo.
pub fn demo_chats(now: i32) -> Vec<Chat> {
    let preview = |text: &str, date: i32, sender: Option<&str>| MessagePreview {
        text: text.to_string(),
        date,
        out: false,
        status: MessageStatus::Read,
        sender: sender.map(|name| name.to_string()),
    };
    vec![
        Chat {
            peer: PeerId::user(7),
            title: "Ada Lovelace".to_string(),
            kind: ChatKind::Private,
            last_message: Some(preview(
                "The analytical engine weaves algebraic patterns",
                now - 120,
                None,
            )),
            unread: 2,
            pinned: true,
            muted: false,
            online: Some(true),
            members: None,
        },
        Chat {
            peer: PeerId::chat(100),
            title: "VDSgram team".to_string(),
            kind: ChatKind::Group,
            last_message: Some(preview("The compiler is happy", now - 900, Some("Grace Hopper"))),
            unread: 0,
            pinned: false,
            muted: false,
            online: None,
            members: Some(12),
        },
        Chat {
            peer: PeerId::channel(200),
            title: "Rust News".to_string(),
            kind: ChatKind::Channel,
            last_message: Some(preview(
                "Rust 1.99 is out: faster compiles, better diagnostics.",
                now - 7200,
                None,
            )),
            unread: 5,
            pinned: false,
            muted: true,
            online: None,
            members: Some(4821),
        },
        Chat {
            peer: PeerId::user(8),
            title: "Echo Bot".to_string(),
            kind: ChatKind::Bot,
            last_message: Some(preview("Send me anything and I will repeat it.", now - 86_400, None)),
            unread: 0,
            pinned: false,
            muted: false,
            online: None,
            members: None,
        },
    ]
}

/// The messages of one demo chat.
pub fn demo_messages(peer: PeerId, now: i32) -> Vec<Message> {
    match peer.kind {
        PeerKind::User if peer.id == 8 => vec![message(
            30,
            peer,
            Some((8, "Echo Bot")),
            FormattedText::plain("Send me anything and I will repeat it."),
            now - 86_400,
            false,
        )],
        PeerKind::User => {
            let mut photo = message(
                3,
                peer,
                Some((7, "Ada Lovelace")),
                FormattedText::default(),
                now - 1800,
                false,
            );
            photo.attachment = Some(Attachment::Photo { width: 800, height: 600, caption: None });
            vec![
                message(
                    1,
                    peer,
                    Some((7, "Ada Lovelace")),
                    FormattedText::new(
                        "Have you seen the new engine?",
                        vec![entity(EntityKind::Bold, 22, 6)],
                    ),
                    now - 3600,
                    false,
                ),
                message(
                    2,
                    peer,
                    Some((1, "VDSgram User")),
                    FormattedText::plain("Yes! It weaves algebraic patterns."),
                    now - 3500,
                    true,
                ),
                photo,
                message(
                    4,
                    peer,
                    Some((1, "VDSgram User")),
                    FormattedText::new(
                        "Look at this: https://example.com/engine",
                        vec![link(14, 26, "https://example.com/engine")],
                    ),
                    now - 1700,
                    true,
                ),
                message(
                    5,
                    peer,
                    Some((7, "Ada Lovelace")),
                    FormattedText::plain("The analytical engine weaves algebraic patterns"),
                    now - 120,
                    false,
                ),
            ]
        }
        PeerKind::Chat => vec![
            message(
                10,
                peer,
                Some((9, "Grace Hopper")),
                FormattedText::plain("The compiler is happy"),
                now - 1200,
                false,
            ),
            message(11, peer, Some((1, "VDSgram User")), FormattedText::plain("Ship it"), now - 1000, true),
            message(
                12,
                peer,
                Some((10, "Alan Turing")),
                FormattedText::plain(
                    "We can only see a short distance ahead, but we can see plenty there that needs to be done.",
                ),
                now - 900,
                false,
            ),
        ],
        PeerKind::Channel => vec![
            message(
                20,
                peer,
                None,
                FormattedText::new(
                    "Rust 1.99 is out: faster compiles, better diagnostics.",
                    vec![entity(EntityKind::Bold, 0, 9)],
                ),
                now - 7200,
                false,
            ),
            message(
                21,
                peer,
                None,
                FormattedText::new(
                    "Read the announcement: https://blog.rust-lang.org/",
                    vec![link(9, 12, "https://blog.rust-lang.org/")],
                ),
                now - 7100,
                false,
            ),
        ],
    }
}

/// What the demo backend answers to one command.
pub fn run_command(state: &AppState, command: &Command) -> Vec<Event> {
    match command {
        Command::SendCode { .. } => {
            vec![Event::CodeSent { phone_code_hash: "demo".to_string() }]
        }
        Command::SignIn { .. } => vec![Event::SignedIn { user: demo_user() }],
        Command::CheckPassword { .. } => vec![Event::Error { message: "Password sign-in is not available in the preview".into() }],
        Command::SignUp { .. } => vec![Event::SignedUp { user: demo_user() }],
        Command::LogOut => vec![Event::LoggedOut],
        Command::LoadDialogs { .. } => vec![Event::Dialogs { chats: demo_chats(state.now) }],
        Command::LoadHistory { peer, offset_id, .. } => {
            if *offset_id == 0 {
                vec![Event::History {
                    peer: *peer,
                    messages: demo_messages(*peer, state.now),
                    more: false,
                }]
            } else {
                Vec::new()
            }
        }
        Command::SendMessage { peer, text, local_id } => {
            let next = state.messages(*peer).iter().map(|message| message.id).max().unwrap_or(0) + 1;
            let mut events = vec![Event::MessageSent {
                peer: *peer,
                local_id: *local_id,
                id: next,
                date: state.now,
            }];
            // A channel does not talk back, everybody else echoes.
            if peer.kind != PeerKind::Channel {
                let name = state
                    .chat(*peer)
                    .map(|chat| chat.title.clone())
                    .unwrap_or_else(|| peer.to_string());
                events.push(Event::NewMessage {
                    message: message(
                        next + 1,
                        *peer,
                        Some((peer.id, &name)),
                        FormattedText::plain(format!("Echo: {}", text)),
                        state.now + 1,
                        false,
                    ),
                    chat: None,
                });
            }
            events
        }
        Command::ReadHistory { .. } => Vec::new(),
        Command::DeleteMessages { peer, ids } => vec![Event::MessagesDeleted { peer: *peer, ids: ids.clone() }],
    }
}

/// Applies an action and everything the demo backend answers to it.
pub fn apply_action(state: &mut AppState, action: Action) -> Vec<Event> {
    let mut done = Vec::new();
    let mut queue: VecDeque<Command> = state.dispatch(action).into();
    while let Some(command) = queue.pop_front() {
        for event in run_command(state, &command) {
            done.push(event.clone());
            queue.extend(state.apply(event));
        }
    }
    done
}

/// Reads one action from a line of JSON.
pub fn parse_action(line: &str) -> Result<Action, String> {
    let json = Json::parse(line).map_err(|error| error.to_string())?;
    action_from_json(&json)
}

/// Applies one action given as a line of JSON.
pub fn apply_json(state: &mut AppState, line: &str) -> Result<Vec<Event>, String> {
    Ok(apply_action(state, parse_action(line)?))
}

/// Applies every action of a log, one JSON object per line. Returns the
/// number of actions.
pub fn replay(state: &mut AppState, log: &str) -> Result<usize, String> {
    let mut count = 0;
    for (number, line) in log.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        apply_json(state, line).map_err(|why| format!("line {}: {}", number + 1, why))?;
        count += 1;
    }
    Ok(count)
}

/// The state the preview starts from.
pub fn demo_state(screen: Screen, dark: bool) -> AppState {
    let mut state = AppState::new();
    state.now = NOW;
    state.theme = if dark { Theme::dark() } else { Theme::light() };
    state.connection = ConnectionState::Ready;
    state.apply(Event::SignedIn { user: demo_user() });
    state.apply(Event::Dialogs { chats: demo_chats(NOW) });
    match screen {
        Screen::Auth => {
            state.apply(Event::LoggedOut);
            state.toast = None;
            state.phone = "+1 234 567 89 00".to_string();
        }
        Screen::Chats => {}
        Screen::Chat => {
            apply_action(&mut state, Action::OpenChat { peer: PeerId::user(7) });
        }
        Screen::Settings => {
            state.dispatch(Action::OpenSettings);
        }
    }
    state
}
