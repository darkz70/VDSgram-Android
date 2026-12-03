//! The JSON form of actions, events, commands and the view tree.
//!
//! Every value carries a `type` field. Peers are strings (`u7`, `c7`,
//! `ch7`), sizes are strings such as `px:40` or `flex:1`, colours are
//! `#rrggbb`.

use crate::event::{Action, Command, ConnectionState, Event};
use crate::json::Json;
use crate::model::{
    Attachment, Chat, ChatKind, Message, MessagePreview, MessageStatus, PeerId, User,
};
use crate::node::{Align, Edges, FontWeight, Justify, Node, Size, Style};
use crate::text::{Entity, EntityKind, FormattedText, Span};
use crate::theme::Color;

fn obj(pairs: Vec<(&str, Json)>) -> Json {
    Json::Object(pairs.into_iter().map(|(key, value)| (key.to_string(), value)).collect())
}

fn js(value: &str) -> Json {
    Json::String(value.to_string())
}

fn opt_js(value: &Option<String>) -> Json {
    value.as_ref().map(|value| js(value)).unwrap_or(Json::Null)
}

fn ji(value: i64) -> Json {
    Json::Int(value)
}

fn opt_ji(value: Option<i64>) -> Json {
    value.map(Json::Int).unwrap_or(Json::Null)
}

fn jb(value: bool) -> Json {
    Json::Bool(value)
}

fn opt_jb(value: Option<bool>) -> Json {
    value.map(Json::Bool).unwrap_or(Json::Null)
}

fn jf(value: f32) -> Json {
    Json::Float(value as f64)
}

fn field<'a>(json: &'a Json, key: &str) -> Result<&'a Json, String> {
    json.get(key).ok_or_else(|| format!("missing field '{}'", key))
}

fn string_field(json: &Json, key: &str) -> Result<String, String> {
    field(json, key)?
        .as_str()
        .map(|value| value.to_string())
        .ok_or_else(|| format!("field '{}' must be a string", key))
}

fn int_field(json: &Json, key: &str) -> Result<i64, String> {
    field(json, key)?.as_i64().ok_or_else(|| format!("field '{}' must be an integer", key))
}

fn bool_field(json: &Json, key: &str) -> Result<bool, String> {
    field(json, key)?.as_bool().ok_or_else(|| format!("field '{}' must be a boolean", key))
}

fn opt_string_field(json: &Json, key: &str) -> Option<String> {
    json.get(key).and_then(|value| value.as_str()).map(|value| value.to_string())
}

fn opt_int_field(json: &Json, key: &str) -> Option<i64> {
    json.get(key).and_then(|value| value.as_i64())
}

fn opt_bool_field(json: &Json, key: &str) -> Option<bool> {
    json.get(key).and_then(|value| value.as_bool())
}

fn kind_of(json: &Json) -> Result<String, String> {
    string_field(json, "type")
}

fn peer_field(json: &Json, key: &str) -> Result<PeerId, String> {
    PeerId::parse(&string_field(json, key)?)
        .ok_or_else(|| format!("field '{}' is not a peer", key))
}

fn ids_field(json: &Json, key: &str) -> Result<Vec<i32>, String> {
    let items = field(json, key)?.as_array().ok_or_else(|| format!("field '{}' must be an array", key))?;
    items
        .iter()
        .map(|item| {
            item.as_i64()
                .map(|value| value as i32)
                .ok_or_else(|| format!("field '{}' must contain integers", key))
        })
        .collect()
}

fn array_field<T>(
    json: &Json,
    key: &str,
    decode: fn(&Json) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    field(json, key)?
        .as_array()
        .ok_or_else(|| format!("field '{}' must be an array", key))?
        .iter()
        .map(decode)
        .collect()
}

fn opt_field<T>(
    json: &Json,
    key: &str,
    decode: fn(&Json) -> Result<T, String>,
) -> Result<Option<T>, String> {
    match json.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(value) => decode(value).map(Some),
    }
}

// ---------------------------------------------------------------------------
// Actions and commands
// ---------------------------------------------------------------------------

