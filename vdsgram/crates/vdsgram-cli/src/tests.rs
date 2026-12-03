//! Tests of the terminal client: the options, the commands against a fake
//! backend, the sign in flow and the interactive session.

use std::collections::VecDeque;
use std::io::Cursor;
use std::path::PathBuf;
use std::time::Duration;

use vdsgram_android::backend::{Backend, CodeSent, History, Sent, SignIn};
use vdsgram_android::convert::Directory;
use vdsgram_android::vdsgram_client::updates::ParsedUpdates;
use vdsgram_android::vdsgram_client::ClientError;
use vdsgram_ui::{
    Chat, ChatKind, Event, FormattedText, Message, MessageStatus, PeerId, PeerKind, Screen, User,
};

use crate::app::{self, App, NOT_SIGNED_IN};
use crate::options::{Command, Options, USAGE};
use crate::repl;

const NOW: i32 = 1_700_000_000;
const WIDTH: usize = 48;

// ---------------------------------------------------------------------------
// Objects of the interface
// ---------------------------------------------------------------------------

fn ui_user() -> User {
    User {
        id: 1,
        first_name: "VDSgram".to_string(),
        last_name: "User".to_string(),
        username: Some("vdsgram".to_string()),
        phone: None,
        bot: false,
        online: Some(true),
    }
}

fn ui_chat(peer: PeerId, title: &str) -> Chat {
    Chat {
        peer,
        title: title.to_string(),
        kind: match peer.kind {
            PeerKind::User => ChatKind::Private,
            PeerKind::Chat => ChatKind::Group,
            PeerKind::Channel => ChatKind::Channel,
        },
        last_message: None,
        unread: 0,
        pinned: false,
        muted: false,
        online: None,
        members: None,
    }
}

fn ui_message(id: i32, peer: PeerId, text: &str) -> Message {
    Message {
        id,
        local_id: 0,
        peer,
        from_id: Some(7),
        from_name: Some("Ada Lovelace".to_string()),
        text: FormattedText::plain(text),
        date: NOW - 30,
        edit_date: None,
        out: false,
        status: MessageStatus::Read,
        reply_to: None,
        attachment: None,
        forward_from: None,
    }
}

// ---------------------------------------------------------------------------
// A backend that answers from a script
// ---------------------------------------------------------------------------

struct Fake {
    connected: bool,
    directory: Directory,
    calls: Vec<String>,
    updates: VecDeque<ParsedUpdates>,
    /// What the next call answers with.
    error: Option<ClientError>,
    /// Every call fails with a timeout.
    fail_all: bool,
    chats: Vec<Chat>,
    messages: Vec<Message>,
    more: bool,
    sign_up_required: bool,
}

impl Default for Fake {
    fn default() -> Self {
        Fake {
            connected: false,
            directory: Directory::default(),
            calls: Vec::new(),
            updates: VecDeque::new(),
            error: None,
            fail_all: false,
            chats: Vec::new(),
            messages: Vec::new(),
            more: false,
            sign_up_required: false,
        }
    }
}

