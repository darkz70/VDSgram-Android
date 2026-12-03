//! Pure translations from grammers to the platform-independent UI model.
//! Raw API types are tied to grammers' pinned schema version. No network
//! requests or state changes are made here.

use grammers_client::{peer::Peer, tl};
use grammers_session::types::{PeerId as TelegramPeerId, PeerKind as TelegramPeerKind};
use vdsgram_ui::{Attachment, Chat, ChatKind, Entity, EntityKind, FormattedText, Message, MessagePreview, MessageStatus, PeerId, PeerKind, User};

use crate::{Dialog, Message as TelegramMessage};

pub fn peer_id(id: TelegramPeerId) -> Option<PeerId> {
    let id_value = id.bare_id()?;
    Some(match id.kind() {
        TelegramPeerKind::User => PeerId::user(id_value),
        TelegramPeerKind::Chat => PeerId::chat(id_value),
        TelegramPeerKind::Channel => PeerId::channel(id_value),
    })
}

pub fn telegram_peer_id(id: PeerId) -> Option<TelegramPeerId> {
    match id.kind {
        PeerKind::User => TelegramPeerId::user(id.id),
        PeerKind::Chat => TelegramPeerId::chat(id.id),
        PeerKind::Channel => TelegramPeerId::channel(id.id),
    }
}

pub fn user(user: &grammers_client::peer::User) -> Option<User> {
    let id = user.id().bare_id()?;
    let online = match user.status() {
        tl::enums::UserStatus::Online(_) => Some(true),
        tl::enums::UserStatus::Offline(_) => Some(false),
        _ => None,
    };
    Some(User {
        id, first_name: user.first_name().unwrap_or_default().to_string(),
        last_name: user.last_name().unwrap_or_default().to_string(),
        username: user.username().map(str::to_owned),
        phone: user.phone().map(str::to_owned), bot: user.is_bot(), online,
    })
}

/// The chat corresponding to a peer, without dialog-specific information.
pub fn chat(peer: &Peer) -> Option<Chat> {
    let id = peer_id(peer.id())?;
    let (title, kind, online, members) = match peer {
        Peer::User(source) => {
            let u = user(source)?;
            (u.display_name(), if u.bot { ChatKind::Bot } else { ChatKind::Private }, u.online, None)
        }
        Peer::Group(group) => {
            let members = match &group.raw {
                tl::enums::Chat::Chat(chat) => Some(chat.participants_count),
                tl::enums::Chat::Channel(channel) => channel.participants_count,
                _ => None,
            };
            (group.title().unwrap_or("Unknown group").to_owned(), ChatKind::Group, None, members)
        }
        Peer::Channel(channel) => (channel.title().to_owned(), ChatKind::Channel, None, channel.raw.participants_count),
    };
    Some(Chat { peer: id, title, kind, last_message: None, unread: 0, pinned: false, muted: false, online, members })
}

/// Whether a UTF-16 position is at a character boundary. Reject malformed
/// entities instead of producing offsets that split surrogate pairs.
fn utf16_boundary(text: &str, offset: usize) -> bool {
    let mut pos = 0;
    for ch in text.chars() {
        if pos == offset { return true; }
        pos += ch.len_utf16();
    }
    pos == offset
}

fn utf16_slice(text: &str, start: usize, end: usize) -> String {
    let start = vdsgram_ui::text::utf16_to_byte(text, start);
    let end = vdsgram_ui::text::utf16_to_byte(text, end);
    text[start..end].to_owned()
}

/// Formatting ranges remain UTF-16 offsets as required by vdsgram-ui.
pub fn entities(entities: &[tl::enums::MessageEntity], text: &str) -> Vec<Entity> {
    use tl::enums::MessageEntity as E;
    let mut result = Vec::new();
    for entity in entities {
        let (kind, offset, length, url, language) = match entity {
            E::Bold(e) => (EntityKind::Bold, e.offset, e.length, None, None),
            E::Italic(e) => (EntityKind::Italic, e.offset, e.length, None, None),
            E::Underline(e) => (EntityKind::Underline, e.offset, e.length, None, None),
            E::Strike(e) => (EntityKind::Strike, e.offset, e.length, None, None),
            E::Code(e) => (EntityKind::Code, e.offset, e.length, None, None),
            E::Pre(e) => (EntityKind::Pre, e.offset, e.length, None, Some(e.language.clone())),
            E::TextUrl(e) => (EntityKind::TextUrl, e.offset, e.length, Some(e.url.clone()), None),
            E::Url(e) => (EntityKind::TextUrl, e.offset, e.length, None, None),
            E::Mention(e) => (EntityKind::Mention, e.offset, e.length, None, None),
            E::MentionName(e) => (EntityKind::Mention, e.offset, e.length, None, None),
            E::Hashtag(e) => (EntityKind::Hashtag, e.offset, e.length, None, None),
            E::Email(e) => (EntityKind::Email, e.offset, e.length, None, None),
            E::Phone(e) => (EntityKind::Phone, e.offset, e.length, None, None),
            E::Spoiler(e) => (EntityKind::Spoiler, e.offset, e.length, None, None),
            E::Blockquote(e) => (EntityKind::Blockquote, e.offset, e.length, None, None),
            _ => continue,
        };
        if offset < 0 || length <= 0 { continue; }
        let start = offset as usize;
        let Some(end) = start.checked_add(length as usize) else { continue; };
        if !utf16_boundary(text, start) || !utf16_boundary(text, end) { continue; }
        let url = if matches!(entity, E::Url(_)) { Some(utf16_slice(text, start, end)) } else { url };
        result.push(Entity { kind, offset: start, length: length as usize, url, language });
    }
    result
}