pub fn action_to_json(action: &Action) -> Json {
    match action {
        Action::InputChanged { id, value } => {
            obj(vec![("type", js("input_changed")), ("id", js(id)), ("value", js(value))])
        }
        Action::SubmitPhone => obj(vec![("type", js("submit_phone"))]),
        Action::SubmitCode => obj(vec![("type", js("submit_code"))]),
        Action::SubmitPassword => obj(vec![("type", js("submit_password"))]),
        Action::SubmitName => obj(vec![("type", js("submit_name"))]),
        Action::OpenChat { peer } => {
            obj(vec![("type", js("open_chat")), ("peer", js(&peer.to_string()))])
        }
        Action::Back => obj(vec![("type", js("back"))]),
        Action::Refresh => obj(vec![("type", js("refresh"))]),
        Action::LoadMore { peer } => {
            obj(vec![("type", js("load_more")), ("peer", js(&peer.to_string()))])
        }
        Action::SendMessage { peer } => {
            obj(vec![("type", js("send_message")), ("peer", js(&peer.to_string()))])
        }
        Action::RetryMessage { peer, local_id } => obj(vec![
            ("type", js("retry_message")),
            ("peer", js(&peer.to_string())),
            ("local_id", ji(*local_id)),
        ]),
        Action::DeleteMessage { peer, id } => obj(vec![
            ("type", js("delete_message")),
            ("peer", js(&peer.to_string())),
            ("id", ji(*id as i64)),
        ]),
        Action::OpenSettings => obj(vec![("type", js("open_settings"))]),
        Action::SwitchTheme => obj(vec![("type", js("switch_theme"))]),
        Action::LogOut => obj(vec![("type", js("log_out"))]),
        Action::DismissToast => obj(vec![("type", js("dismiss_toast"))]),
    }
}

pub fn action_from_json(json: &Json) -> Result<Action, String> {
    Ok(match kind_of(json)?.as_str() {
        "input_changed" => Action::InputChanged {
            id: string_field(json, "id")?,
            value: string_field(json, "value")?,
        },
        "submit_phone" => Action::SubmitPhone,
        "submit_code" => Action::SubmitCode,
        "submit_password" => Action::SubmitPassword,
        "submit_name" => Action::SubmitName,
        "open_chat" => Action::OpenChat { peer: peer_field(json, "peer")? },
        "back" => Action::Back,
        "refresh" => Action::Refresh,
        "load_more" => Action::LoadMore { peer: peer_field(json, "peer")? },
        "send_message" => Action::SendMessage { peer: peer_field(json, "peer")? },
        "retry_message" => Action::RetryMessage {
            peer: peer_field(json, "peer")?,
            local_id: int_field(json, "local_id")?,
        },
        "delete_message" => Action::DeleteMessage {
            peer: peer_field(json, "peer")?,
            id: int_field(json, "id")? as i32,
        },
        "open_settings" => Action::OpenSettings,
        "switch_theme" => Action::SwitchTheme,
        "log_out" => Action::LogOut,
        "dismiss_toast" => Action::DismissToast,
        other => return Err(format!("unknown action '{}'", other)),
    })
}

pub fn command_to_json(command: &Command) -> Json {
    match command {
        Command::SendCode { phone } => {
            obj(vec![("type", js("send_code")), ("phone", js(phone))])
        }
        Command::SignIn { phone, phone_code_hash, code } => obj(vec![
            ("type", js("sign_in")),
            ("phone", js(phone)),
            ("phone_code_hash", js(phone_code_hash)),
            ("code", js(code)),
        ]),
        Command::CheckPassword { password } => obj(vec![("type", js("check_password")), ("password", js(password))]),
        Command::SignUp { phone, phone_code_hash, first_name, last_name } => obj(vec![
            ("type", js("sign_up")),
            ("phone", js(phone)),
            ("phone_code_hash", js(phone_code_hash)),
            ("first_name", js(first_name)),
            ("last_name", js(last_name)),
        ]),
        Command::LogOut => obj(vec![("type", js("log_out"))]),
        Command::LoadDialogs { limit } => {
            obj(vec![("type", js("load_dialogs")), ("limit", ji(*limit as i64))])
        }
        Command::LoadHistory { peer, limit, offset_id } => obj(vec![
            ("type", js("load_history")),
            ("peer", js(&peer.to_string())),
            ("limit", ji(*limit as i64)),
            ("offset_id", ji(*offset_id as i64)),
        ]),
        Command::SendMessage { peer, text, local_id } => obj(vec![
            ("type", js("send_message")),
            ("peer", js(&peer.to_string())),
            ("text", js(text)),
            ("local_id", ji(*local_id)),
        ]),
        Command::ReadHistory { peer, max_id } => obj(vec![
            ("type", js("read_history")),
            ("peer", js(&peer.to_string())),
            ("max_id", ji(*max_id as i64)),
        ]),
        Command::DeleteMessages { peer, ids } => obj(vec![
            ("type", js("delete_messages")),
            ("peer", js(&peer.to_string())),
            ("ids", Json::Array(ids.iter().map(|id| ji(*id as i64)).collect())),
        ]),
    }
}

