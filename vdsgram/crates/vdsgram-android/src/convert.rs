//! The objects of the Telegram API as the model of the interface.
//!
//! The interface has a small model of its own (a chat, a message, a user);
//! the API has dozens of constructors for the same things. Everything is
//! translated here, once, so that neither the runtime nor the interface has
//! to know about `messages.dialogsSlice` or `updateShortChatMessage`.
//!
//! [`Directory`] remembers the users and chats that came with an answer, so
//! that a message can be shown with the name of its sender.

use std::collections::BTreeMap;

use vdsgram_api::{objects, types};
use vdsgram_client::updates::UpdateEvent;
use vdsgram_ui::text::utf16_to_byte;
use vdsgram_ui::{
    Attachment, Chat, ChatKind, Entity, EntityKind, Event, FormattedText, Message, MessagePreview,
    MessageStatus, PeerId, PeerKind, User,
};

// ---------------------------------------------------------------------------
// Peers, users and chats
// ---------------------------------------------------------------------------

pub fn peer_from_tl(peer: &types::Peer) -> PeerId {
    match peer {
        types::Peer::PeerUser(peer) => PeerId::user(peer.user_id),
        types::Peer::PeerChat(peer) => PeerId::chat(peer.chat_id),
        types::Peer::PeerChannel(peer) => PeerId::channel(peer.channel_id),
    }
}

pub fn peer_to_tl(peer: PeerId) -> types::Peer {
    match peer.kind {
        PeerKind::User => types::Peer::PeerUser(objects::PeerUser { user_id: peer.id }),
        PeerKind::Chat => types::Peer::PeerChat(objects::PeerChat { chat_id: peer.id }),
        PeerKind::Channel => {
            types::Peer::PeerChannel(objects::PeerChannel { channel_id: peer.id })
        }
    }
}

fn online(status: &Option<types::UserStatus>) -> Option<bool> {
    match status {
        Some(types::UserStatus::UserStatusOnline(_)) => Some(true),
        Some(types::UserStatus::UserStatusOffline(_))
        | Some(types::UserStatus::UserStatusRecently(_))
        | Some(types::UserStatus::UserStatusLastWeek(_))
        | Some(types::UserStatus::UserStatusLastMonth(_)) => Some(false),
        _ => None,
    }
}

pub fn user_from_tl(user: &types::User) -> Option<User> {
    match user {
        types::User::UserEmpty(user) => Some(User {
            id: user.id,
            first_name: "Deleted account".to_string(),
            last_name: String::new(),
            username: None,
            phone: None,
            bot: false,
            online: Some(false),
        }),
        types::User::User(user) => Some(User {
            id: user.id,
            first_name: user.first_name.clone().unwrap_or_default(),
            last_name: user.last_name.clone().unwrap_or_default(),
            username: user.username.clone(),
            phone: user.phone.clone(),
            bot: user.bot,
            online: online(&user.status),
        }),
    }
}

/// The chat list entry of a private conversation.
pub fn private_chat(user: &User) -> Chat {
    Chat {
        peer: PeerId::user(user.id),
        title: user.display_name(),
        kind: if user.bot { ChatKind::Bot } else { ChatKind::Private },
        last_message: None,
        unread: 0,
        pinned: false,
        muted: false,
        online: user.online,
        members: None,
    }
}

/// A chat, a group or a channel. Communities have no counterpart in the
/// interface yet and are left out.
pub fn chat_from_tl(chat: &types::Chat) -> Option<Chat> {
    let (peer, title, kind, members) = match chat {
        types::Chat::ChatEmpty(_) => return None,
        types::Chat::Chat(chat) => {
            (PeerId::chat(chat.id), chat.title.clone(), ChatKind::Group, Some(chat.participants_count))
        }
        types::Chat::ChatForbidden(chat) => {
            (PeerId::chat(chat.id), chat.title.clone(), ChatKind::Group, None)
        }
        types::Chat::Channel(channel) => {
            let kind = if channel.broadcast { ChatKind::Channel } else { ChatKind::Group };
            (PeerId::channel(channel.id), channel.title.clone(), kind, channel.participants_count)
        }
        types::Chat::ChannelForbidden(channel) => {
            let kind = if channel.broadcast { ChatKind::Channel } else { ChatKind::Group };
            (PeerId::channel(channel.id), channel.title.clone(), kind, None)
        }
        types::Chat::Community(_) | types::Chat::CommunityForbidden(_) => return None,
    };
    Some(Chat {
        peer,
        title,
        kind,
        last_message: None,
        unread: 0,
        pinned: false,
        muted: false,
        online: None,
        members,
    })
}

