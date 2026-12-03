//! Tests of the interface: text, time, the reducer, the protocol and the
//! renderers.

use crate::event::{Action, Command, ConnectionState, Event};
use crate::json::Json;
use crate::model::{
    Attachment, Chat, ChatKind, Message, MessagePreview, MessageStatus, PeerId, PeerKind, User,
};
use crate::node::{Node, Size, Style};
use crate::protocol::{
    action_from_json, action_to_json, command_to_json, event_from_json, event_to_json,
    node_to_json,
};
use crate::render::{render_text, TextOptions};
use crate::state::{normalize_phone, AppState, AuthStep, Screen};
use crate::text::{byte_to_utf16, initials, utf16_to_byte, Entity, EntityKind, FormattedText, Span};
use crate::theme::{avatar_color, Color};
use crate::time::{self, DateTime};
use crate::view::view;

/// 2023-11-14 22:13:20 UTC.
const NOW: i32 = 1_700_000_000;

fn user(id: i64, first: &str, last: &str) -> User {
    User {
        id,
        first_name: first.to_string(),
        last_name: last.to_string(),
        username: Some("user".to_string()),
        phone: Some("+1000".to_string()),
        bot: false,
        online: Some(false),
    }
}

fn chat(peer: PeerId, title: &str, last: Option<(&str, i32)>, unread: i32) -> Chat {
    let kind = match peer.kind {
        PeerKind::User => ChatKind::Private,
        PeerKind::Chat => ChatKind::Group,
        PeerKind::Channel => ChatKind::Channel,
    };
    Chat {
        peer,
        title: title.to_string(),
        kind,
        last_message: last.map(|(text, date)| MessagePreview {
            text: text.to_string(),
            date,
            out: false,
            status: MessageStatus::Sent,
            sender: None,
        }),
        unread,
        pinned: false,
        muted: false,
        online: None,
        members: None,
    }
}

fn message(id: i32, peer: PeerId, text: &str, date: i32, out: bool) -> Message {
    Message {
        id,
        local_id: 0,
        peer,
        from_id: Some(7),
        from_name: Some("Alice".to_string()),
        text: FormattedText::plain(text),
        date,
        edit_date: None,
        out,
        status: if out { MessageStatus::Sent } else { MessageStatus::Read },
        reply_to: None,
        attachment: None,
        forward_from: None,
    }
}

fn signed_in() -> AppState {
    let mut state = AppState::new();
    state.now = NOW;
    state.apply(Event::SignedIn { user: user(1, "Me", "Myself") });
    state
}

fn plain(width: usize) -> TextOptions {
    TextOptions { width, colors: false }
}

fn entity(kind: EntityKind, offset: usize, length: usize) -> Entity {
    Entity { kind, offset, length, url: None, language: None }
}

// ---------------------------------------------------------------------------
// Theme and text
// ---------------------------------------------------------------------------

#[test]
fn colors_parse_and_print() {
    let color = Color::hex(0x2f80ed);
    assert_eq!(color.hex_string(), "#2f80ed");
    assert_eq!(Color::parse("#2f80ed"), Some(color));
    assert_eq!(Color::parse("#abc"), Some(Color::rgb(0xaa, 0xbb, 0xcc)));
    assert_eq!(Color::parse("#2f80ed80"), Some(color.with_alpha(0x80)));
    assert_eq!(color.with_alpha(0x80).hex_string(), "#2f80ed80");
    assert_eq!(Color::parse("2f80ed"), None);
    assert_eq!(Color::parse("#12345"), None);
    assert_eq!(Color::parse("#xyz"), None);
    assert_eq!(Color::WHITE.contrast_text(), Color::BLACK);
    assert_eq!(Color::BLACK.contrast_text(), Color::WHITE);
}

#[test]
fn avatars_have_a_stable_color() {
    assert_eq!(avatar_color("Alice"), avatar_color("Alice"));
    let colors: Vec<Color> = ["Alice", "Bob", "Carol", "Dave", "Erin", "Frank"]
        .iter()
        .map(|name| avatar_color(name))
        .collect();
    assert!(colors.windows(2).any(|pair| pair[0] != pair[1]));
}

#[test]
fn utf16_offsets_map_to_bytes() {
    let text = "a😀b";
    assert_eq!(utf16_to_byte(text, 0), 0);
    assert_eq!(utf16_to_byte(text, 1), 1);
    // Inside the surrogate pair: the start of that character.
    assert_eq!(utf16_to_byte(text, 2), 1);
    assert_eq!(utf16_to_byte(text, 3), 5);
    assert_eq!(utf16_to_byte(text, 4), 6);
    assert_eq!(utf16_to_byte(text, 99), 6);
    assert_eq!(utf16_to_byte("", 3), 0);
    assert_eq!(byte_to_utf16(text, 5), 3);
    assert_eq!(byte_to_utf16(text, 6), 4);
    assert_eq!(FormattedText::plain(text).utf16_len(), 4);
}