// ---------------------------------------------------------------------------
// Model
// ---------------------------------------------------------------------------

fn entity_to_json(entity: &Entity) -> Json {
    obj(vec![
        ("kind", js(entity.kind.name())),
        ("offset", ji(entity.offset as i64)),
        ("length", ji(entity.length as i64)),
        ("url", opt_js(&entity.url)),
        ("language", opt_js(&entity.language)),
    ])
}

fn entity_from_json(json: &Json) -> Result<Entity, String> {
    let kind = EntityKind::parse(&string_field(json, "kind")?)
        .ok_or_else(|| "unknown entity kind".to_string())?;
    Ok(Entity {
        kind,
        offset: int_field(json, "offset")? as usize,
        length: int_field(json, "length")? as usize,
        url: opt_string_field(json, "url"),
        language: opt_string_field(json, "language"),
    })
}

fn text_to_json(text: &FormattedText) -> Json {
    obj(vec![
        ("text", js(&text.text)),
        ("entities", Json::Array(text.entities.iter().map(entity_to_json).collect())),
    ])
}

fn text_from_json(json: &Json) -> Result<FormattedText, String> {
    Ok(FormattedText {
        text: string_field(json, "text")?,
        entities: array_field(json, "entities", entity_from_json)?,
    })
}

fn attachment_to_json(attachment: &Attachment) -> Json {
    match attachment {
        Attachment::Photo { width, height, caption } => obj(vec![
            ("type", js("photo")),
            ("width", ji(*width as i64)),
            ("height", ji(*height as i64)),
            ("caption", caption.as_ref().map(text_to_json).unwrap_or(Json::Null)),
        ]),
        Attachment::Video { duration, width, height } => obj(vec![
            ("type", js("video")),
            ("duration", ji(*duration as i64)),
            ("width", ji(*width as i64)),
            ("height", ji(*height as i64)),
        ]),
        Attachment::Voice { duration } => {
            obj(vec![("type", js("voice")), ("duration", ji(*duration as i64))])
        }
        Attachment::Sticker { emoji } => {
            obj(vec![("type", js("sticker")), ("emoji", js(emoji))])
        }
        Attachment::File { name, size } => obj(vec![
            ("type", js("file")),
            ("name", js(name)),
            ("size", ji(*size as i64)),
        ]),
        Attachment::Contact { name, phone } => obj(vec![
            ("type", js("contact")),
            ("name", js(name)),
            ("phone", js(phone)),
        ]),
        Attachment::Location { latitude, longitude } => obj(vec![
            ("type", js("location")),
            ("latitude", Json::Float(*latitude)),
            ("longitude", Json::Float(*longitude)),
        ]),
        Attachment::Poll { question } => {
            obj(vec![("type", js("poll")), ("question", js(question))])
        }
        Attachment::Unsupported { name } => {
            obj(vec![("type", js("unsupported")), ("name", js(name))])
        }
    }
}