/// The users and chats that came with an answer.
#[derive(Clone, Debug, Default)]
pub struct Directory {
    users: BTreeMap<i64, User>,
    chats: BTreeMap<PeerId, Chat>,
    hashes: BTreeMap<PeerId, i64>,
    self_id: Option<i64>,
}

impl Directory {
    pub fn add_users(&mut self, users: &[types::User]) {
        for user in users {
            if let types::User::User(user) = user {
                if user.self_ {
                    self.self_id = Some(user.id);
                }
                if let Some(hash) = user.access_hash {
                    self.hashes.insert(PeerId::user(user.id), hash);
                }
            }
            if let Some(user) = user_from_tl(user) {
                self.users.insert(user.id, user);
            }
        }
    }

    pub fn add_chats(&mut self, chats: &[types::Chat]) {
        for chat in chats {
            match chat {
                types::Chat::Channel(channel) => {
                    if let Some(hash) = channel.access_hash {
                        self.hashes.insert(PeerId::channel(channel.id), hash);
                    }
                }
                types::Chat::ChannelForbidden(channel) => {
                    self.hashes.insert(PeerId::channel(channel.id), channel.access_hash);
                }
                _ => {}
            }
            if let Some(chat) = chat_from_tl(chat) {
                self.chats.insert(chat.peer, chat);
            }
        }
    }

    pub fn user(&self, id: i64) -> Option<&User> {
        self.users.get(&id)
    }

    pub fn chat(&self, peer: PeerId) -> Option<&Chat> {
        self.chats.get(&peer)
    }

    /// The access hash a request needs to name a user or a channel.
    pub fn access_hash(&self, peer: PeerId) -> Option<i64> {
        self.hashes.get(&peer).copied()
    }

    /// The id of the account, once an answer named it.
    pub fn self_id(&self) -> Option<i64> {
        self.self_id
    }

    /// The name to show for a peer.
    pub fn name_of(&self, peer: PeerId) -> Option<String> {
        match peer.kind {
            PeerKind::User => self.users.get(&peer.id).map(|user| user.display_name()),
            _ => self.chats.get(&peer).map(|chat| chat.title.clone()),
        }
    }

    /// The chat list entry of a peer, as far as it is known.
    pub fn chat_for(&self, peer: PeerId) -> Option<Chat> {
        match peer.kind {
            PeerKind::User => self.users.get(&peer.id).map(private_chat),
            _ => self.chats.get(&peer).cloned(),
        }
    }
}

// ---------------------------------------------------------------------------
// Text and attachments
// ---------------------------------------------------------------------------

/// The text between two UTF-16 offsets.
fn utf16_slice(text: &str, offset: i32, length: i32) -> String {
    if offset < 0 || length <= 0 {
        return String::new();
    }
    let start = utf16_to_byte(text, offset as usize);
    let end = utf16_to_byte(text, (offset + length) as usize);
    text[start..end].to_string()
}