#[test]
fn entities_become_spans() {
    // "hello world": a link over "h", italic over "lo wo", bold over "world".
    let mut link = entity(EntityKind::TextUrl, 0, 1);
    link.url = Some("https://example.com".to_string());
    let text = FormattedText::new(
        "hello world",
        vec![entity(EntityKind::Bold, 6, 5), entity(EntityKind::Italic, 3, 5), link],
    );
    let spans = text.spans();
    let summary: Vec<(&str, bool, bool, Option<&str>)> = spans
        .iter()
        .map(|span| {
            (span.text.as_str(), span.style.bold, span.style.italic, span.style.link.as_deref())
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            ("h", false, false, Some("https://example.com")),
            ("el", false, false, None),
            ("lo ", false, true, None),
            ("wo", true, true, None),
            ("rld", true, false, None),
        ]
    );
}

#[test]
fn entities_out_of_range_are_ignored() {
    let text = FormattedText::new(
        "hi",
        vec![entity(EntityKind::Bold, 5, 3), entity(EntityKind::Italic, 1, 0)],
    );
    assert_eq!(text.spans(), vec![Span::plain("hi")]);
    assert!(FormattedText::default().spans().is_empty());
}

#[test]
fn previews_are_one_line_and_short() {
    let text = FormattedText::plain("first\nsecond line");
    assert_eq!(text.preview(50), "first second line");
    assert_eq!(text.preview(5), "first…");
    assert_eq!(text.preview(0), "…");
    assert_eq!(FormattedText::plain("").preview(5), "");
}

#[test]
fn initials_use_the_first_two_words() {
    assert_eq!(initials("Ada Lovelace"), "AL");
    assert_eq!(initials("  single  "), "S");
    assert_eq!(initials(""), "?");
    assert_eq!(initials("Жанна д'Арк"), "ЖД");
}

#[test]
fn entity_kinds_round_trip_through_their_names() {
    for kind in [
        EntityKind::Bold,
        EntityKind::Italic,
        EntityKind::Underline,
        EntityKind::Strike,
        EntityKind::Code,
        EntityKind::Pre,
        EntityKind::TextUrl,
        EntityKind::Mention,
        EntityKind::Hashtag,
        EntityKind::Email,
        EntityKind::Phone,
        EntityKind::Spoiler,
        EntityKind::Blockquote,
    ] {
        assert_eq!(EntityKind::parse(kind.name()), Some(kind));
    }
    assert_eq!(EntityKind::parse("blink"), None);
}

// ---------------------------------------------------------------------------
// Time
// ---------------------------------------------------------------------------

#[test]
fn civil_dates_round_trip() {
    let epoch = DateTime::from_unix(0, 0);
    assert_eq!((epoch.year, epoch.month, epoch.day, epoch.hour), (1970, 1, 1, 0));
    let leap = DateTime::from_unix(1_709_164_800, 0);
    assert_eq!((leap.year, leap.month, leap.day), (2024, 2, 29));
    let century = DateTime::from_unix(951_782_400, 0);
    assert_eq!((century.year, century.month, century.day), (2000, 2, 29));
    for seconds in [0i64, 1, 86_399, 951_782_400, 1_709_164_800, 1_700_000_000, -1, -86_400] {
        assert_eq!(DateTime::from_unix(seconds, 0).to_unix(0), seconds);
    }
    // A positive offset moves the civil time forward.
    let local = DateTime::from_unix(0, 120);
    assert_eq!((local.day, local.hour), (1, 2));
    assert_eq!(local.to_unix(120), 0);
}

#[test]
fn day_labels_depend_on_today() {
    let now = NOW as i64;
    assert_eq!(time::format_day_label(now - 3600, now, 0), "21:13");
    assert_eq!(time::format_day_label(now - 86_400, now, 0), "Yesterday");
    // 2023-11-12 is a Sunday.
    assert_eq!(time::format_day_label(now - 2 * 86_400, now, 0), "Sun");
    assert_eq!(time::format_day_label(1_600_000_000, now, 0), "13.09.20");
    assert_eq!(time::format_date(now, 0), "14.11.2023");
}

#[test]
fn separators_name_the_day() {
    let now = NOW as i64;
    assert_eq!(time::format_day_separator(now, now, 0), "Today");
    assert_eq!(time::format_day_separator(now - 86_400, now, 0), "Yesterday");
    assert_eq!(time::format_day_separator(1_600_000_000, now, 0), "13 September 2020");
    assert_eq!(time::day_number(now, 0), time::day_number(now - 60, 0));
    assert_ne!(time::day_number(now, 0), time::day_number(now - 86_400, 0));
}

#[test]
fn durations_and_sizes_are_readable() {
    assert_eq!(time::format_duration(5), "0:05");
    assert_eq!(time::format_duration(75), "1:15");
    assert_eq!(time::format_duration(3725), "1:02:05");
    assert_eq!(time::format_size(512), "512 B");
    assert_eq!(time::format_size(1536), "1.5 KB");
    assert_eq!(time::format_size(5 * 1024 * 1024), "5.0 MB");
    assert_eq!(time::format_last_seen(1_700_000_000, 1_700_000_030, 0), "last seen just now");
    assert_eq!(time::format_last_seen(1_700_000_000, 1_700_000_200, 0), "last seen recently");
    // Earlier the same day: the time. The day before: "Yesterday".
    assert_eq!(time::format_last_seen(1_699_990_000, 1_700_000_000, 0), "last seen 19:26");
    assert_eq!(
        time::format_last_seen(1_700_000_000 - 86_400, 1_700_000_000, 0),
        "last seen Yesterday"
    );
}

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

