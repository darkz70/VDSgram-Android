//! Tests of the preview: the HTML, the demo backend and the routing.

use std::path::Path;

use vdsgram_ui::{
    Action, AppState, AuthStep, Event, FormattedText, Message, MessageStatus, PeerId, Screen as UiScreen,
};

use crate::demo::{self, Screen};
use crate::html;
use crate::server::{self, Request};

fn text_message(id: i32, peer: PeerId, text: &str, date: i32) -> Message {
    Message {
        id,
        local_id: 0,
        peer,
        from_id: Some(7),
        from_name: Some("Ada Lovelace".to_string()),
        text: FormattedText::plain(text),
        date,
        edit_date: None,
        out: false,
        status: MessageStatus::Read,
        reply_to: None,
        attachment: None,
        forward_from: None,
    }
}

/// A directory the tests may write to. The sandbox has no temporary
/// directory, so it is given through the environment.
fn test_dir() -> Option<String> {
    match std::env::var("VDSGRAM_TEST_DIR") {
        Ok(dir) => Some(dir),
        Err(_) => {
            eprintln!("skipped: VDSGRAM_TEST_DIR is not set");
            None
        }
    }
}

#[test]
fn the_chat_list_renders_as_html() {
    let page = html::render_page(&demo::demo_state(Screen::Chats, false));
    assert!(page.starts_with("<!doctype html>"));
    assert!(page.ends_with("</html>\n"));
    assert!(page.contains("Ada Lovelace"));
    assert!(page.contains("VDSgram team"));
    assert!(page.contains("data-input=\"search\""));
    assert!(page.contains("class=\"avatar\""));
    assert!(page.contains("class=\"badge\""));
    assert!(page.contains("open_chat"));
    assert!(page.contains("&quot;peer&quot;:&quot;u7&quot;"));
}