/// The formatting entities of a message. Offsets stay in UTF-16 code
/// units, which is what both Telegram and the interface count in.
pub fn entities_from_tl(entities: &[types::MessageEntity], text: &str) -> Vec<Entity> {
    let mut out = Vec::new();
    for entity in entities {
        let (kind, offset, length, url, language) = match entity {
            types::MessageEntity::MessageEntityBold(entity) => {
                (EntityKind::Bold, entity.offset, entity.length, None, None)
            }
            types::MessageEntity::MessageEntityItalic(entity) => {
                (EntityKind::Italic, entity.offset, entity.length, None, None)
            }
            types::MessageEntity::MessageEntityUnderline(entity) => {
                (EntityKind::Underline, entity.offset, entity.length, None, None)
            }
            types::MessageEntity::MessageEntityStrike(entity) => {
                (EntityKind::Strike, entity.offset, entity.length, None, None)
            }
            types::MessageEntity::MessageEntityCode(entity) => {
                (EntityKind::Code, entity.offset, entity.length, None, None)
            }
            types::MessageEntity::MessageEntityPre(entity) => (
                EntityKind::Pre,
                entity.offset,
                entity.length,
                None,
                Some(entity.language.clone()),
            ),
            types::MessageEntity::MessageEntityTextUrl(entity) => (
                EntityKind::TextUrl,
                entity.offset,
                entity.length,
                Some(entity.url.clone()),
                None,
            ),
            // A bare link is its own target.
            types::MessageEntity::MessageEntityUrl(entity) => {
                let url = utf16_slice(text, entity.offset, entity.length);
                (EntityKind::TextUrl, entity.offset, entity.length, Some(url), None)
            }
            types::MessageEntity::MessageEntityMention(entity) => {
                (EntityKind::Mention, entity.offset, entity.length, None, None)
            }
            types::MessageEntity::MessageEntityMentionName(entity) => {
                (EntityKind::Mention, entity.offset, entity.length, None, None)
            }
            types::MessageEntity::MessageEntityHashtag(entity) => {
                (EntityKind::Hashtag, entity.offset, entity.length, None, None)
            }
            types::MessageEntity::MessageEntityEmail(entity) => {
                (EntityKind::Email, entity.offset, entity.length, None, None)
            }
            types::MessageEntity::MessageEntityPhone(entity) => {
                (EntityKind::Phone, entity.offset, entity.length, None, None)
            }
            types::MessageEntity::MessageEntitySpoiler(entity) => {
                (EntityKind::Spoiler, entity.offset, entity.length, None, None)
            }
            types::MessageEntity::MessageEntityBlockquote(entity) => {
                (EntityKind::Blockquote, entity.offset, entity.length, None, None)
            }
            // Everything else has no counterpart in the interface.
            _ => continue,
        };
        if offset < 0 || length <= 0 {
            continue;
        }
        out.push(Entity { kind, offset: offset as usize, length: length as usize, url, language });
    }
    out
}

fn largest_size(sizes: &[types::PhotoSize]) -> (u32, u32) {
    let mut best = (0u32, 0u32);
    for size in sizes {
        let (width, height) = match size {
            types::PhotoSize::PhotoSize(size) => (size.w, size.h),
            types::PhotoSize::PhotoCachedSize(size) => (size.w, size.h),
            types::PhotoSize::PhotoSizeProgressive(size) => (size.w, size.h),
            _ => continue,
        };
        let (width, height) = (width.max(0) as u32, height.max(0) as u32);
        if width * height > best.0 * best.1 {
            best = (width, height);
        }
    }
    best
}

fn location(geo: &types::GeoPoint) -> Option<Attachment> {
    match geo {
        types::GeoPoint::GeoPoint(point) => {
            Some(Attachment::Location { latitude: point.lat, longitude: point.long })
        }
        types::GeoPoint::GeoPointEmpty(_) => None,
    }
}