#[test]
fn peers_have_a_short_textual_form() {
    assert_eq!(PeerId::parse("u7"), Some(PeerId::user(7)));
    assert_eq!(PeerId::parse("c7"), Some(PeerId::chat(7)));
    assert_eq!(PeerId::parse("ch7"), Some(PeerId::channel(7)));
    assert_eq!(PeerId::parse("7"), Some(PeerId::user(7)));
    assert_eq!(PeerId::parse("x7"), None);
    assert_eq!(PeerId::channel(-100123).to_string(), "ch-100123");
    assert_eq!(PeerId::user(7).to_string(), "u7");
}

#[test]
fn attachments_and_users_describe_themselves() {
    let photo = Attachment::Photo { width: 1, height: 1, caption: None };
    assert_eq!(photo.preview(), "Photo");
    let video = Attachment::Video { duration: 75, width: 1, height: 1 };
    assert_eq!(video.preview(), "Video (1:15)");
    assert_eq!(Attachment::Voice { duration: 5 }.preview(), "Voice message (0:05)");
    let file = Attachment::File { name: "a.pdf".to_string(), size: 1536 };
    assert_eq!(file.preview(), "File: a.pdf (1.5 KB)");
    let location = Attachment::Location { latitude: 1.0, longitude: 2.0 };
    assert_eq!(location.preview(), "Location");
    assert_eq!(user(1, "Ada", "Lovelace").display_name(), "Ada Lovelace");
    assert_eq!(user(1, "", "").display_name(), "User 1");
}

// ---------------------------------------------------------------------------
// The reducer
// ---------------------------------------------------------------------------

#[test]
fn phone_numbers_are_normalized() {
    assert_eq!(normalize_phone("+1 (234) 567-89-00"), "+12345678900");
    assert_eq!(normalize_phone("  79991234567"), "79991234567");
    assert_eq!(normalize_phone("12+34"), "1234");
    assert_eq!(normalize_phone("abc"), "");
}

#[test]
fn the_sign_in_flow_emits_the_right_commands() {
    let mut state = AppState::new();
    state.now = NOW;
    assert_eq!(state.dispatch(Action::SubmitPhone), vec![]);
    assert!(state.toast.as_ref().unwrap().error);

    state.dispatch(Action::InputChanged { id: "phone".into(), value: "+1 234 567".into() });
    assert_eq!(
        state.dispatch(Action::SubmitPhone),
        vec![Command::SendCode { phone: "+1234567".into() }]
    );
    assert!(state.busy);

    state.apply(Event::CodeSent { phone_code_hash: "hash".into() });
    assert_eq!(state.auth, AuthStep::Code { phone_code_hash: "hash".into() });
    assert!(!state.busy);

    state.dispatch(Action::InputChanged { id: "code".into(), value: " 12345 ".into() });
    assert_eq!(
        state.dispatch(Action::SubmitCode),
        vec![Command::SignIn {
            phone: "+1234567".into(),
            phone_code_hash: "hash".into(),
            code: "12345".into(),
        }]
    );

    let commands = state.apply(Event::SignedIn { user: user(1, "Me", "Myself") });
    assert_eq!(commands, vec![Command::LoadDialogs { limit: 40 }]);
    assert_eq!(state.auth, AuthStep::Ready);
    assert_eq!(state.screen, Screen::ChatList);
}

#[test]
fn an_empty_code_is_rejected() {
    let mut state = AppState::new();
    state.apply(Event::CodeSent { phone_code_hash: "hash".into() });
    assert_eq!(state.dispatch(Action::SubmitCode), vec![]);
    assert_eq!(state.toast.as_ref().unwrap().message, "Enter the code");
    // The code step is the only one that accepts a code.
    state.auth = AuthStep::Phone;
    state.code = "12345".into();
    assert_eq!(state.dispatch(Action::SubmitCode), vec![]);
}

#[test]
fn a_new_number_asks_for_a_name() {
    let mut state = AppState::new();
    state.phone = "+1234567".into();
    state.apply(Event::SignUpRequired { phone_code_hash: "hash".into() });
    assert_eq!(state.dispatch(Action::SubmitName), vec![]);
    state.dispatch(Action::InputChanged { id: "first_name".into(), value: " Ada ".into() });
    state.dispatch(Action::InputChanged { id: "last_name".into(), value: "Lovelace".into() });
    assert_eq!(
        state.dispatch(Action::SubmitName),
        vec![Command::SignUp {
            phone: "+1234567".into(),
            phone_code_hash: "hash".into(),
            first_name: "Ada".into(),
            last_name: "Lovelace".into(),
        }]
    );
}

#[test]
fn back_returns_to_the_phone_number() {
    let mut state = AppState::new();
    state.apply(Event::CodeSent { phone_code_hash: "hash".into() });
    state.dispatch(Action::Back);
    assert_eq!(state.auth, AuthStep::Phone);
    assert_eq!(state.screen, Screen::Auth);
}

