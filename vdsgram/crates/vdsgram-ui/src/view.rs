//! The screens of the application as view trees.

use crate::event::{Action, ConnectionState};
use crate::model::{Chat, ChatKind, Message, MessageStatus, PeerId};
use crate::node::{Align, Justify, Node, Size, Style};
use crate::state::{AppState, AuthStep, Screen};
use crate::theme::{avatar_color, Color};
use crate::time;

/// The whole screen.
pub fn view(state: &AppState) -> Node {
    let theme = &state.theme;
    let screen = match &state.screen {
        Screen::Auth => auth_view(state),
        Screen::ChatList => chat_list_view(state),
        Screen::Chat { peer } => chat_view(state, *peer),
        Screen::Settings => settings_view(state),
    };
    Node::Column {
        style: Style::default().flex(1.0).background(theme.background).color(theme.text),
        children: vec![status_bar(state), screen, toast_view(state)],
    }
}

fn text(state: &AppState, content: impl Into<String>) -> Node {
    Node::text(content).with_style(Style::default().color(state.theme.text))
}

fn secondary(state: &AppState, content: impl Into<String>) -> Node {
    Node::text(content)
        .with_style(Style::default().color(state.theme.text_secondary).size(13.0))
}

fn button(state: &AppState, label: &str, action: Action, enabled: bool) -> Node {
    let theme = &state.theme;
    Node::button(label, action, enabled).with_style(
        Style::default()
            .background(theme.primary)
            .color(theme.on_primary)
            .bold()
            .size(16.0)
            .padding_xy(16.0, 14.0)
            .radius(10.0)
            .align(Align::Center),
    )
}

fn text_button(state: &AppState, label: &str, action: Action) -> Node {
    Node::button(label, action, true).with_style(
        Style::default()
            .color(state.theme.primary)
            .padding_xy(10.0, 10.0)
            .radius(8.0)
            .align(Align::Center),
    )
}

fn input_style(state: &AppState) -> Style {
    let theme = &state.theme;
    Style::default()
        .background(theme.surface)
        .color(theme.text)
        .padding_xy(12.0, 10.0)
        .radius(10.0)
}

fn input(state: &AppState, id: &str, value: &str, placeholder: &str, multiline: bool) -> Node {
    Node::input(id, value, placeholder, multiline).with_style(input_style(state))
}

/// The password field of the input nested in the label column.
fn secure_input(node: &mut Node) -> Option<&mut Node> {
    if let Node::Column { children, .. } = node {
        return children.iter_mut().find(|child| matches!(child, Node::Input { .. }));
    }
    None
}

/// A field with its caption above it, as in Telegram's sign-in and settings.
fn labelled_input(state: &AppState, id: &str, value: &str, label: &str, multiline: bool) -> Node {
    Node::Column {
        style: Style::default().gap(6.0),
        children: vec![
            Node::text(label).with_style(
                Style::default().color(state.theme.primary).size(13.0).padding_xy(4.0, 0.0),
            ),
            input(state, id, value, "", multiline),
        ],
    }
}

fn avatar(title: &str, online: Option<bool>) -> Node {
    Node::Avatar {
        style: Style::default().width(Size::Px(40.0)).height(Size::Px(40.0)),
        title: title.to_string(),
        color: avatar_color(title),
        online,
    }
}

// ---------------------------------------------------------------------------
// Sign in
// ---------------------------------------------------------------------------