fn document(media: &objects::MessageMediaDocument) -> Attachment {
    let document = match &media.document {
        Some(types::Document::Document(document)) => document,
        _ => return Attachment::Unsupported { name: "Document".to_string() },
    };
    let mut video = None;
    let mut audio = None;
    let mut sticker = None;
    let mut filename = None;
    let mut animated = false;
    for attribute in &document.attributes {
        match attribute {
            types::DocumentAttribute::DocumentAttributeVideo(attribute) => video = Some(attribute),
            types::DocumentAttribute::DocumentAttributeAudio(attribute) => audio = Some(attribute),
            types::DocumentAttribute::DocumentAttributeSticker(attribute) => sticker = Some(attribute),
            types::DocumentAttribute::DocumentAttributeFilename(attribute) => {
                filename = Some(attribute.file_name.clone())
            }
            types::DocumentAttribute::DocumentAttributeAnimated(_) => animated = true,
            _ => {}
        }
    }
    if let Some(video) = video {
        return Attachment::Video {
            duration: video.duration.max(0.0) as u32,
            width: video.w.max(0) as u32,
            height: video.h.max(0) as u32,
        };
    }
    if let Some(audio) = audio {
        if audio.voice {
            return Attachment::Voice { duration: audio.duration.max(0) as u32 };
        }
    }
    if let Some(sticker) = sticker {
        return Attachment::Sticker { emoji: sticker.alt.clone() };
    }
    if animated {
        return Attachment::File { name: "Animation".to_string(), size: document.size.max(0) as u64 };
    }
    Attachment::File {
        name: filename.unwrap_or_else(|| document.mime_type.clone()),
        size: document.size.max(0) as u64,
    }
}

/// What a message carries besides its text.
pub fn attachment_from_tl(media: &types::MessageMedia) -> Option<Attachment> {
    let unsupported = |name: &str| Some(Attachment::Unsupported { name: name.to_string() });
    match media {
        types::MessageMedia::MessageMediaEmpty(_) => None,
        // The link itself stays in the text.
        types::MessageMedia::MessageMediaWebPage(_) => None,
        types::MessageMedia::MessageMediaPhoto(media) => {
            let (width, height) = match &media.photo {
                Some(types::Photo::Photo(photo)) => largest_size(&photo.sizes),
                _ => (0, 0),
            };
            Some(Attachment::Photo { width, height, caption: None })
        }
        types::MessageMedia::MessageMediaDocument(media) => Some(document(media)),
        types::MessageMedia::MessageMediaContact(media) => Some(Attachment::Contact {
            name: format!("{} {}", media.first_name, media.last_name).trim().to_string(),
            phone: media.phone_number.clone(),
        }),
        types::MessageMedia::MessageMediaGeo(media) => location(&media.geo),
        types::MessageMedia::MessageMediaGeoLive(media) => location(&media.geo),
        types::MessageMedia::MessageMediaVenue(media) => location(&media.geo),
        types::MessageMedia::MessageMediaPoll(media) => match &media.poll {
            types::Poll::Poll(poll) => match &poll.question {
                types::TextWithEntities::TextWithEntities(question) => {
                    Some(Attachment::Poll { question: question.text.clone() })
                }
            },
        },
        types::MessageMedia::MessageMediaDice(media) => {
            unsupported(&format!("Dice {}", media.emoticon))
        }
        types::MessageMedia::MessageMediaUnsupported(_) => unsupported("Unsupported"),
        types::MessageMedia::MessageMediaGame(_) => unsupported("Game"),
        types::MessageMedia::MessageMediaInvoice(_) => unsupported("Invoice"),
        types::MessageMedia::MessageMediaStory(_) => unsupported("Story"),
        types::MessageMedia::MessageMediaGiveaway(_) => unsupported("Giveaway"),
        types::MessageMedia::MessageMediaGiveawayResults(_) => unsupported("Giveaway results"),
        types::MessageMedia::MessageMediaPaidMedia(_) => unsupported("Paid media"),
        types::MessageMedia::MessageMediaToDo(_) => unsupported("To-do list"),
        types::MessageMedia::MessageMediaVideoStream(_) => unsupported("Video stream"),
        types::MessageMedia::MessageMediaWidget(_) => unsupported("Widget"),
    }
}