#[test]
fn opening_a_chat_loads_its_history_and_marks_it_read() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    state.apply(Event::Dialogs { chats: vec![chat(peer, "Alice", Some(("hi", NOW - 10)), 3)] });
    state.apply(Event::History {
        peer,
        messages: vec![message(5, peer, "hi", NOW - 10, false)],
        more: false,
    });
    let commands = state.dispatch(Action::OpenChat { peer });
    assert_eq!(
        commands,
        vec![
            Command::LoadHistory { peer, limit: 40, offset_id: 0 },
            Command::ReadHistory { peer, max_id: 5 },
        ]
    );
    assert_eq!(state.screen, Screen::Chat { peer });
    assert_eq!(state.chat(peer).unwrap().unread, 0);
    assert!(state.loading.contains(&peer));
    state.dispatch(Action::Back);
    assert_eq!(state.screen, Screen::ChatList);
}

#[test]
fn older_messages_are_requested_from_the_oldest_one() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    state.apply(Event::History {
        peer,
        messages: vec![message(3, peer, "b", NOW - 1, false), message(2, peer, "a", NOW - 2, false)],
        more: true,
    });
    assert_eq!(
        state.dispatch(Action::LoadMore { peer }),
        vec![Command::LoadHistory { peer, limit: 40, offset_id: 2 }]
    );
    assert!(state.loading.contains(&peer));
}

#[test]
fn sending_a_message_is_optimistic() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    state.apply(Event::Dialogs { chats: vec![chat(peer, "Alice", None, 0)] });
    state.dispatch(Action::OpenChat { peer });
    state.dispatch(Action::InputChanged { id: "composer".into(), value: "  hello  ".into() });
    assert_eq!(state.draft(peer), "  hello  ");
    let commands = state.dispatch(Action::SendMessage { peer });
    assert_eq!(
        commands,
        vec![Command::SendMessage { peer, text: "hello".into(), local_id: 1 }]
    );
    assert_eq!(state.draft(peer), "");
    let messages = state.messages(peer);
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].status, MessageStatus::Sending);
    assert_eq!(messages[0].id, 0);
    assert_eq!(state.chat(peer).unwrap().last_message.as_ref().unwrap().text, "hello");

    state.apply(Event::MessageSent { peer, local_id: 1, id: 42, date: NOW + 1 });
    let messages = state.messages(peer);
    assert_eq!(
        (messages[0].id, messages[0].status, messages[0].date),
        (42, MessageStatus::Sent, NOW + 1)
    );

    state.apply(Event::MessageFailed { peer, local_id: 1, error: "no network".into() });
    assert_eq!(state.messages(peer)[0].status, MessageStatus::Failed);
    assert_eq!(state.toast.as_ref().unwrap().message, "no network");

    assert_eq!(
        state.dispatch(Action::RetryMessage { peer, local_id: 1 }),
        vec![Command::SendMessage { peer, text: "hello".into(), local_id: 1 }]
    );
    assert_eq!(state.messages(peer)[0].status, MessageStatus::Sending);
    assert!(state.toast.is_none());
}

#[test]
fn empty_drafts_send_nothing() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    state.dispatch(Action::OpenChat { peer });
    state.dispatch(Action::InputChanged { id: "composer".into(), value: "   ".into() });
    assert_eq!(state.dispatch(Action::SendMessage { peer }), vec![]);
    assert!(state.messages(peer).is_empty());
}

#[test]
fn new_messages_move_a_chat_up_and_count_as_unread() {
    let mut state = signed_in();
    let alice = PeerId::user(7);
    let bob = PeerId::user(8);
    state.apply(Event::Dialogs {
        chats: vec![
            chat(alice, "Alice", Some(("old", NOW - 100)), 0),
            chat(bob, "Bob", Some(("older", NOW - 200)), 0),
        ],
    });
    assert_eq!(state.chats[0].peer, alice);

    state.apply(Event::NewMessage { message: message(9, bob, "fresh", NOW, false), chat: None });
    assert_eq!(state.chats[0].peer, bob);
    assert_eq!(state.chats[0].unread, 1);
    assert_eq!(state.chats[0].last_message.as_ref().unwrap().text, "fresh");
    assert_eq!(state.messages(bob).len(), 1);

    // While the chat is open the message is read right away.
    state.dispatch(Action::OpenChat { peer: bob });
    let commands = state.apply(Event::NewMessage {
        message: message(10, bob, "second", NOW + 1, false),
        chat: None,
    });
    assert_eq!(commands, vec![Command::ReadHistory { peer: bob, max_id: 10 }]);
    assert_eq!(state.chat(bob).unwrap().unread, 0);
}

#[test]
fn a_message_from_an_unknown_chat_creates_it() {
    let mut state = signed_in();
    let group = PeerId::chat(100);
    let mut described = chat(group, "Team", None, 0);
    described.members = Some(12);
    state.apply(Event::NewMessage {
        message: message(1, group, "hi there", NOW, false),
        chat: Some(described),
    });
    assert_eq!(state.chats.len(), 1);
    assert_eq!(state.chats[0].title, "Team");
    assert_eq!(state.chats[0].unread, 1);
    assert_eq!(state.chats[0].last_message.as_ref().unwrap().text, "Alice: hi there");
}