fn attachment_from_json(json: &Json) -> Result<Attachment, String> {
    Ok(match kind_of(json)?.as_str() {
        "photo" => Attachment::Photo {
            width: int_field(json, "width")? as u32,
            height: int_field(json, "height")? as u32,
            caption: opt_field(json, "caption", text_from_json)?,
        },
        "video" => Attachment::Video {
            duration: int_field(json, "duration")? as u32,
            width: int_field(json, "width")? as u32,
            height: int_field(json, "height")? as u32,
        },
        "voice" => Attachment::Voice { duration: int_field(json, "duration")? as u32 },
        "sticker" => Attachment::Sticker { emoji: string_field(json, "emoji")? },
        "file" => Attachment::File {
            name: string_field(json, "name")?,
            size: int_field(json, "size")? as u64,
        },
        "contact" => Attachment::Contact {
            name: string_field(json, "name")?,
            phone: string_field(json, "phone")?,
        },
        "location" => Attachment::Location {
            latitude: field(json, "latitude")?
                .as_f64()
                .ok_or_else(|| "latitude must be a number".to_string())?,
            longitude: field(json, "longitude")?
                .as_f64()
                .ok_or_else(|| "longitude must be a number".to_string())?,
        },
        "poll" => Attachment::Poll { question: string_field(json, "question")? },
        "unsupported" => Attachment::Unsupported { name: string_field(json, "name")? },
        other => return Err(format!("unknown attachment '{}'", other)),
    })
}

fn message_to_json(message: &Message) -> Json {
    obj(vec![
        ("id", ji(message.id as i64)),
        ("local_id", ji(message.local_id)),
        ("peer", js(&message.peer.to_string())),
        ("from_id", opt_ji(message.from_id)),
        ("from_name", opt_js(&message.from_name)),
        ("text", text_to_json(&message.text)),
        ("date", ji(message.date as i64)),
        ("edit_date", opt_ji(message.edit_date.map(|value| value as i64))),
        ("out", jb(message.out)),
        ("status", js(message.status.name())),
        ("reply_to", opt_ji(message.reply_to.map(|value| value as i64))),
        ("attachment", message.attachment.as_ref().map(attachment_to_json).unwrap_or(Json::Null)),
        ("forward_from", opt_js(&message.forward_from)),
    ])
}

fn message_from_json(json: &Json) -> Result<Message, String> {
    Ok(Message {
        id: int_field(json, "id")? as i32,
        local_id: int_field(json, "local_id")?,
        peer: peer_field(json, "peer")?,
        from_id: opt_int_field(json, "from_id"),
        from_name: opt_string_field(json, "from_name"),
        text: text_from_json(field(json, "text")?)?,
        date: int_field(json, "date")? as i32,
        edit_date: opt_int_field(json, "edit_date").map(|value| value as i32),
        out: bool_field(json, "out")?,
        status: MessageStatus::parse(&string_field(json, "status")?)
            .ok_or_else(|| "unknown message status".to_string())?,
        reply_to: opt_int_field(json, "reply_to").map(|value| value as i32),
        attachment: opt_field(json, "attachment", attachment_from_json)?,
        forward_from: opt_string_field(json, "forward_from"),
    })
}

fn preview_to_json(preview: &MessagePreview) -> Json {
    obj(vec![
        ("text", js(&preview.text)),
        ("date", ji(preview.date as i64)),
        ("out", jb(preview.out)),
        ("status", js(preview.status.name())),
        ("sender", opt_js(&preview.sender)),
    ])
}

fn preview_from_json(json: &Json) -> Result<MessagePreview, String> {
    Ok(MessagePreview {
        text: string_field(json, "text")?,
        date: int_field(json, "date")? as i32,
        out: bool_field(json, "out")?,
        status: MessageStatus::parse(&string_field(json, "status")?)
            .ok_or_else(|| "unknown message status".to_string())?,
        sender: opt_string_field(json, "sender"),
    })
}

fn chat_to_json(chat: &Chat) -> Json {
    obj(vec![
        ("peer", js(&chat.peer.to_string())),
        ("title", js(&chat.title)),
        ("kind", js(chat.kind.name())),
        ("last_message", chat.last_message.as_ref().map(preview_to_json).unwrap_or(Json::Null)),
        ("unread", ji(chat.unread as i64)),
        ("pinned", jb(chat.pinned)),
        ("muted", jb(chat.muted)),
        ("online", opt_jb(chat.online)),
        ("members", opt_ji(chat.members.map(|value| value as i64))),
    ])
}