/// What a service message says, in one line.
fn service_text(action: &types::MessageAction, directory: &Directory) -> String {
    let name = |id: i64| {
        directory.user(id).map(|user| user.display_name()).unwrap_or_else(|| format!("User {}", id))
    };
    match action {
        types::MessageAction::MessageActionChatCreate(action) => {
            format!("Created the group «{}»", action.title)
        }
        types::MessageAction::MessageActionChatEditTitle(action) => {
            format!("Renamed the group to «{}»", action.title)
        }
        types::MessageAction::MessageActionChatEditPhoto(_) => "Changed the group photo".to_string(),
        types::MessageAction::MessageActionChatDeletePhoto(_) => "Removed the group photo".to_string(),
        types::MessageAction::MessageActionChatAddUser(action) => match action.users.as_slice() {
            [user] => format!("{} joined the group", name(*user)),
            users => format!("Added {} members", users.len()),
        },
        types::MessageAction::MessageActionChatDeleteUser(action) => {
            format!("{} left the group", name(action.user_id))
        }
        types::MessageAction::MessageActionChatJoinedByLink(action) => {
            format!("{} joined the group via an invite link", name(action.inviter_id))
        }
        types::MessageAction::MessageActionChatJoinedByRequest(_) => {
            "Joined the group by request".to_string()
        }
        types::MessageAction::MessageActionChannelCreate(action) => {
            format!("Created the channel «{}»", action.title)
        }
        types::MessageAction::MessageActionChatMigrateTo(_) => {
            "The group was upgraded to a supergroup".to_string()
        }
        types::MessageAction::MessageActionChannelMigrateFrom(action) => {
            format!("The supergroup «{}» was created from a group", action.title)
        }
        types::MessageAction::MessageActionPinMessage(_) => "Pinned a message".to_string(),
        types::MessageAction::MessageActionHistoryClear(_) => "Cleared the history".to_string(),
        types::MessageAction::MessageActionPhoneCall(action) => {
            let mut text = if action.video { "Video call" } else { "Phone call" }.to_string();
            if let Some(duration) = action.duration {
                text.push_str(&format!(" ({})", vdsgram_ui::time::format_duration(duration.max(0) as u32)));
            }
            text
        }
        types::MessageAction::MessageActionGroupCall(_) => "Group call".to_string(),
        types::MessageAction::MessageActionGroupCallScheduled(_) => {
            "Scheduled a group call".to_string()
        }
        types::MessageAction::MessageActionInviteToGroupCall(action) => {
            format!("Invited {} members to a group call", action.users.len())
        }
        types::MessageAction::MessageActionScreenshotTaken(_) => "Took a screenshot".to_string(),
        types::MessageAction::MessageActionContactSignUp(_) => "Joined Telegram".to_string(),
        types::MessageAction::MessageActionSetMessagesTTL(action) => {
            if action.period <= 0 {
                "Disabled the auto-delete timer".to_string()
            } else {
                format!("Set the auto-delete timer to {} seconds", action.period)
            }
        }
        types::MessageAction::MessageActionTopicCreate(action) => {
            format!("Created the topic «{}»", action.title)
        }
        types::MessageAction::MessageActionTopicEdit(_) => "Edited the topic".to_string(),
        types::MessageAction::MessageActionCustomAction(action) => action.message.clone(),
        _ => "Service message".to_string(),
    }
}

// ---------------------------------------------------------------------------
// Messages
// ---------------------------------------------------------------------------

fn sender(from: &Option<types::Peer>, directory: &Directory) -> (Option<i64>, Option<String>) {
    let peer = from.as_ref().map(peer_from_tl);
    let id = peer.filter(|peer| peer.kind == PeerKind::User).map(|peer| peer.id);
    let name = peer.and_then(|peer| directory.name_of(peer));
    (id, name)
}