#[test]
fn history_merges_and_stays_sorted() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    state.apply(Event::History {
        peer,
        messages: vec![message(3, peer, "c", NOW - 1, false), message(1, peer, "a", NOW - 3, false)],
        more: true,
    });
    state.apply(Event::History {
        peer,
        messages: vec![
            message(2, peer, "b", NOW - 2, false),
            message(3, peer, "c edited", NOW - 1, false),
        ],
        more: false,
    });
    let ids: Vec<i32> = state.messages(peer).iter().map(|message| message.id).collect();
    assert_eq!(ids, vec![1, 2, 3]);
    assert_eq!(state.messages(peer)[2].text.text, "c edited");
    assert_eq!(state.more.get(&peer), Some(&false));
    assert!(!state.loading.contains(&peer));
}

#[test]
fn the_other_side_reading_our_messages_marks_them() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    state.apply(Event::Dialogs { chats: vec![chat(peer, "Alice", None, 0)] });
    let mut mine = message(4, peer, "mine", NOW - 1, true);
    mine.status = MessageStatus::Sent;
    state.apply(Event::History { peer, messages: vec![mine], more: false });
    state.apply(Event::ReadHistory { peer, max_id: 4, outbox: true, unread: None });
    assert_eq!(state.messages(peer)[0].status, MessageStatus::Read);
    assert_eq!(state.chat(peer).unwrap().last_message.as_ref().unwrap().status, MessageStatus::Read);

    state.apply(Event::ReadHistory { peer, max_id: 4, outbox: false, unread: Some(2) });
    assert_eq!(state.chat(peer).unwrap().unread, 2);
}

#[test]
fn deleting_messages_updates_the_preview() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    state.apply(Event::Dialogs { chats: vec![chat(peer, "Alice", None, 0)] });
    state.apply(Event::History {
        peer,
        messages: vec![
            message(1, peer, "first", NOW - 2, false),
            message(2, peer, "second", NOW - 1, false),
        ],
        more: false,
    });
    assert_eq!(state.chat(peer).unwrap().last_message.as_ref().unwrap().text, "second");
    state.apply(Event::MessagesDeleted { peer, ids: vec![2] });
    assert_eq!(state.messages(peer).len(), 1);
    assert_eq!(state.chat(peer).unwrap().last_message.as_ref().unwrap().text, "first");
    state.apply(Event::MessagesDeleted { peer, ids: vec![1] });
    assert!(state.chat(peer).unwrap().last_message.is_none());
}

#[test]
fn typing_expires_with_the_clock() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    state.apply(Event::Typing { peer, user_id: 7, name: Some("Alice".into()) });
    assert_eq!(state.typing.get(&peer).unwrap().name.as_deref(), Some("Alice"));
    state.apply(Event::Tick { now: NOW + 7 });
    assert!(state.typing.is_empty());
}

#[test]
fn user_status_reaches_the_chat_list() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    state.apply(Event::Dialogs { chats: vec![chat(peer, "Alice", None, 0)] });
    state.apply(Event::UserStatus { user_id: 7, online: true });
    assert_eq!(state.chat(peer).unwrap().online, Some(true));
    state.apply(Event::UserStatus { user_id: 1, online: true });
    assert_eq!(state.user.as_ref().unwrap().online, Some(true));
}

#[test]
fn the_search_filters_the_chat_list() {
    let mut state = signed_in();
    let alice = PeerId::user(7);
    let bob = PeerId::user(8);
    state.apply(Event::Dialogs {
        chats: vec![
            chat(alice, "Alice", Some(("hello there", NOW)), 0),
            chat(bob, "Bob", Some(("bye", NOW - 1)), 0),
        ],
    });
    assert_eq!(state.visible_chats().len(), 2);
    state.search = "ALI".into();
    assert_eq!(state.visible_chats().len(), 1);
    assert_eq!(state.visible_chats()[0].peer, alice);
    state.search = "bye".into();
    assert_eq!(state.visible_chats()[0].peer, bob);
    state.search = "zzz".into();
    assert!(state.visible_chats().is_empty());
}

#[test]
fn the_theme_switches_and_logging_out_resets_everything() {
    let mut state = signed_in();
    state.apply(Event::Dialogs { chats: vec![chat(PeerId::user(7), "Alice", None, 0)] });
    assert!(!state.theme.dark);
    state.dispatch(Action::SwitchTheme);
    assert!(state.theme.dark);
    assert_eq!(state.dispatch(Action::LogOut), vec![Command::LogOut]);
    state.apply(Event::LoggedOut);
    assert_eq!(state.screen, Screen::Auth);
    assert_eq!(state.auth, AuthStep::Phone);
    assert!(state.chats.is_empty());
    assert!(state.user.is_none());
    assert_eq!(state.toast.as_ref().unwrap().message, "Signed out");
}

#[test]
fn toasts_appear_and_go_away() {
    let mut state = signed_in();
    state.apply(Event::Error { message: "boom".into() });
    assert_eq!(state.toast.as_ref().unwrap().message, "boom");
    state.apply(Event::Tick { now: NOW + 100 });
    assert!(state.toast.is_some(), "errors stay until they are dismissed");
    state.dispatch(Action::DismissToast);
    assert!(state.toast.is_none());

    // An informational toast disappears when its time is up.
    state.apply(Event::LoggedOut);
    let expires = state.toast.as_ref().unwrap().until.expect("a time limit");
    state.apply(Event::Tick { now: expires - 1 });
    assert!(state.toast.is_some());
    state.apply(Event::Tick { now: expires });
    assert!(state.toast.is_none());
}