fn chat_from_json(json: &Json) -> Result<Chat, String> {
    Ok(Chat {
        peer: peer_field(json, "peer")?,
        title: string_field(json, "title")?,
        kind: ChatKind::parse(&string_field(json, "kind")?)
            .ok_or_else(|| "unknown chat kind".to_string())?,
        last_message: opt_field(json, "last_message", preview_from_json)?,
        unread: int_field(json, "unread")? as i32,
        pinned: bool_field(json, "pinned")?,
        muted: bool_field(json, "muted")?,
        online: opt_bool_field(json, "online"),
        members: opt_int_field(json, "members").map(|value| value as i32),
    })
}

fn user_to_json(user: &User) -> Json {
    obj(vec![
        ("id", ji(user.id)),
        ("first_name", js(&user.first_name)),
        ("last_name", js(&user.last_name)),
        ("username", opt_js(&user.username)),
        ("phone", opt_js(&user.phone)),
        ("bot", jb(user.bot)),
        ("online", opt_jb(user.online)),
    ])
}

fn user_from_json(json: &Json) -> Result<User, String> {
    Ok(User {
        id: int_field(json, "id")?,
        first_name: string_field(json, "first_name")?,
        last_name: string_field(json, "last_name")?,
        username: opt_string_field(json, "username"),
        phone: opt_string_field(json, "phone"),
        bot: bool_field(json, "bot")?,
        online: opt_bool_field(json, "online"),
    })
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

pub fn event_to_json(event: &Event) -> Json {
    match event {
        Event::Tick { now } => obj(vec![("type", js("tick")), ("now", ji(*now as i64))]),
        Event::Connection(state) => {
            obj(vec![("type", js("connection")), ("state", js(state.name()))])
        }
        Event::CodeSent { phone_code_hash } => {
            obj(vec![("type", js("code_sent")), ("phone_code_hash", js(phone_code_hash))])
        }
        Event::PasswordRequired { hint } => obj(vec![("type", js("password_required")), ("hint", opt_js(hint))]),
        Event::SignUpRequired { phone_code_hash } => {
            obj(vec![("type", js("sign_up_required")), ("phone_code_hash", js(phone_code_hash))])
        }
        Event::SignedIn { user } => {
            obj(vec![("type", js("signed_in")), ("user", user_to_json(user))])
        }
        Event::SignedUp { user } => {
            obj(vec![("type", js("signed_up")), ("user", user_to_json(user))])
        }
        Event::LoggedOut => obj(vec![("type", js("logged_out"))]),
        Event::Dialogs { chats } => obj(vec![
            ("type", js("dialogs")),
            ("chats", Json::Array(chats.iter().map(chat_to_json).collect())),
        ]),
        Event::History { peer, messages, more } => obj(vec![
            ("type", js("history")),
            ("peer", js(&peer.to_string())),
            ("messages", Json::Array(messages.iter().map(message_to_json).collect())),
            ("more", jb(*more)),
        ]),
        Event::NewMessage { message, chat } => obj(vec![
            ("type", js("new_message")),
            ("message", message_to_json(message)),
            ("chat", chat.as_ref().map(chat_to_json).unwrap_or(Json::Null)),
        ]),
        Event::MessageSent { peer, local_id, id, date } => obj(vec![
            ("type", js("message_sent")),
            ("peer", js(&peer.to_string())),
            ("local_id", ji(*local_id)),
            ("id", ji(*id as i64)),
            ("date", ji(*date as i64)),
        ]),
        Event::MessageFailed { peer, local_id, error } => obj(vec![
            ("type", js("message_failed")),
            ("peer", js(&peer.to_string())),
            ("local_id", ji(*local_id)),
            ("error", js(error)),
        ]),
        Event::MessageEdited { message } => {
            obj(vec![("type", js("message_edited")), ("message", message_to_json(message))])
        }
        Event::MessagesDeleted { peer, ids } => obj(vec![
            ("type", js("messages_deleted")),
            ("peer", js(&peer.to_string())),
            ("ids", Json::Array(ids.iter().map(|id| ji(*id as i64)).collect())),
        ]),
        Event::ReadHistory { peer, max_id, outbox, unread } => obj(vec![
            ("type", js("read_history")),
            ("peer", js(&peer.to_string())),
            ("max_id", ji(*max_id as i64)),
            ("outbox", jb(*outbox)),
            ("unread", opt_ji(unread.map(|value| value as i64))),
        ]),
        Event::UserStatus { user_id, online } => obj(vec![
            ("type", js("user_status")),
            ("user_id", ji(*user_id)),
            ("online", jb(*online)),
        ]),
        Event::Typing { peer, user_id, name } => obj(vec![
            ("type", js("typing")),
            ("peer", js(&peer.to_string())),
            ("user_id", ji(*user_id)),
            ("name", opt_js(name)),
        ]),
        Event::Error { message } => {
            obj(vec![("type", js("error")), ("message", js(message))])
        }
    }
}

pub fn event_from_json(json: &Json) -> Result<Event, String> {
    Ok(match kind_of(json)?.as_str() {
        "tick" => Event::Tick { now: int_field(json, "now")? as i32 },
        "connection" => Event::Connection(
            ConnectionState::parse(&string_field(json, "state")?)
                .ok_or_else(|| "unknown connection state".to_string())?,
        ),
        "code_sent" => {
            Event::CodeSent { phone_code_hash: string_field(json, "phone_code_hash")? }
        }
        "password_required" => Event::PasswordRequired { hint: opt_string_field(json, "hint") },
        "sign_up_required" => {
            Event::SignUpRequired { phone_code_hash: string_field(json, "phone_code_hash")? }
        }
        "signed_in" => Event::SignedIn { user: user_from_json(field(json, "user")?)? },
        "signed_up" => Event::SignedUp { user: user_from_json(field(json, "user")?)? },
        "logged_out" => Event::LoggedOut,
        "dialogs" => Event::Dialogs { chats: array_field(json, "chats", chat_from_json)? },
        "history" => Event::History {
            peer: peer_field(json, "peer")?,
            messages: array_field(json, "messages", message_from_json)?,
            more: bool_field(json, "more")?,
        },
        "new_message" => Event::NewMessage {
            message: message_from_json(field(json, "message")?)?,
            chat: opt_field(json, "chat", chat_from_json)?,
        },
        "message_sent" => Event::MessageSent {
            peer: peer_field(json, "peer")?,
            local_id: int_field(json, "local_id")?,
            id: int_field(json, "id")? as i32,
            date: int_field(json, "date")? as i32,
        },
        "message_failed" => Event::MessageFailed {
            peer: peer_field(json, "peer")?,
            local_id: int_field(json, "local_id")?,
            error: string_field(json, "error")?,
        },
        "message_edited" => {
            Event::MessageEdited { message: message_from_json(field(json, "message")?)? }
        }
        "messages_deleted" => Event::MessagesDeleted {
            peer: peer_field(json, "peer")?,
            ids: ids_field(json, "ids")?,
        },
        "read_history" => Event::ReadHistory {
            peer: peer_field(json, "peer")?,
            max_id: int_field(json, "max_id")? as i32,
            outbox: bool_field(json, "outbox")?,
            unread: opt_int_field(json, "unread").map(|value| value as i32),
        },
        "user_status" => Event::UserStatus {
            user_id: int_field(json, "user_id")?,
            online: bool_field(json, "online")?,
        },
        "typing" => Event::Typing {
            peer: peer_field(json, "peer")?,
            user_id: int_field(json, "user_id")?,
            name: opt_string_field(json, "name"),
        },
        "error" => Event::Error { message: string_field(json, "message")? },
        other => return Err(format!("unknown event '{}'", other)),
    })
}

// ---------------------------------------------------------------------------
// View tree
// ---------------------------------------------------------------------------

fn size_to_json(size: Size) -> Json {
    js(&match size {
        Size::Auto => "auto".to_string(),
        Size::Px(value) => format!("px:{}", value),
        Size::Percent(value) => format!("pct:{}", value),
        Size::Flex(value) => format!("flex:{}", value),
    })
}

fn edges_to_json(edges: &Edges) -> Json {
    obj(vec![
        ("left", jf(edges.left)),
        ("top", jf(edges.top)),
        ("right", jf(edges.right)),
        ("bottom", jf(edges.bottom)),
    ])
}

fn color_to_json(color: Option<Color>) -> Json {
    color.map(|color| js(&color.hex_string())).unwrap_or(Json::Null)
}

fn style_to_json(style: &Style) -> Json {
    obj(vec![
        ("width", size_to_json(style.width)),
        ("height", size_to_json(style.height)),
        ("padding", edges_to_json(&style.padding)),
        ("margin", edges_to_json(&style.margin)),
        ("background", color_to_json(style.background)),
        ("foreground", color_to_json(style.foreground)),
        ("font_size", jf(style.font_size)),
        (
            "weight",
            js(match style.weight {
                FontWeight::Regular => "regular",
                FontWeight::Medium => "medium",
                FontWeight::Bold => "bold",
            }),
        ),
        ("italic", jb(style.italic)),
        ("underline", jb(style.underline)),
        (
            "align",
            js(match style.align {
                Align::Start => "start",
                Align::Center => "center",
                Align::End => "end",
                Align::Stretch => "stretch",
            }),
        ),
        (
            "justify",
            js(match style.justify {
                Justify::Start => "start",
                Justify::Center => "center",
                Justify::End => "end",
                Justify::SpaceBetween => "space_between",
            }),
        ),
        ("radius", jf(style.radius)),
        ("max_lines", opt_ji(style.max_lines.map(|value| value as i64))),
        ("gap", jf(style.gap)),
    ])
}

fn span_to_json(span: &Span) -> Json {
    let style = &span.style;
    obj(vec![
        ("text", js(&span.text)),
        ("bold", jb(style.bold)),
        ("italic", jb(style.italic)),
        ("underline", jb(style.underline)),
        ("strike", jb(style.strike)),
        ("code", jb(style.code)),
        ("pre", jb(style.pre)),
        ("spoiler", jb(style.spoiler)),
        ("blockquote", jb(style.blockquote)),
        ("mention", jb(style.mention)),
        ("link", opt_js(&style.link)),
    ])
}

fn nodes_to_json(children: &[Node]) -> Json {
    Json::Array(children.iter().map(node_to_json).collect())
}

pub fn node_to_json(node: &Node) -> Json {
    match node {
        Node::Column { style, children } => obj(vec![
            ("type", js("column")),
            ("style", style_to_json(style)),
            ("children", nodes_to_json(children)),
        ]),
        Node::Row { style, children } => obj(vec![
            ("type", js("row")),
            ("style", style_to_json(style)),
            ("children", nodes_to_json(children)),
        ]),
        Node::List { style, children } => obj(vec![
            ("type", js("list")),
            ("style", style_to_json(style)),
            ("children", nodes_to_json(children)),
        ]),
        Node::Text { style, spans } => obj(vec![
            ("type", js("text")),
            ("style", style_to_json(style)),
            ("spans", Json::Array(spans.iter().map(span_to_json).collect())),
        ]),
        Node::Avatar { style, title, color, online } => obj(vec![
            ("type", js("avatar")),
            ("style", style_to_json(style)),
            ("title", js(title)),
            ("color", js(&color.hex_string())),
            ("online", opt_jb(*online)),
        ]),
        Node::Badge { style, text } => {
            obj(vec![("type", js("badge")), ("style", style_to_json(style)), ("text", js(text))])
        }
        Node::Button { style, label, action, enabled } => obj(vec![
            ("type", js("button")),
            ("style", style_to_json(style)),
            ("label", js(label)),
            ("action", action_to_json(action)),
            ("enabled", jb(*enabled)),
        ]),
        Node::Input { style, id, value, placeholder, secure, multiline } => obj(vec![
            ("type", js("input")),
            ("style", style_to_json(style)),
            ("id", js(id)),
            ("value", js(value)),
            ("placeholder", js(placeholder)),
            ("secure", jb(*secure)),
            ("multiline", jb(*multiline)),
        ]),
        Node::Image { style, url, label } => obj(vec![
            ("type", js("image")),
            ("style", style_to_json(style)),
            ("url", js(url)),
            ("label", js(label)),
        ]),
        Node::Divider { style } => {
            obj(vec![("type", js("divider")), ("style", style_to_json(style))])
        }
        Node::Spacer { size } => obj(vec![("type", js("spacer")), ("size", jf(*size))]),
        Node::Tap { action, child } => obj(vec![
            ("type", js("tap")),
            ("action", action_to_json(action)),
            ("child", node_to_json(child)),
        ]),
    }
}