fn auth_view(state: &AppState) -> Node {
    let (title, hint, fields, actions): (String, String, Vec<Node>, Vec<Node>) = match &state.auth {
        AuthStep::Phone => (
            "Your phone number".to_string(),
            "VDSgram will send a login code to this number.".to_string(),
            vec![labelled_input(state, "phone", &state.phone, "Phone number", false)],
            vec![button(state, "Next", Action::SubmitPhone, !state.busy)],
        ),
        AuthStep::Code { .. } => (
            "Enter the code".to_string(),
            format!("We sent a code to {}.", state.phone),
            vec![labelled_input(state, "code", &state.code, "Code", false)],
            vec![
                button(state, "Sign in", Action::SubmitCode, !state.busy),
                text_button(state, "Change the number", Action::Back),
            ],
        ),
        AuthStep::Password { hint } => {
            let mut field = labelled_input(state, "password", &state.password, "Password", false);
            if let Some(Node::Input { secure, .. }) = secure_input(&mut field) { *secure = true; }
            (
                "Two-step verification".to_string(),
                hint.as_ref().map(|hint| format!("Password hint: {}", hint)).unwrap_or_else(|| "Enter your password.".to_string()),
                vec![field],
                vec![button(state, "Sign in", Action::SubmitPassword, !state.busy), text_button(state, "Change the number", Action::Back)],
            )
        }
        AuthStep::SignUp { .. } => (
            "Create an account".to_string(),
            format!("{} has no account yet.", state.phone),
            vec![
                labelled_input(state, "first_name", &state.first_name, "First name", false),
                labelled_input(state, "last_name", &state.last_name, "Last name", false),
            ],
            vec![button(state, "Create", Action::SubmitName, !state.busy)],
        ),
        AuthStep::Ready => (
            "Signed in".to_string(),
            "Loading your chats…".to_string(),
            Vec::new(),
            Vec::new(),
        ),
    };
    // Telegram puts the sign-in form at the top of the screen, not in the
    // middle: a large title, a quiet hint, the fields and full-width buttons.
    let mut children = vec![
        text(state, title).with_style(
            Style::default().color(state.theme.text).bold().size(26.0).padding_xy(2.0, 0.0),
        ),
        secondary(state, hint).with_style(
            Style::default().color(state.theme.text_secondary).size(14.0).padding_xy(4.0, 0.0).max_lines(3),
        ),
        Node::spacer(22.0),
    ];
    children.extend(fields);
    children.push(Node::spacer(18.0));
    children.extend(actions);
    Node::Column {
        style: Style::default().flex(1.0).padding_xy(20.0, 24.0).gap(10.0),
        children,
    }
}

// ---------------------------------------------------------------------------
// Chat list
// ---------------------------------------------------------------------------

fn chat_list_view(state: &AppState) -> Node {
    let theme = &state.theme;
    let header = Node::Row {
        style: Style::default()
            .background(theme.surface)
            .padding_xy(16.0, 10.0)
            .gap(12.0)
            .align(Align::Center),
        children: vec![
            text(state, "VDSgram").with_style(
                Style::default().color(theme.text).bold().size(24.0).flex(1.0),
            ),
            text_button(state, "Settings", Action::OpenSettings),
        ],
    };
    let search = Node::Column {
        style: Style::default().background(theme.surface).padding_xy(12.0, 4.0),
        children: vec![input(state, "search", &state.search, "Search", false)
            .with_style(input_style(state).background(theme.surface_alt).radius(12.0))],
    };
    let chats = state.visible_chats();
    let mut rows = Vec::new();
    if chats.is_empty() {
        let hint = if state.chats.is_empty() { "No chats yet" } else { "Nothing found" };
        rows.push(
            secondary(state, hint).with_style(
                Style::default().color(theme.text_secondary).padding(24.0).align(Align::Center),
            ),
        );
    }
    for chat in chats {
        rows.push(chat_row(state, chat));
    }
    Node::Column {
        style: Style::default().flex(1.0),
        children: vec![header, search, Node::List { style: Style::default().flex(1.0), children: rows }],
    }
}