/// One message of the API as a message of the interface. Empty messages
/// have nothing to show and give `None`.
pub fn message_from_tl(message: &types::Message, directory: &Directory) -> Option<Message> {
    match message {
        types::Message::MessageEmpty(_) => None,
        types::Message::Message(message) => {
            let (from_id, from_name) = sender(&message.from_id, directory);
            let status = if message.out { MessageStatus::Sent } else { MessageStatus::Read };
            Some(Message {
                id: message.id,
                local_id: 0,
                peer: peer_from_tl(&message.peer_id),
                from_id,
                from_name: from_name.or_else(|| message.post_author.clone()),
                text: FormattedText {
                    text: message.message.clone(),
                    entities: entities_from_tl(
                        message.entities.as_deref().unwrap_or(&[]),
                        &message.message,
                    ),
                },
                date: message.date,
                edit_date: message.edit_date,
                out: message.out,
                status,
                reply_to: message.reply_to.as_ref().and_then(|reply| match reply {
                    types::MessageReplyHeader::MessageReplyHeader(reply) => reply.reply_to_msg_id,
                    types::MessageReplyHeader::MessageReplyStoryHeader(_) => None,
                }),
                attachment: message.media.as_ref().and_then(attachment_from_tl),
                forward_from: message.fwd_from.as_ref().and_then(|forward| match forward {
                    types::MessageFwdHeader::MessageFwdHeader(forward) => {
                        forward.from_name.clone().or_else(|| {
                            forward
                                .from_id
                                .as_ref()
                                .and_then(|peer| directory.name_of(peer_from_tl(peer)))
                        })
                    }
                }),
            })
        }
        types::Message::MessageService(message) => {
            let (from_id, from_name) = sender(&message.from_id, directory);
            let status = if message.out { MessageStatus::Sent } else { MessageStatus::Read };
            Some(Message {
                id: message.id,
                local_id: 0,
                peer: peer_from_tl(&message.peer_id),
                from_id,
                from_name,
                text: FormattedText::plain(service_text(&message.action, directory)),
                date: message.date,
                edit_date: None,
                out: message.out,
                status,
                reply_to: None,
                attachment: None,
                forward_from: None,
            })
        }
    }
}