// ---------------------------------------------------------------------------
// JSON and the protocol
// ---------------------------------------------------------------------------

#[test]
fn json_round_trips() {
    let value = Json::Object(vec![
        ("name".into(), Json::String("VDSgram \"Rust\"".into())),
        ("line".into(), Json::String("a\nb\tc".into())),
        ("emoji".into(), Json::String("😀".into())),
        ("count".into(), Json::Int(-42)),
        ("ratio".into(), Json::Float(1.5)),
        ("whole".into(), Json::Float(2.0)),
        ("ok".into(), Json::Bool(true)),
        ("nothing".into(), Json::Null),
        ("list".into(), Json::Array(vec![Json::Int(1), Json::Int(2)])),
        ("nested".into(), Json::Object(vec![("deep".into(), Json::Array(vec![Json::Null]))])),
    ]);
    let text = value.to_string();
    assert_eq!(Json::parse(&text).unwrap(), value);
    assert!(text.contains("\\n"));
    assert!(text.contains("\"whole\":2.0"));
    assert_eq!(Json::parse("  [ 1 , 2 ]  ").unwrap(), Json::Array(vec![Json::Int(1), Json::Int(2)]));
}

#[test]
fn json_reads_escapes_and_surrogate_pairs() {
    let value = Json::parse(r#"{"a":"\u0041\u00e9\ud83d\ude00\/","b":"\b\f"}"#).unwrap();
    assert_eq!(value.get("a").unwrap().as_str(), Some("Aé😀/"));
    assert_eq!(value.get("b").unwrap().as_str(), Some("\u{8}\u{c}"));
    assert_eq!(Json::parse("1e3").unwrap().as_f64(), Some(1000.0));
    assert_eq!(Json::parse("-1.5").unwrap(), Json::Float(-1.5));
}

#[test]
fn json_rejects_malformed_documents() {
    for text in ["", "{", "{\"a\":}", "[1,]", "\"abc", "tru", "01x", "{\"a\":1}x", "[1 2]"] {
        assert!(Json::parse(text).is_err(), "{:?} must not parse", text);
    }
    let deep = "[".repeat(100) + &"]".repeat(100);
    assert!(Json::parse(&deep).is_err());
    assert!(Json::parse("{\"a\":1}").is_ok());
}

#[test]
fn json_objects_can_be_built_and_read() {
    let mut value = Json::object();
    value.set("a", Json::Int(1));
    value.set("b", Json::from("text"));
    value.set("a", Json::Int(2));
    assert_eq!(value.get("a").unwrap().as_i64(), Some(2));
    assert_eq!(value.get("b").unwrap().as_str(), Some("text"));
    assert!(value.get("c").is_none());
    assert_eq!(Json::Int(5).as_i64(), Some(5));
    assert_eq!(Json::Float(5.0).as_i64(), Some(5));
    assert_eq!(Json::Float(5.5).as_i64(), None);
    assert_eq!(Json::Bool(true).as_bool(), Some(true));
    assert!(Json::Null.is_null());
    assert_eq!(Json::String("x".into()).as_array(), None);
}

#[test]
fn actions_round_trip_through_json() {
    let peer = PeerId::channel(1_234_567_890_123);
    let actions = vec![
        Action::InputChanged { id: "composer".into(), value: "hi 😀".into() },
        Action::SubmitPhone,
        Action::SubmitCode,
        Action::SubmitName,
        Action::OpenChat { peer },
        Action::Back,
        Action::Refresh,
        Action::LoadMore { peer },
        Action::SendMessage { peer },
        Action::RetryMessage { peer, local_id: -77 },
        Action::DeleteMessage { peer, id: 42 },
        Action::OpenSettings,
        Action::SwitchTheme,
        Action::LogOut,
        Action::DismissToast,
    ];
    for action in actions {
        let json = action_to_json(&action);
        assert_eq!(action_from_json(&json).unwrap(), action);
        let text = json.to_string();
        assert_eq!(action_from_json(&Json::parse(&text).unwrap()).unwrap(), action);
    }
    assert!(action_from_json(&Json::parse(r#"{"type":"fly"}"#).unwrap()).is_err());
    assert!(action_from_json(&Json::parse(r#"{"type":"open_chat"}"#).unwrap()).is_err());
    let json = action_to_json(&Action::OpenChat { peer });
    assert_eq!(json.get("peer").unwrap().as_str(), Some("ch1234567890123"));
}

#[test]
fn events_round_trip_through_json() {
    let peer = PeerId::user(7);
    let mut rich = message(5, peer, "look", NOW, false);
    rich.text = FormattedText::new(
        "look",
        vec![Entity {
            kind: EntityKind::TextUrl,
            offset: 0,
            length: 4,
            url: Some("https://example.com".into()),
            language: None,
        }],
    );
    rich.attachment = Some(Attachment::Photo {
        width: 800,
        height: 600,
        caption: Some(FormattedText::new("a caption", vec![entity(EntityKind::Bold, 2, 7)])),
    });
    let events = vec![
        Event::Tick { now: NOW },
        Event::Connection(ConnectionState::Ready),
        Event::CodeSent { phone_code_hash: "hash".into() },
        Event::SignUpRequired { phone_code_hash: "hash".into() },
        Event::SignedIn { user: user(1, "Me", "Myself") },
        Event::SignedUp { user: user(1, "Me", "") },
        Event::LoggedOut,
        Event::Dialogs { chats: vec![chat(peer, "Alice", Some(("hi", NOW)), 2)] },
        Event::History { peer, messages: vec![message(1, peer, "hi", NOW, false)], more: true },
        Event::NewMessage { message: rich, chat: Some(chat(peer, "Alice", None, 0)) },
        Event::MessageSent { peer, local_id: 3, id: 9, date: NOW },
        Event::MessageFailed { peer, local_id: 3, error: "boom".into() },
        Event::MessageEdited { message: message(1, peer, "edited", NOW, false) },
        Event::MessagesDeleted { peer, ids: vec![1, 2] },
        Event::ReadHistory { peer, max_id: 5, outbox: true, unread: Some(1) },
        Event::UserStatus { user_id: 7, online: true },
        Event::Typing { peer, user_id: 7, name: Some("Alice".into()) },
        Event::Error { message: "boom".into() },
    ];
    for event in events {
        let json = event_to_json(&event);
        assert_eq!(event_from_json(&json).unwrap(), event);
        let text = json.to_string();
        assert_eq!(event_from_json(&Json::parse(&text).unwrap()).unwrap(), event);
    }
    assert!(event_from_json(&Json::parse(r#"{"type":"tick"}"#).unwrap()).is_err());
    assert!(event_from_json(&Json::parse(r#"{"type":"nope"}"#).unwrap()).is_err());
}

#[test]
fn commands_serialize() {
    let json = command_to_json(&Command::LoadHistory {
        peer: PeerId::user(7),
        limit: 40,
        offset_id: 0,
    });
    assert_eq!(json.get("type").unwrap().as_str(), Some("load_history"));
    assert_eq!(json.get("peer").unwrap().as_str(), Some("u7"));
    assert_eq!(json.get("limit").unwrap().as_i64(), Some(40));
    let json = command_to_json(&Command::DeleteMessages { peer: PeerId::chat(9), ids: vec![1, 2] });
    assert_eq!(json.get("ids").unwrap().as_array().unwrap().len(), 2);
    let json = command_to_json(&Command::SendMessage {
        peer: PeerId::user(7),
        text: "hi".into(),
        local_id: 5,
    });
    assert_eq!(json.get("local_id").unwrap().as_i64(), Some(5));
}

#[test]
fn the_view_tree_serializes_with_its_actions() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    state.apply(Event::Dialogs { chats: vec![chat(peer, "Alice", Some(("hi", NOW)), 2)] });
    let json = node_to_json(&view(&state));
    let text = json.to_string();
    assert!(text.contains("\"type\":\"tap\""));
    assert!(text.contains("\"type\":\"open_chat\""));
    assert!(text.contains("\"peer\":\"u7\""));
    assert!(text.contains("Alice"));
    assert!(text.contains("\"type\":\"badge\""));
    assert!(text.contains("\"text\":\"2\""));
    // The tree is valid JSON, so the Android side can read it.
    assert_eq!(Json::parse(&text).unwrap(), json);
}

// ---------------------------------------------------------------------------
// The text renderer
// ---------------------------------------------------------------------------

#[test]
fn the_text_renderer_shows_the_chat_list() {
    let mut state = signed_in();
    state.apply(Event::Connection(ConnectionState::Ready));
    let peer = PeerId::user(7);
    state.apply(Event::Dialogs {
        chats: vec![chat(peer, "Alice", Some(("hi there", NOW - 60)), 3)],
    });
    let text = render_text(&view(&state), &plain(60));
    assert!(text.contains("VDSgram"));
    assert!(text.contains("Connected"));
    assert!(text.contains("Alice"));
    assert!(text.contains("hi there"));
    assert!(text.contains("22:12"));
    assert!(text.contains("[3]"));
    assert!(text.contains("[Settings]"));
    for line in text.lines() {
        assert!(line.chars().count() <= 60, "line too long: {:?}", line);
    }
}

#[test]
fn the_text_renderer_shows_a_conversation() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    state.apply(Event::Dialogs { chats: vec![chat(peer, "Alice", None, 0)] });
    state.dispatch(Action::OpenChat { peer });
    state.apply(Event::History {
        peer,
        messages: vec![
            message(1, peer, "hello", NOW - 86_400, false),
            message(2, peer, "hi!", NOW - 60, true),
        ],
        more: true,
    });
    state.dispatch(Action::InputChanged { id: "composer".into(), value: "typing".into() });
    let text = render_text(&view(&state), &plain(50));
    assert!(text.contains("Alice"));
    assert!(text.contains("Yesterday"));
    assert!(text.contains("Today"));
    assert!(text.contains("hello"));
    assert!(text.contains("hi!"));
    assert!(text.contains("[Load older messages]"));
    assert!(text.contains("typing▏"));
    assert!(text.contains("[Send]"));
    for line in text.lines() {
        assert!(line.chars().count() <= 50, "line too long: {:?}", line);
    }
}

#[test]
fn the_text_renderer_wraps_long_lines() {
    let long = "word ".repeat(40);
    let node = Node::text(long.trim()).with_style(Style::default().width(Size::Px(160.0)));
    let text = render_text(&node, &plain(40));
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.len() > 3);
    for line in &lines {
        assert!(line.chars().count() <= 20, "{:?}", line);
    }
}

#[test]
fn the_text_renderer_cuts_text_to_the_line_limit() {
    let node = Node::text("one two three four five six")
        .with_style(Style::default().width(Size::Px(64.0)).max_lines(1));
    let text = render_text(&node, &plain(40));
    assert_eq!(text.lines().count(), 1);
    assert!(text.contains('…'));
    assert!(text.trim_end().chars().count() <= 8, "{:?}", text);
}

#[test]
fn the_text_renderer_can_color_its_output() {
    let node = Node::text("hi").with_style(Style::default().color(Color::hex(0xff0000)).bold());
    assert_eq!(render_text(&node, &plain(20)), "hi\n");
    let colored = render_text(&node, &TextOptions { width: 20, colors: true });
    assert!(colored.contains("\x1b[1;38;2;255;0;0m"));
    assert!(colored.contains("hi"));
}

#[test]
fn the_auth_screen_asks_for_a_phone_number() {
    let mut state = AppState::new();
    state.apply(Event::Connection(ConnectionState::Connecting));
    let text = render_text(&view(&state), &plain(60));
    assert!(text.contains("Your phone number"));
    assert!(text.contains("Connecting…"));
    assert!(text.contains("Phone number"));
    assert!(text.contains("▏"));
    assert!(text.contains("[Next]"));

    state.apply(Event::CodeSent { phone_code_hash: "hash".into() });
    let text = render_text(&view(&state), &plain(60));
    assert!(text.contains("Enter the code"));
    assert!(text.contains("[Sign in]"));
}

#[test]
fn a_failed_message_can_be_retried_or_deleted() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    state.apply(Event::Dialogs { chats: vec![chat(peer, "Alice", None, 0)] });
    state.dispatch(Action::OpenChat { peer });
    state.dispatch(Action::InputChanged { id: "composer".into(), value: "oops".into() });
    state.dispatch(Action::SendMessage { peer });
    state.apply(Event::MessageFailed { peer, local_id: 1, error: "no network".into() });
    let text = render_text(&view(&state), &plain(60));
    assert!(text.contains("[Retry]"));
    assert!(text.contains("[Delete]"));
    assert!(text.contains("no network"));
}

#[test]
fn the_settings_screen_shows_the_account() {
    let mut state = signed_in();
    state.dispatch(Action::OpenSettings);
    let text = render_text(&view(&state), &plain(60));
    assert!(text.contains("Settings"));
    assert!(text.contains("Me Myself"));
    assert!(text.contains("@user"));
    assert!(text.contains("[Dark theme]"));
    assert!(text.contains("[Log out]"));
    state.dispatch(Action::SwitchTheme);
    let text = render_text(&view(&state), &plain(60));
    assert!(text.contains("[Light theme]"));
}

#[test]
fn password_challenge_uses_secure_input_and_clears_password() {
    let mut state = AppState::new();
    state.code = "12345".into();
    state.apply(Event::PasswordRequired { hint: Some("a hint".into()) });
    assert!(state.code.is_empty());
    assert_eq!(state.auth, AuthStep::Password { hint: Some("a hint".into()) });
    let view_json = node_to_json(&view(&state)).to_string();
    assert!(view_json.contains("\"id\":\"password\""));
    assert!(view_json.contains("\"secure\":true"));
    assert_eq!(state.dispatch(Action::SubmitPassword), Vec::<Command>::new());
    state.dispatch(Action::InputChanged { id: "password".into(), value: " password ".into() });
    assert_eq!(state.dispatch(Action::SubmitPassword), vec![Command::CheckPassword { password: " password ".into() }]);
    assert!(state.password.is_empty());
    state.apply(Event::Error { message: "Wrong password".into() });
    assert!(!state.busy);
    state.dispatch(Action::InputChanged { id: "password".into(), value: "try again".into() });
    state.dispatch(Action::Back);
    assert!(state.password.is_empty());
    assert_eq!(state.auth, AuthStep::Phone);
}

#[test]
fn password_challenge_protocol_round_trips() {
    for hint in [None, Some("remember".to_string())] {
        let event = Event::PasswordRequired { hint };
        assert_eq!(event_from_json(&event_to_json(&event)).unwrap(), event);
    }
    assert_eq!(action_from_json(&action_to_json(&Action::SubmitPassword)).unwrap(), Action::SubmitPassword);
}

#[test]
fn remote_deletion_waits_for_server_confirmation() {
    let mut state = signed_in();
    let peer = PeerId::user(7);
    let item = message(42, peer, "hello", NOW, false);
    state.apply(Event::History { peer, messages: vec![item], more: false });
    assert_eq!(state.dispatch(Action::DeleteMessage { peer, id: 42 }), vec![Command::DeleteMessages { peer, ids: vec![42] }]);
    assert!(state.messages(peer).iter().any(|message| message.id == 42));
    state.apply(Event::Error { message: "not deleted".into() });
    assert!(state.messages(peer).iter().any(|message| message.id == 42));
    state.apply(Event::MessagesDeleted { peer, ids: vec![42] });
    assert!(state.messages(peer).iter().all(|message| message.id != 42));
}