/// UI snapshot of a message. Empty placeholder messages are omitted. Complex
/// media is represented explicitly as unsupported until conversion is added.
pub fn message(message: &TelegramMessage, outbox_read: i32) -> Option<Message> {
    if matches!(&message.raw, tl::enums::Message::Empty(_)) { return None; }
    let id = message.id();
    let outgoing = message.outgoing();
    let text = message.text();
    let body = if message.action().is_some() && text.is_empty() { "[Service message]" } else { text };
    let formatted = FormattedText::new(body, entities(message.fmt_entities().map(Vec::as_slice).unwrap_or(&[]), body));
    let status = if outgoing && id > outbox_read { MessageStatus::Sent } else { MessageStatus::Read };
    Some(Message {
        id, local_id: 0, peer: peer_id(message.peer_id())?,
        from_id: message.sender_id().and_then(|id| id.bare_id()),
        from_name: message.sender().and_then(|peer| match peer {
            Peer::User(user) => Some(user.full_name()),
            _ => peer.name().map(str::to_owned),
        }).filter(|name| !name.is_empty()),
        text: formatted,
        date: message.date().timestamp() as i32,
        edit_date: message.edit_date().map(|d| d.timestamp() as i32),
        out: outgoing, status,
        reply_to: message.reply_to_message_id(),
        attachment: message.media().map(|_| Attachment::Unsupported { name: "Media".into() }),
        forward_from: None,
    })
}

/// Dialog metadata and its latest message. `now` is a Unix timestamp in
/// seconds and ensures expired mutes are not shown as active.
pub fn dialog(dialog: &Dialog, now: i32) -> Option<Chat> {
    let tl::enums::Dialog::Dialog(raw) = &dialog.raw else { return None; };
    let mut chat = chat(&dialog.peer)?;
    chat.unread = raw.unread_count.max(0);
    chat.pinned = raw.pinned;
    let tl::enums::PeerNotifySettings::Settings(settings) = &raw.notify_settings;
    chat.muted = settings.mute_until.is_some_and(|until| until > now);
    chat.last_message = dialog.last_message.as_ref().and_then(|last| message(last, raw.read_outbox_max_id)).map(|message| {
        let text = message.attachment.as_ref().map(Attachment::preview).unwrap_or_else(|| message.text.preview(120));
        MessagePreview { text, date: message.date, out: message.out, status: message.status, sender: message.from_name }
    });
    Some(chat)
}

#[cfg(test)]
mod tests {
    use super::*;
    use grammers_client::tl::types;

    #[test]
    fn peer_conversions_are_checked_and_round_trip() {
        for peer in [PeerId::user(1), PeerId::chat(2), PeerId::channel(3)] {
            assert_eq!(peer_id(telegram_peer_id(peer).unwrap()), Some(peer));
        }
        assert!(telegram_peer_id(PeerId::user(0)).is_none());
        assert!(peer_id(TelegramPeerId::self_user()).is_none());
    }

    #[test]
    fn formatting_uses_utf16_and_rejects_malformed_ranges() {
        let text = "A😀http://x";
        let input = vec![
            tl::enums::MessageEntity::Bold(types::MessageEntityBold { offset: 1, length: 2 }),
            tl::enums::MessageEntity::Url(types::MessageEntityUrl { offset: 3, length: 8 }),
            tl::enums::MessageEntity::Italic(types::MessageEntityItalic { offset: 2, length: 1 }),
            tl::enums::MessageEntity::Code(types::MessageEntityCode { offset: -1, length: 3 }),
            tl::enums::MessageEntity::Spoiler(types::MessageEntitySpoiler { offset: 3, length: i32::MAX }),
        ];
        let formatted = entities(&input, text);
        assert_eq!(formatted.len(), 2);
        assert_eq!((formatted[0].offset, formatted[0].length), (1, 2));
        assert_eq!(formatted[1].url.as_deref(), Some("http://x"));
    }
}