/// The message the server describes in its short form.
pub fn short_message(
    id: i32,
    out: bool,
    peer: &types::Peer,
    from: &Option<types::Peer>,
    text: &str,
    date: i32,
    directory: &Directory,
) -> Message {
    let (from_id, from_name) = sender(from, directory);
    Message {
        id,
        local_id: 0,
        peer: peer_from_tl(peer),
        from_id,
        from_name,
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

fn message_id(message: &types::Message) -> Option<i32> {
    match message {
        types::Message::MessageEmpty(_) => None,
        types::Message::Message(message) => Some(message.id),
        types::Message::MessageService(message) => Some(message.id),
    }
}

fn message_peer(message: &types::Message) -> Option<PeerId> {
    match message {
        types::Message::MessageEmpty(_) => None,
        types::Message::Message(message) => Some(peer_from_tl(&message.peer_id)),
        types::Message::MessageService(message) => Some(peer_from_tl(&message.peer_id)),
    }
}

/// The last message of a chat, as the chat list shows it. The rule is the
/// one the interface applies to a message that arrives later: an
/// attachment speaks for the message, and a group shows who sent it.
pub fn preview_of(message: &Message, kind: ChatKind) -> MessagePreview {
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

// ---------------------------------------------------------------------------
// Dialogs and history
// ---------------------------------------------------------------------------

/// The chat list of a `messages.getDialogs` answer.
pub fn dialogs_from_tl(dialogs: &types::messages::Dialogs, directory: &mut Directory) -> Vec<Chat> {
    let (list, messages, chats, users) = match dialogs {
        types::messages::Dialogs::Dialogs(dialogs) => {
            (&dialogs.dialogs, &dialogs.messages, &dialogs.chats, &dialogs.users)
        }
        types::messages::Dialogs::DialogsSlice(dialogs) => {
            (&dialogs.dialogs, &dialogs.messages, &dialogs.chats, &dialogs.users)
        }
        // Nothing changed since the last answer.
        types::messages::Dialogs::DialogsNotModified(_) => return Vec::new(),
    };
    directory.add_users(users);
    directory.add_chats(chats);

    let mut out = Vec::new();
    for dialog in list {
        let types::Dialog::Dialog(dialog) = dialog else { continue };
        let peer = peer_from_tl(&dialog.peer);
        let Some(mut chat) = directory.chat_for(peer) else { continue };
        chat.unread = dialog.unread_count;
        chat.pinned = dialog.pinned;
        chat.muted = match &dialog.notify_settings {
            types::PeerNotifySettings::PeerNotifySettings(settings) => {
                settings.mute_until.map(|until| until > 0).unwrap_or(false)
            }
        };
        let top = messages.iter().find(|message| {
            message_id(message) == Some(dialog.top_message) && message_peer(message) == Some(peer)
        });
        if let Some(message) = top.and_then(|message| message_from_tl(message, directory)) {
            chat.last_message = Some(preview_of(&message, chat.kind));
        }
        out.push(chat);
    }
    out
}

/// The messages of a `messages.getHistory` answer and whether older ones
/// exist.
pub fn history_from_tl(
    messages: &types::messages::Messages,
    peer: PeerId,
    directory: &mut Directory,
) -> (Vec<Message>, bool) {
    let (list, chats, users, more) = match messages {
        types::messages::Messages::Messages(messages) => {
            (&messages.messages, &messages.chats, &messages.users, false)
        }
        types::messages::Messages::MessagesSlice(messages) => {
            let more = messages.count > messages.messages.len() as i32;
            (&messages.messages, &messages.chats, &messages.users, more)
        }
        types::messages::Messages::ChannelMessages(messages) => {
            let more = messages.count > messages.messages.len() as i32;
            (&messages.messages, &messages.chats, &messages.users, more)
        }
        types::messages::Messages::MessagesNotModified(_) => return (Vec::new(), false),
    };
    directory.add_users(users);
    directory.add_chats(chats);
    let out = list
        .iter()
        .filter_map(|message| message_from_tl(message, directory))
        .filter(|message| message.peer == peer)
        .collect();
    (out, more)
}

// ---------------------------------------------------------------------------
// Updates
// ---------------------------------------------------------------------------

/// What an update means for the interface.
#[derive(Clone, Debug, PartialEq)]
pub enum Translated {
    Event(Event),
    /// Messages were deleted. Without a channel the server does not say
    /// where, so the peer has to be looked up among the chats that are
    /// open.
    Deleted { peer: Option<PeerId>, ids: Vec<i32> },
}

/// One update as an event of the interface.
pub fn translate_update(update: &UpdateEvent, directory: &Directory) -> Option<Translated> {
    Some(match update {
        UpdateEvent::NewMessage { message } => Translated::Event(Event::NewMessage {
            message: message_from_tl(message, directory)?,
            chat: None,
        }),
        UpdateEvent::ShortMessage { id, out, peer, from, text, date, .. } => {
            Translated::Event(Event::NewMessage {
                message: short_message(*id, *out, peer, from, text, *date, directory),
                chat: None,
            })
        }
        UpdateEvent::EditMessage { message } => Translated::Event(Event::MessageEdited {
            message: message_from_tl(message, directory)?,
        }),
        UpdateEvent::DeleteMessages { ids, channel_id } => Translated::Deleted {
            peer: channel_id.map(PeerId::channel),
            ids: ids.clone(),
        },
        UpdateEvent::ReadHistoryOutbox { peer, max_id } => Translated::Event(Event::ReadHistory {
            peer: peer_from_tl(peer),
            max_id: *max_id,
            outbox: true,
            unread: None,
        }),
        UpdateEvent::ReadHistoryInbox { peer, max_id, unread_count } => {
            Translated::Event(Event::ReadHistory {
                peer: peer_from_tl(peer),
                max_id: *max_id,
                outbox: false,
                unread: Some(*unread_count),
            })
        }
        UpdateEvent::UserStatus { user_id, online } => {
            Translated::Event(Event::UserStatus { user_id: *user_id, online: *online })
        }
        UpdateEvent::Typing { peer, user_id } => Translated::Event(Event::Typing {
            peer: peer_from_tl(peer),
            user_id: *user_id,
            name: directory.user(*user_id).map(|user| user.display_name()),
        }),
        // The answer to a message that was just sent, and everything this
        // client does not handle.
        UpdateEvent::MessageSent { .. } | UpdateEvent::Other { .. } => return None,
    })
}