#[test]
fn html_escapes_text() {
    assert_eq!(
        html::escape("<a href=\"x\">&'</a>"),
        "&lt;a href=&quot;x&quot;&gt;&amp;&#39;&lt;/a&gt;"
    );
    let mut state = demo::demo_state(Screen::Chats, false);
    let peer = PeerId::user(7);
    state.dispatch(Action::OpenChat { peer });
    state.apply(Event::NewMessage {
        message: text_message(99, peer, "<script>alert(1)</script>", demo::NOW),
        chat: None,
    });
    let page = html::render_page(&state);
    assert!(!page.contains("<script>alert(1)</script>"));
    assert!(page.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
}

#[test]
fn the_chat_screen_carries_its_peer() {
    let page = html::render_page(&demo::demo_state(Screen::Chat, false));
    assert!(page.contains("vdsgram-peer\" content=\"u7\""));
    assert!(page.contains("data-input=\"composer\""));
    assert!(page.contains("The analytical engine weaves algebraic patterns"));
    assert!(page.contains("https://example.com/engine"));
    let page = html::render_page(&demo::demo_state(Screen::Chats, false));
    assert!(page.contains("vdsgram-peer\" content=\"\""));
}

#[test]
fn every_screen_renders_in_both_themes() {
    for screen in [Screen::Auth, Screen::Chats, Screen::Chat, Screen::Settings] {
        for dark in [false, true] {
            let page = html::render_page(&demo::demo_state(screen, dark));
            assert!(page.contains("<div class=\"phone\">"), "{:?} {}", screen, dark);
        }
    }
    assert!(html::render_page(&demo::demo_state(Screen::Chats, true)).contains("#0f1720"));
    assert!(html::render_page(&demo::demo_state(Screen::Chats, false)).contains("#f4f4f5"));
}

#[test]
fn styles_become_css() {
    let css = html::style_to_css(&vdsgram_ui::Style::default());
    assert!(css.contains("font-size:16px;"));
    assert!(!css.contains("padding"));
    let css = html::style_to_css(
        &vdsgram_ui::Style::default()
            .flex(1.0)
            .padding_xy(12.0, 8.0)
            .bold()
            .radius(10.0)
            .gap(4.0)
            .max_lines(1),
    );
    assert!(css.contains("flex:1 1 0;min-width:0;"));
    assert!(css.contains("padding:8px 12px 8px 12px;"));
    assert!(css.contains("font-weight:700;"));
    assert!(css.contains("border-radius:10px;"));
    assert!(css.contains("gap:4px;"));
    assert!(css.contains("-webkit-line-clamp:1;"));
}

#[test]
fn the_demo_backend_answers_commands() {
    let mut state = demo::demo_state(Screen::Chats, false);
    assert_eq!(state.screen, UiScreen::ChatList);
    let events = demo::apply_action(&mut state, Action::OpenChat { peer: PeerId::user(7) });
    assert!(events.iter().any(|event| matches!(event, Event::History { .. })));
    assert_eq!(state.screen, UiScreen::Chat { peer: PeerId::user(7) });
    assert_eq!(state.messages(PeerId::user(7)).len(), 5);

    state.dispatch(Action::InputChanged { id: "composer".into(), value: "hello".into() });
    let events = demo::apply_action(&mut state, Action::SendMessage { peer: PeerId::user(7) });
    assert!(events.iter().any(|event| matches!(event, Event::MessageSent { .. })));
    assert!(events.iter().any(|event| matches!(event, Event::NewMessage { .. })));
    let messages = state.messages(PeerId::user(7));
    let sent = messages.iter().find(|message| message.text.text == "hello").unwrap();
    assert!(sent.id > 0);
    assert_eq!(sent.status, MessageStatus::Sent);
    assert!(messages.iter().any(|message| message.text.text == "Echo: hello"));
}

#[test]
fn a_channel_does_not_answer() {
    let mut state = demo::demo_state(Screen::Chats, false);
    let peer = PeerId::channel(200);
    demo::apply_action(&mut state, Action::OpenChat { peer });
    state.dispatch(Action::InputChanged { id: "composer".into(), value: "post".into() });
    let events = demo::apply_action(&mut state, Action::SendMessage { peer });
    assert!(!events.iter().any(|event| matches!(event, Event::NewMessage { .. })));
    assert!(state.messages(peer).iter().any(|message| message.text.text == "post"));
}

#[test]
fn the_demo_signs_in() {
    let mut state = demo::demo_state(Screen::Auth, false);
    assert_eq!(state.screen, UiScreen::Auth);
    assert!(state.chats.is_empty());
    demo::apply_action(&mut state, Action::SubmitPhone);
    assert!(matches!(state.auth, AuthStep::Code { .. }));
    state.dispatch(Action::InputChanged { id: "code".into(), value: "12345".into() });
    demo::apply_action(&mut state, Action::SubmitCode);
    assert_eq!(state.screen, UiScreen::ChatList);
    assert!(!state.chats.is_empty());
}

#[test]
fn replaying_a_log_is_deterministic() {
    let log = "{\"type\":\"open_chat\",\"peer\":\"u7\"}\n\
               {\"type\":\"input_changed\",\"id\":\"composer\",\"value\":\"hi\"}\n\
               {\"type\":\"send_message\",\"peer\":\"u7\"}\n";
    let mut first = demo::demo_state(Screen::Chats, false);
    let mut second = demo::demo_state(Screen::Chats, false);
    assert_eq!(demo::replay(&mut first, log).unwrap(), 3);
    demo::replay(&mut second, log).unwrap();
    assert_eq!(first.messages(PeerId::user(7)), second.messages(PeerId::user(7)));
    assert!(first.messages(PeerId::user(7)).iter().any(|message| message.text.text == "hi"));
    assert!(demo::replay(&mut first, "not json\n").is_err());
    assert!(demo::replay(&mut first, "{\"type\":\"fly\"}\n").is_err());
    assert_eq!(demo::replay(&mut first, "\n\n").unwrap(), 0);
}

#[test]
fn the_text_rendering_is_available_too() {
    let state = demo::demo_state(Screen::Chat, false);
    let options = vdsgram_ui::TextOptions { width: 60, colors: false };
    let text = vdsgram_ui::render_text(&vdsgram_ui::view(&state), &options);
    assert!(text.contains("Ada Lovelace"));
    assert!(text.contains("[Send]"));
}

#[test]
fn requests_are_parsed() {
    let head = "POST /action HTTP/1.1\r\nHost: x\r\nContent-Length: 7\r\n\r\n";
    let request = server::parse_request(head, "{\"a\":1}").unwrap();
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/action");
    assert_eq!(request.body, "{\"a\":1}");
    assert!(server::parse_request("GET / HTTP/1.1\r\n\r\n", "").is_some());
    assert!(server::parse_request("", "").is_none());
    assert!(server::parse_request("GET\r\n\r\n", "").is_none());
}

#[test]
fn responses_are_well_formed() {
    let response = server::Response {
        status: 303,
        content_type: "text/plain; charset=utf-8",
        location: Some("/".to_string()),
        body: String::new(),
    };
    let wire = String::from_utf8(response.to_wire()).unwrap();
    assert!(wire.starts_with("HTTP/1.1 303 See Other\r\n"));
    assert!(wire.contains("Location: /\r\n"));
    assert!(wire.contains("Content-Length: 0\r\n"));
    assert!(wire.ends_with("\r\n\r\n"));
}

#[test]
fn the_page_replays_the_action_log() {
    let dir = match test_dir() {
        Some(dir) => dir,
        None => return,
    };
    let log = Path::new(&dir).join("preview-page.log");
    let _ = std::fs::remove_file(&log);
    std::fs::write(&log, "{\"type\":\"open_chat\",\"peer\":\"u7\"}\n").unwrap();
    let page = server::page(&log, Screen::Chats);
    assert!(page.contains("The analytical engine weaves algebraic patterns"));
    assert!(page.contains("vdsgram-peer\" content=\"u7\""));
    // A missing log gives the plain demo.
    let _ = std::fs::remove_file(&log);
    assert!(server::page(&log, Screen::Chats).contains("VDSgram team"));
}

#[test]
fn routing_serves_the_page_and_records_actions() {
    let dir = match test_dir() {
        Some(dir) => dir,
        None => return,
    };
    let log = Path::new(&dir).join("preview-route.log");
    let _ = std::fs::remove_file(&log);

    let request = Request { method: "GET".into(), path: "/".into(), body: String::new() };
    let response = server::route(&log, &request);
    assert_eq!(response.status, 200);
    assert!(response.body.contains("VDSgram"));

    let request = Request {
        method: "POST".into(),
        path: "/action".into(),
        body: "{\"type\":\"back\"}\n".into(),
    };
    let response = server::route(&log, &request);
    assert_eq!(response.status, 303);
    assert_eq!(response.location.as_deref(), Some("/"));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "{\"type\":\"back\"}\n");

    let bad = Request {
        method: "POST".into(),
        path: "/action".into(),
        body: "{\"type\":\"fly\"}".into(),
    };
    assert_eq!(server::route(&log, &bad).status, 400);
    let empty = Request { method: "POST".into(), path: "/action".into(), body: "  ".into() };
    assert_eq!(server::route(&log, &empty).status, 400);
    let missing = Request { method: "GET".into(), path: "/nope".into(), body: String::new() };
    assert_eq!(server::route(&log, &missing).status, 404);
    let favicon = Request { method: "GET".into(), path: "/favicon.ico".into(), body: String::new() };
    assert_eq!(server::route(&log, &favicon).status, 204);
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "{\"type\":\"back\"}\n");
    let _ = std::fs::remove_file(&log);
}

#[test]
fn the_state_of_the_preview_is_an_app_state() {
    let state: AppState = demo::demo_state(Screen::Settings, true);
    assert_eq!(state.screen, UiScreen::Settings);
    assert!(state.theme.dark);
    assert_eq!(state.user.as_ref().unwrap().display_name(), "VDSgram User");
}