fn chat_row(state: &AppState, chat: &Chat) -> Node {
    let theme = &state.theme;
    let time_label = chat
        .last_message
        .as_ref()
        .map(|message| time::format_day_label(message.date as i64, state.now as i64, 0))
        .unwrap_or_default();
    let draft = state.drafts.get(&chat.peer).map(|text| text.trim()).unwrap_or("");
    let (preview, preview_color) = if state.typing.contains_key(&chat.peer) {
        ("typing…".to_string(), theme.primary)
    } else if !draft.is_empty() {
        (format!("Draft: {}", draft), theme.danger)
    } else {
        match &chat.last_message {
            Some(message) => {
                let mark = if message.out { format!("{} ", message.status.mark()) } else { String::new() };
                (format!("{}{}", mark, message.text), theme.text_secondary)
            }
            None => ("No messages yet".to_string(), theme.text_secondary),
        }
    };
    let mut second_line = vec![Node::text(preview).with_style(
        Style::default().color(preview_color).size(14.0).flex(1.0).max_lines(1),
    )];
    if chat.unread > 0 {
        second_line.push(Node::badge(chat.unread.to_string()).with_style(
            Style::default()
                .background(if chat.muted { theme.text_secondary } else { theme.unread })
                .color(Color::WHITE)
                .bold()
                .size(12.0)
                .padding_xy(6.0, 2.0)
                .radius(10.0),
        ));
    }
    let row = Node::Row {
        style: Style::default()
            .background(theme.surface)
            .padding_xy(12.0, 9.0)
            .gap(12.0)
            .align(Align::Center),
        children: vec![
            avatar(&chat.title, chat.online),
            Node::Column {
                style: Style::default().flex(1.0).gap(2.0),
                children: vec![
                    Node::Row {
                        style: Style::default().gap(8.0),
                        children: vec![
                            Node::text(chat.title.clone()).with_style(
                                Style::default().color(theme.text).bold().flex(1.0).max_lines(1),
                            ),
                            Node::text(time_label).with_style(
                                Style::default().color(theme.text_secondary).size(12.0),
                            ),
                        ],
                    },
                    Node::Row {
                        style: Style::default().gap(8.0).align(Align::Center),
                        children: second_line,
                    },
                ],
            },
        ],
    };
    Node::tap(Action::OpenChat { peer: chat.peer }, row)
}

// ---------------------------------------------------------------------------
// Conversation
// ---------------------------------------------------------------------------

fn chat_subtitle(state: &AppState, peer: PeerId, chat: Option<&Chat>) -> String {
    if let Some(typing) = state.typing.get(&peer) {
        return match &typing.name {
            Some(name) => format!("{} is typing…", name),
            None => "typing…".to_string(),
        };
    }
    match chat {
        Some(chat) => match chat.kind {
            ChatKind::Private | ChatKind::Bot => match chat.online {
                Some(true) => "online".to_string(),
                Some(false) => "offline".to_string(),
                None => "last seen recently".to_string(),
            },
            ChatKind::Group => match chat.members {
                Some(count) => format!("{} members", count),
                None => "group".to_string(),
            },
            ChatKind::Channel => match chat.members {
                Some(count) => format!("{} subscribers", count),
                None => "channel".to_string(),
            },
        },
        None => String::new(),
    }
}