impl Fake {
    /// Whether this call should fail.
    fn check(&mut self) -> Result<(), ClientError> {
        if self.fail_all {
            return Err(ClientError::Timeout);
        }
        match self.error.take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Backend for Fake {
    fn is_connected(&self) -> bool {
        self.connected
    }

    fn connect(&mut self) -> Result<(), ClientError> {
        self.calls.push("connect".to_string());
        self.check()?;
        self.connected = true;
        Ok(())
    }

    fn disconnect(&mut self) {
        self.connected = false;
    }

    fn forget(&mut self) {
        self.calls.push("forget".to_string());
        self.connected = false;
    }

    fn poll(&mut self, _timeout: Duration) -> Result<Vec<ParsedUpdates>, ClientError> {
        self.check()?;
        Ok(self.updates.drain(..).collect())
    }

    fn random_id(&mut self) -> i64 {
        0x1234
    }

    fn send_code(&mut self, phone: &str) -> Result<CodeSent, ClientError> {
        self.calls.push(format!("send_code {}", phone));
        self.check()?;
        Ok(CodeSent::Sent { phone_code_hash: "hash".to_string() })
    }

    fn sign_in(&mut self, phone: &str, hash: &str, code: &str) -> Result<SignIn, ClientError> {
        self.calls.push(format!("sign_in {} {} {}", phone, hash, code));
        self.check()?;
        if self.sign_up_required {
            Ok(SignIn::SignUpRequired)
        } else {
            Ok(SignIn::Authorized(ui_user()))
        }
    }

    fn sign_up(
        &mut self,
        phone: &str,
        hash: &str,
        first_name: &str,
        last_name: &str,
    ) -> Result<User, ClientError> {
        self.calls.push(format!("sign_up {} {} {} {}", phone, hash, first_name, last_name));
        self.check()?;
        Ok(ui_user())
    }

    fn log_out(&mut self) -> Result<(), ClientError> {
        self.calls.push("log_out".to_string());
        self.check()
    }

    fn dialogs(&mut self, limit: i32) -> Result<Vec<Chat>, ClientError> {
        self.calls.push(format!("dialogs {}", limit));
        self.check()?;
        Ok(self.chats.clone())
    }

    fn history(&mut self, peer: PeerId, limit: i32, offset_id: i32) -> Result<History, ClientError> {
        self.calls.push(format!("history {} {} {}", peer, limit, offset_id));
        self.check()?;
        Ok(History { messages: self.messages.clone(), more: self.more })
    }

    fn send_message(&mut self, peer: PeerId, text: &str, random_id: i64) -> Result<Sent, ClientError> {
        self.calls.push(format!("send {} {} {}", peer, text, random_id));
        self.check()?;
        Ok(Sent { id: 1, date: NOW })
    }

    fn read_history(&mut self, peer: PeerId, max_id: i32) -> Result<(), ClientError> {
        self.calls.push(format!("read {} {}", peer, max_id));
        self.check()
    }

    fn delete_messages(&mut self, peer: PeerId, ids: &[i32]) -> Result<(), ClientError> {
        self.calls.push(format!("delete {} {:?}", peer, ids));
        self.check()
    }

    fn directory(&self) -> &Directory {
        &self.directory
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn app(fake: Fake) -> App<Fake> {
    App::with_clock(fake, WIDTH, false, Box::new(|| NOW))
}

/// An app whose session is signed in; the dialogs come from the backend.
fn signed_in(fake: Fake) -> App<Fake> {
    let app = app(fake);
    let _ = app.runtime.shared().apply(Event::SignedIn { user: ui_user() });
    app
}

fn ada() -> Chat {
    ui_chat(PeerId::user(7), "Ada Lovelace")
}

/// A signed in app with one chat, already loaded.
fn with_chat() -> App<Fake> {
    let app = signed_in(Fake { chats: vec![ada()], ..Fake::default() });
    let _ = app.runtime.shared().apply(Event::Dialogs { chats: vec![ada()] });
    app
}

fn args(list: &[&str]) -> Vec<String> {
    list.iter().map(|text| text.to_string()).collect()
}

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let pairs: Vec<(String, String)> =
        pairs.iter().map(|(key, value)| (key.to_string(), value.to_string())).collect();
    move |name| {
        pairs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    }
}

/// Runs the sign in flow and returns what it answered, what it printed and
/// the app it left behind.
fn session(input: &str, fake: Fake) -> (Result<String, String>, String, App<Fake>) {
    let mut app = app(fake);
    let mut reader = Cursor::new(input.as_bytes());
    let mut output: Vec<u8> = Vec::new();
    let result = app::auth(&mut app, &mut reader, &mut output);
    (result, String::from_utf8(output).unwrap(), app)
}

/// Runs an interactive session and returns what it printed and the app it
/// left behind.
fn talk(input: &str, mut app: App<Fake>) -> (String, App<Fake>) {
    let mut reader = Cursor::new(input.as_bytes());
    let mut output: Vec<u8> = Vec::new();
    repl::run(&mut app, &mut reader, &mut output).unwrap();
    (String::from_utf8(output).unwrap(), app)
}

fn called(app: &App<Fake>, call: &str) -> bool {
    app.runtime.backend().calls.iter().any(|known| known == call)
}

// ---------------------------------------------------------------------------
// The command line
// ---------------------------------------------------------------------------

#[test]
fn options_default_to_the_interactive_session() {
    let options = Options::parse(
        &args(&["--api-id", "123", "--api-hash", "hash", "--data-dir", "/keys"]),
        &env(&[]),
        false,
    )
    .unwrap();
    assert_eq!(options.command, Command::Repl);
    assert_eq!(options.width, 80);
    assert!(!options.colors);
    assert_eq!(options.config.api_id, 123);
    assert_eq!(options.config.api_hash, "hash");
    assert_eq!(options.config.data_dir, Some(PathBuf::from("/keys")));
    assert!(!options.config.test_mode);
    assert_eq!(options.config.dc_id, 0);
    assert_eq!(options.config.timeout_ms, 30_000);
    assert_eq!(options.config.device_model, "VDSgram CLI");
    assert_eq!(options.config.app_version, crate::VERSION);
    assert_eq!(options.config.lang_code, "en");
}

#[test]
fn options_come_from_the_environment() {
    let options = Options::parse(
        &args(&[]),
        &env(&[
            ("VDSGRAM_API_ID", "7"),
            ("VDSGRAM_API_HASH", "from-env"),
            ("VDSGRAM_DATA_DIR", "/env/keys"),
            ("VDSGRAM_TEST", "true"),
            ("COLUMNS", "120"),
        ]),
        true,
    )
    .unwrap();
    assert_eq!(options.config.api_id, 7);
    assert_eq!(options.config.api_hash, "from-env");
    assert_eq!(options.config.data_dir, Some(PathBuf::from("/env/keys")));
    assert!(options.config.test_mode);
    assert_eq!(options.width, 120);
    assert!(options.colors);
}

#[test]
fn options_fall_back_to_the_home_directory() {
    let options = Options::parse(
        &args(&["--api-id", "1", "--api-hash", "h"]),
        &env(&[("HOME", "/home/ada")]),
        false,
    )
    .unwrap();
    assert_eq!(options.config.data_dir, Some(PathBuf::from("/home/ada/.vdsgram")));
}

#[test]
fn options_need_credentials_and_a_place_for_the_keys() {
    let missing = Options::parse(&args(&[]), &env(&[]), false).unwrap_err();
    assert!(missing.contains("api_id"), "{}", missing);
    let no_home =
        Options::parse(&args(&["--api-id", "1", "--api-hash", "h"]), &env(&[]), false).unwrap_err();
    assert!(no_home.contains("data-dir"), "{}", no_home);

    for (list, expected) in [(vec!["help"], Command::Help), (vec!["version"], Command::Version)] {
        let options = Options::parse(&args(&list), &env(&[]), false).unwrap();
        assert_eq!(options.command, expected);
    }
    assert_eq!(Options::parse(&args(&["--help"]), &env(&[]), false).unwrap().command, Command::Help);
    assert_eq!(Options::parse(&args(&["-V"]), &env(&[]), false).unwrap().command, Command::Version);
}

#[test]
fn options_understand_every_command() {
    let base = ["--api-id", "1", "--api-hash", "h", "--data-dir", "/keys"];
    let parse = |list: &[&str]| {
        let mut all = base.to_vec();
        all.extend_from_slice(list);
        Options::parse(&args(&all), &env(&[]), false).unwrap().command
    };
    assert_eq!(parse(&["check"]), Command::Check);
    assert_eq!(parse(&["tg", "auth"]), Command::TgAuth);
    assert_eq!(parse(&["tg", "chats"]), Command::TgChats);
    assert_eq!(parse(&["tg", "watch"]), Command::TgWatch);
    assert_eq!(parse(&["tg", "repl"]), Command::TgRepl);
    assert_eq!(parse(&["tg", "logout"]), Command::TgLogOut);
    assert_eq!(parse(&["tg", "read", "u7"]), Command::TgRead { peer: PeerId::user(7) });
    assert_eq!(parse(&["tg", "history", "u7"]), Command::TgHistory { peer: PeerId::user(7) });
    assert_eq!(parse(&["tg", "send", "c3", "hello"]), Command::TgSend { peer: PeerId::chat(3), text: "hello".into() });
    assert_eq!(parse(&["auth"]), Command::Auth);
    assert_eq!(parse(&["chats"]), Command::Chats);
    assert_eq!(parse(&["logout"]), Command::LogOut);
    assert_eq!(parse(&["repl"]), Command::Repl);
    assert_eq!(parse(&["history", "u7"]), Command::History { peer: PeerId::user(7) });
    assert_eq!(parse(&["read", "ch9"]), Command::Read { peer: PeerId::channel(9) });
    assert_eq!(
        parse(&["send", "c3", "hello", "world"]),
        Command::Send { peer: PeerId::chat(3), text: "hello world".to_string() }
    );
}

#[test]
fn peers_are_written_in_short_form() {
    assert_eq!(PeerId::parse("u1"), Some(PeerId::user(1)));
    assert_eq!(PeerId::parse("c2"), Some(PeerId::chat(2)));
    assert_eq!(PeerId::parse("ch3"), Some(PeerId::channel(3)));
    assert_eq!(PeerId::parse(" 42 "), Some(PeerId::user(42)));
    assert_eq!(PeerId::parse("x1"), None);
    assert_eq!(PeerId::parse("u"), None);
    assert_eq!(PeerId::parse(""), None);
}

#[test]
fn options_reject_what_they_cannot_use() {
    let base = ["--api-id", "1", "--api-hash", "h", "--data-dir", "/keys"];
    let error = |list: &[&str]| {
        let mut all = base.to_vec();
        all.extend_from_slice(list);
        Options::parse(&args(&all), &env(&[]), false).unwrap_err()
    };
    assert!(error(&["--nope"]).contains("unknown option"));
    assert!(error(&["--dc"]).contains("needs a value"));
    assert!(error(&["--dc", "x"]).contains("datacenter"));
    assert!(error(&["--width", "wide"]).contains("width"));
    assert!(error(&["history"]).contains("needs a peer"));
    assert!(error(&["history", "nope"]).contains("not a peer"));
    assert!(error(&["history", "u1", "u2"]).contains("one peer"));
    assert!(error(&["send", "u1"]).contains("text"));
    assert!(error(&["send", "u1", "  "]).contains("text"));
    assert!(error(&["send"]).contains("peer"));
    assert!(error(&["fly"]).contains("unknown command"));
}

#[test]
fn options_keep_their_numbers_in_range() {
    let options = Options::parse(
        &args(&[
            "--api-id",
            "1",
            "--api-hash",
            "h",
            "--data-dir",
            "/keys",
            "--width",
            "1",
            "--timeout",
            "0",
            "--dc",
            "-5",
        ]),
        &env(&[]),
        false,
    )
    .unwrap();
    assert_eq!(options.width, 20);
    assert_eq!(options.config.timeout_ms, 1_000);
    assert_eq!(options.config.dc_id, 0);

    let options = Options::parse(
        &args(&[
            "--api-id",
            "1",
            "--api-hash",
            "h",
            "--data-dir",
            "/keys",
            "--width",
            "10000",
            "--timeout",
            "999999",
            "--dc",
            "4",
            "--test",
            "--color",
        ]),
        &env(&[]),
        false,
    )
    .unwrap();
    assert_eq!(options.width, 400);
    assert_eq!(options.config.timeout_ms, 120_000);
    assert_eq!(options.config.dc_id, 4);
    assert!(options.config.test_mode);
    assert!(options.colors);
}

#[test]
fn flags_win_over_the_environment() {
    let options = Options::parse(
        &args(&[
            "--api-id",
            "1",
            "--api-hash",
            "h",
            "--data-dir",
            "/keys",
            "--no-color",
            "--width",
            "60",
        ]),
        &env(&[("COLUMNS", "120")]),
        true,
    )
    .unwrap();
    assert!(!options.colors);
    assert_eq!(options.width, 60);
}

#[test]
fn only_help_and_version_stay_offline() {
    assert!(!Command::Help.needs_network());
    assert!(!Command::Version.needs_network());
    for command in [
        Command::Auth,
        Command::Chats,
        Command::LogOut,
        Command::Repl,
        Command::History { peer: PeerId::user(1) },
        Command::Read { peer: PeerId::user(1) },
        Command::Send { peer: PeerId::user(1), text: "x".to_string() },
    ] {
        assert!(command.needs_network(), "{:?}", command);
    }
}

#[test]
fn the_usage_lists_the_commands() {
    for needle in
        ["history <peer>", "send <peer> <text>", "--api-id", "VDSGRAM_API_ID", "repl", "u123"]
    {
        assert!(USAGE.contains(needle), "{} is missing from the usage", needle);
    }
    assert!(!crate::VERSION.is_empty());
}

// ---------------------------------------------------------------------------
// The commands
// ---------------------------------------------------------------------------

#[test]
fn chats_show_the_dialogs() {
    let mut app = with_chat();
    let screen = app::run(&mut app, &Command::Chats).unwrap();
    assert!(screen.contains("Ada Lovelace"), "{}", screen);
    assert_eq!(app.screen_of(), Screen::ChatList);
    assert_eq!(app.runtime.backend().calls, ["connect", "dialogs 40"]);
}

#[test]
fn without_a_session_every_command_stops() {
    let mut app = app(Fake::default());
    for command in [
        Command::Chats,
        Command::History { peer: PeerId::user(7) },
        Command::Read { peer: PeerId::user(7) },
        Command::Send { peer: PeerId::user(7), text: "hi".to_string() },
    ] {
        assert_eq!(app::run(&mut app, &command).unwrap_err(), NOT_SIGNED_IN);
    }
    assert_eq!(app.screen_of(), Screen::Auth);
}

#[test]
fn history_opens_a_chat() {
    let mut app = signed_in(Fake {
        chats: vec![ada()],
        messages: vec![ui_message(5, PeerId::user(7), "hello there")],
        ..Fake::default()
    });
    let screen = app::run(&mut app, &Command::History { peer: PeerId::user(7) }).unwrap();
    assert!(screen.contains("hello there"), "{}", screen);
    assert_eq!(app.open_peer(), Some(PeerId::user(7)));
    assert!(called(&app, "history u7 40 0"), "{:?}", app.runtime.backend().calls);
}

#[test]
fn read_marks_the_chat_as_read() {
    let mut app = signed_in(Fake {
        chats: vec![ada()],
        messages: vec![ui_message(5, PeerId::user(7), "hello there")],
        ..Fake::default()
    });
    app::run(&mut app, &Command::Read { peer: PeerId::user(7) }).unwrap();
    assert!(called(&app, "read u7 5"), "{:?}", app.runtime.backend().calls);
}

#[test]
fn send_delivers_the_text() {
    let mut app = with_chat();
    let screen = app::run(
        &mut app,
        &Command::Send { peer: PeerId::user(7), text: "hi there".to_string() },
    )
    .unwrap();
    assert!(screen.contains("hi there"), "{}", screen);
    assert!(called(&app, "send u7 hi there 4660"), "{:?}", app.runtime.backend().calls);
}

#[test]
fn a_failure_is_reported() {
    let mut app = signed_in(Fake { error: Some(ClientError::Timeout), ..Fake::default() });
    let why = app::run(&mut app, &Command::Chats).unwrap_err();
    assert_eq!(why, "The server did not answer in time.");
    assert_eq!(app.error().as_deref(), Some("The server did not answer in time."));
}

#[test]
fn log_out_ends_the_session() {
    let mut app = with_chat();
    assert_eq!(app::run(&mut app, &Command::LogOut).unwrap(), "Signed out.");
    assert_eq!(app.screen_of(), Screen::Auth);
    assert!(called(&app, "log_out"));
}

#[test]
fn sessions_of_their_own_are_not_commands() {
    let mut app = with_chat();
    for command in [Command::Auth, Command::Check, Command::Repl, Command::Help, Command::Version] {
        assert!(app::run(&mut app, &command).is_err());
    }
    assert!(app.runtime.backend().calls.is_empty());
}

#[test]
fn colours_are_optional() {
    let mut app = with_chat();
    let plain = app::run(&mut app, &Command::Chats).unwrap();
    assert!(!plain.contains('\u{1b}'), "{}", plain);
    app.colors = true;
    let coloured = app.screen();
    assert!(coloured.contains('\u{1b}'), "{}", coloured);
}

#[test]
fn the_screen_is_as_wide_as_asked() {
    let mut app = with_chat();
    app.width = 30;
    let screen = app.screen();
    assert!(!screen.is_empty());
    for line in screen.lines() {
        assert!(line.chars().count() <= 30, "{:?}", line);
    }
}

// ---------------------------------------------------------------------------
// Signing in
// ---------------------------------------------------------------------------

#[test]
fn auth_signs_in() {
    let (result, output, app) = session(
        "  +48 123 456 789  \n12345\n",
        Fake { chats: vec![ada()], ..Fake::default() },
    );
    let screen = result.unwrap();
    assert!(screen.contains("Ada Lovelace"), "{}", screen);
    assert!(output.contains("Phone number (with country code): "), "{}", output);
    assert!(output.contains("Code: "), "{}", output);
    assert!(called(&app, "send_code +48123456789"), "{:?}", app.runtime.backend().calls);
    assert!(called(&app, "sign_in +48123456789 hash 12345"), "{:?}", app.runtime.backend().calls);
}

#[test]
fn auth_registers_a_new_account() {
    let (result, output, app) = session(
        "+48123456789\n12345\nAda\nLovelace\n",
        Fake { sign_up_required: true, ..Fake::default() },
    );
    result.unwrap();
    assert!(output.contains("First name: "), "{}", output);
    assert!(output.contains("Last name (optional): "), "{}", output);
    assert!(
        called(&app, "sign_up +48123456789 hash Ada Lovelace"),
        "{:?}",
        app.runtime.backend().calls
    );
}

#[test]
fn auth_asks_again_after_a_mistake() {
    let (result, output, _) = session("123\n+48123456789\n12345\n", Fake::default());
    result.unwrap();
    assert!(output.contains("Enter a phone number"), "{}", output);
    assert_eq!(output.matches("Phone number").count(), 2, "{}", output);
}

#[test]
fn auth_gives_up_when_it_keeps_failing() {
    let lines = "+48123456789\n".repeat(6);
    let (result, output, _) = session(&lines, Fake { fail_all: true, ..Fake::default() });
    assert_eq!(result.unwrap_err(), "The server did not answer in time.");
    assert_eq!(output.matches("Phone number").count(), 3, "{}", output);
    assert_eq!(output.matches("The server did not answer in time.").count(), 2, "{}", output);
}

#[test]
fn auth_needs_input() {
    let (result, output, _) = session("", Fake::default());
    assert_eq!(result.unwrap_err(), "unexpected end of input");
    assert!(output.ends_with("Phone number (with country code): "), "{}", output);
}

#[test]
fn auth_does_nothing_when_signed_in() {
    let mut app = with_chat();
    let mut reader = Cursor::new(b"".as_slice());
    let mut output: Vec<u8> = Vec::new();
    let screen = app::auth(&mut app, &mut reader, &mut output).unwrap();
    assert!(screen.contains("Ada Lovelace"), "{}", screen);
    assert!(output.is_empty());
    assert!(app.runtime.backend().calls.is_empty());
}

// ---------------------------------------------------------------------------
// The interactive session
// ---------------------------------------------------------------------------

#[test]
fn repl_lists_the_chats_and_leaves() {
    let (output, app) = talk("chats\nquit\n", with_chat());
    assert!(output.starts_with("VDSgram "), "{}", output);
    assert!(output.contains("Ada Lovelace"), "{}", output);
    assert!(output.contains("> "), "{}", output);
    assert_eq!(app.runtime.backend().calls.last().map(String::as_str), Some("dialogs 40"));
}

#[test]
fn repl_ends_when_the_input_does() {
    let (output, _) = talk("chats\n", with_chat());
    assert!(output.contains("Ada Lovelace"), "{}", output);
}

#[test]
fn repl_opens_sends_and_goes_back() {
    let (output, app) = talk("open u7\nsend hi there\nback\nquit\n", with_chat());
    assert!(output.contains("hi there"), "{}", output);
    assert!(called(&app, "history u7 40 0"), "{:?}", app.runtime.backend().calls);
    assert!(called(&app, "send u7 hi there 4660"), "{:?}", app.runtime.backend().calls);
    assert_eq!(app.screen_of(), Screen::ChatList);
}

#[test]
fn repl_reads_a_chat_and_sends_to_one() {
    let (output, app) = talk(
        "open u7\nread\nsendto u7 hey\nquit\n",
        signed_in(Fake {
            chats: vec![ada()],
            messages: vec![ui_message(5, PeerId::user(7), "hello there")],
            ..Fake::default()
        }),
    );
    assert!(called(&app, "read u7 5"), "{:?}", app.runtime.backend().calls);
    assert!(called(&app, "send u7 hey 4660"), "{:?}", app.runtime.backend().calls);
    assert!(output.contains("hey"), "{}", output);
}

#[test]
fn repl_explains_mistakes() {
    let (output, _) = talk(
        "open\nsend\nfoo\nsendto u7\nsendto\nread\n\n   \nquit\n",
        with_chat(),
    );
    assert!(output.contains("write a peer as u123, c123 or ch123"), "{}", output);
    assert!(output.contains("no chat is open"), "{}", output);
    assert!(output.contains("unknown command `foo`"), "{}", output);
    assert!(output.contains("the message is empty"), "{}", output);
}

#[test]
fn repl_shows_help_and_signs_out() {
    let (output, app) = talk("help\n?\nlogout\nquit\n", with_chat());
    assert_eq!(output.matches("commands:").count(), 2, "{}", output);
    assert!(output.contains("Signed out."), "{}", output);
    assert_eq!(app.screen_of(), Screen::Auth);
}

#[test]
fn repl_signs_in() {
    let (output, app) = talk(
        "auth\n+48123456789\n12345\nquit\n",
        app(Fake { chats: vec![ada()], ..Fake::default() }),
    );
    assert!(output.contains(NOT_SIGNED_IN), "{}", output);
    assert!(output.contains("Ada Lovelace"), "{}", output);
    assert!(called(&app, "sign_in +48123456789 hash 12345"), "{:?}", app.runtime.backend().calls);
}

#[test]
fn repl_reports_a_failed_command() {
    let (output, _) = talk(
        "chats\nquit\n",
        signed_in(Fake { fail_all: true, ..Fake::default() }),
    );
    assert!(output.contains("The server did not answer in time."), "{}", output);
}

#[test]
fn show_writes_text_and_reasons() {
    let mut output: Vec<u8> = Vec::new();
    repl::show(&mut output, Ok("abc".to_string())).unwrap();
    repl::show(&mut output, Ok("def\n".to_string())).unwrap();
    repl::show(&mut output, Err("why".to_string())).unwrap();
    assert_eq!(String::from_utf8(output).unwrap(), "abc\ndef\nwhy\n");
}