fn chat_view(state: &AppState, peer: PeerId) -> Node {
    let theme = &state.theme;
    let chat = state.chat(peer);
    let title = chat.map(|chat| chat.title.clone()).unwrap_or_else(|| peer.to_string());
    let header = Node::Row {
        style: Style::default()
            .background(theme.surface)
            .padding_xy(12.0, 8.0)
            .gap(10.0)
            .align(Align::Center),
        children: vec![
            // The screen reader and the CLI still need a way back; the Android
            // host replaces this label with a system back arrow.
            text_button(state, "Back", Action::Back),
            avatar(&title, chat.and_then(|chat| chat.online)),
            Node::Column {
                style: Style::default().flex(1.0),
                children: vec![
                    text(state, title)
                        .with_style(Style::default().color(theme.text).bold().max_lines(1)),
                    secondary(state, chat_subtitle(state, peer, chat)),
                ],
            },
        ],
    };

    let mut items = Vec::new();
    let loading = state.loading.contains(&peer);
    if loading || state.more.get(&peer).copied().unwrap_or(false) {
        let label = if loading { "Loading…" } else { "Load older messages" };
        items.push(text_button(state, label, Action::LoadMore { peer }));
    }
    let messages = state.messages(peer);
    let mut last_day = None;
    for message in messages {
        let day = time::day_number(message.date as i64, 0);
        if last_day != Some(day) {
            last_day = Some(day);
            items.push(
                Node::text(time::format_day_separator(message.date as i64, state.now as i64, 0))
                    .with_style(
                        Style::default()
                            .color(theme.text_secondary)
                            .size(12.0)
                            .align(Align::Center)
                            .padding_xy(8.0, 4.0),
                    ),
            );
        }
        items.push(message_view(state, message, chat));
    }
    if messages.is_empty() {
        items.push(
            secondary(state, "No messages yet. Say hello!").with_style(
                Style::default().color(theme.text_secondary).padding(24.0).align(Align::Center),
            ),
        );
    }

    let draft = state.draft(peer).to_string();
    let composer = Node::Row {
        style: Style::default()
            .background(theme.background)
            .padding_xy(8.0, 6.0)
            .gap(8.0)
            .align(Align::End),
        children: vec![
            input(state, "composer", &draft, "Message", true)
                .with_style(input_style(state).flex(1.0).radius(18.0)),
            button(state, "Send", Action::SendMessage { peer }, !draft.trim().is_empty())
                .with_style(
                    Style::default()
                        .background(theme.primary)
                        .color(theme.on_primary)
                        .bold()
                        .padding_xy(18.0, 12.0)
                        .radius(22.0)
                        .align(Align::Center),
                ),
        ],
    };

    Node::Column {
        style: Style::default().flex(1.0),
        children: vec![
            header,
            Node::List {
                style: Style::default().flex(1.0).padding_xy(8.0, 4.0).gap(4.0),
                children: items,
            },
            composer,
        ],
    }
}

fn message_view(state: &AppState, message: &Message, chat: Option<&Chat>) -> Node {
    let theme = &state.theme;
    let (bubble, on_bubble) = if message.out {
        (theme.bubble_out, theme.on_bubble_out)
    } else {
        (theme.bubble_in, theme.on_bubble_in)
    };
    let mut content = Vec::new();
    if let Some(forward_from) = &message.forward_from {
        content.push(
            Node::text(format!("Forwarded from {}", forward_from))
                .with_style(Style::default().color(theme.primary).size(13.0)),
        );
    }
    let shows_sender = chat.map(|chat| chat.kind.shows_senders()).unwrap_or(false);
    if shows_sender && !message.out {
        if let Some(name) = &message.from_name {
            content.push(
                Node::text(name.clone())
                    .with_style(Style::default().color(theme.primary).bold().size(13.0)),
            );
        }
    }
    if let Some(reply_to) = message.reply_to {
        content.push(
            Node::text(format!("Reply to #{}", reply_to))
                .with_style(Style::default().color(theme.text_secondary).size(13.0)),
        );
    }
    if let Some(attachment) = &message.attachment {
        content.push(
            Node::text(attachment.preview())
                .with_style(Style::default().color(theme.link).size(14.0)),
        );
    }
    if !message.text.is_empty() {
        content.push(
            Node::rich(message.text.spans())
                .with_style(Style::default().color(on_bubble).size(15.0)),
        );
    }
    let mut footer = Vec::new();
    if message.edit_date.is_some() {
        footer.push(
            Node::text("edited")
                .with_style(Style::default().color(theme.text_secondary).size(11.0)),
        );
    }
    footer.push(
        Node::text(time::format_clock(message.date as i64, 0))
            .with_style(Style::default().color(theme.text_secondary).size(11.0)),
    );
    if message.out {
        footer.push(
            Node::text(message.status.mark())
                .with_style(Style::default().color(theme.text_secondary).size(11.0)),
        );
    }
    content.push(Node::Row {
        style: Style::default().gap(4.0).justify(Justify::End),
        children: footer,
    });

    let mut children = vec![Node::Column {
        style: Style::default()
            .width(Size::Percent(78.0))
            .background(bubble)
            .padding_xy(11.0, 7.0)
            .radius(14.0)
            .gap(2.0),
        children: content,
    }];
    if message.status == MessageStatus::Failed {
        children.push(Node::Row {
            style: Style::default().gap(8.0),
            children: vec![
                text_button(state, "Retry", Action::RetryMessage { peer: message.peer, local_id: message.local_id }),
                text_button(state, "Delete", Action::DeleteMessage { peer: message.peer, id: message.id }),
            ],
        });
    }
    Node::Column {
        style: Style::default()
            .width(Size::Percent(100.0))
            .align(if message.out { Align::End } else { Align::Start })
            .margin_xy(8.0, 2.0),
        children,
    }
}

// ---------------------------------------------------------------------------
// Settings, status bar, toasts
// ---------------------------------------------------------------------------

fn settings_view(state: &AppState) -> Node {
    let theme = &state.theme;
    let mut children = vec![
        Node::Row {
            style: Style::default().gap(8.0).align(Align::Center),
            children: vec![
                text_button(state, "Back", Action::Back),
                text(state, "Settings")
                    .with_style(Style::default().color(theme.text).bold().size(22.0)),
            ],
        },
        Node::spacer(8.0),
    ];
    if let Some(user) = &state.user {
        children.push(avatar(&user.display_name(), user.online));
        children.push(
            text(state, user.display_name())
                .with_style(Style::default().color(theme.text).bold().size(18.0)),
        );
        if let Some(username) = &user.username {
            children.push(secondary(state, format!("@{}", username)));
        }
        if let Some(phone) = &user.phone {
            children.push(secondary(state, phone.clone()));
        }
    }
    children.push(Node::spacer(16.0));
    let theme_label = if state.theme.dark { "Light theme" } else { "Dark theme" };
    children.push(button(state, theme_label, Action::SwitchTheme, true));
    children.push(
        Node::button("Log out", Action::LogOut, !state.busy).with_style(
            Style::default()
                .background(theme.danger)
                .color(Color::WHITE)
                .bold()
                .padding_xy(16.0, 10.0)
                .radius(10.0)
                .align(Align::Center),
        ),
    );
    Node::Column {
        style: Style::default().flex(1.0).padding(16.0).gap(8.0),
        children,
    }
}

fn status_bar(state: &AppState) -> Node {
    let color = match state.connection {
        ConnectionState::Ready => state.theme.online,
        ConnectionState::Disconnected => state.theme.danger,
        _ => state.theme.text_secondary,
    };
    Node::Row {
        style: Style::default().background(state.theme.surface_alt).padding_xy(12.0, 4.0),
        children: vec![
            Node::text(state.connection.label())
                .with_style(Style::default().color(color).size(12.0).flex(1.0)),
            Node::text(if state.busy { "…" } else { "" })
                .with_style(Style::default().color(state.theme.text_secondary).size(12.0)),
        ],
    }
}

fn toast_view(state: &AppState) -> Node {
    match &state.toast {
        None => Node::spacer(0.0),
        Some(toast) => {
            let background = if toast.error { state.theme.danger } else { state.theme.primary };
            let mut children = vec![Node::text(toast.message.clone())
                .with_style(Style::default().color(Color::WHITE).flex(1.0))];
            if toast.error {
                children.push(
                    Node::button("Dismiss", Action::DismissToast, true).with_style(
                        Style::default().color(Color::WHITE).bold().padding_xy(8.0, 4.0),
                    ),
                );
            }
            Node::Row {
                style: Style::default()
                    .background(background)
                    .padding_xy(16.0, 10.0)
                    .gap(8.0)
                    .align(Align::Center),
                children,
            }
        }
    }
}
