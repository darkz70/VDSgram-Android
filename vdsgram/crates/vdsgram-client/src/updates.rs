//! Turning the many shapes of `Updates` into one list of events.
//!
//! The server sends new messages, edits, deletions and read marks in seven
//! different constructors. The UI should not have to know that, so every
//! `Updates` object is normalized here into [`ParsedUpdates`].

use vdsgram_api::{objects, types};
use vdsgram_tl::{Encodable, TlObject, TlReader};

use crate::error::ClientError;

/// One thing that happened.
#[derive(Clone, Debug, PartialEq)]
pub enum UpdateEvent {
    /// A new message with its full body.
    NewMessage { message: types::Message },
    /// A new message in a private chat or a basic group, in the short form
    /// the server uses when the full message would not fit.
    ShortMessage {
        id: i32,
        out: bool,
        peer: types::Peer,
        from: Option<types::Peer>,
        text: String,
        date: i32,
        pts: i32,
    },
    /// The message was edited.
    EditMessage { message: types::Message },
    /// The messages were deleted; `channel_id` is set for channels.
    DeleteMessages { ids: Vec<i32>, channel_id: Option<i64> },
    /// The other side read our messages.
    ReadHistoryOutbox { peer: types::Peer, max_id: i32 },
    /// We read the messages of the other side.
    ReadHistoryInbox { peer: types::Peer, max_id: i32, unread_count: i32 },
    /// A user went online or offline.
    UserStatus { user_id: i64, online: bool },
    /// A user is typing in a chat.
    Typing { peer: types::Peer, user_id: i64 },
    /// Our own message was delivered.
    MessageSent { id: i32, pts: i32, date: i32 },
    /// An update this client does not handle yet.
    Other { constructor: u32 },
}

/// A normalized `Updates` object.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParsedUpdates {
    pub events: Vec<UpdateEvent>,
    /// The users the events refer to.
    pub users: Vec<types::User>,
    /// The chats the events refer to.
    pub chats: Vec<types::Chat>,
    /// The new `pts` of the account, if the update carried one.
    pub pts: Option<i32>,
    pub date: Option<i32>,
    pub seq: Option<i32>,
}

fn peer_user(user_id: i64) -> types::Peer {
    types::Peer::PeerUser(objects::PeerUser { user_id })
}

fn peer_chat(chat_id: i64) -> types::Peer {
    types::Peer::PeerChat(objects::PeerChat { chat_id })
}

fn peer_channel(channel_id: i64) -> types::Peer {
    types::Peer::PeerChannel(objects::PeerChannel { channel_id })
}

fn user_id_of(peer: &types::Peer) -> i64 {
    match peer {
        types::Peer::PeerUser(user) => user.user_id,
        types::Peer::PeerChat(chat) => chat.chat_id,
        types::Peer::PeerChannel(channel) => channel.channel_id,
    }
}

fn push_update(out: &mut ParsedUpdates, update: types::Update) {
    use types::Update as U;
    let event = match update {
        U::UpdateNewMessage(u) => {
            out.pts = Some(u.pts);
            UpdateEvent::NewMessage { message: u.message }
        }
        U::UpdateNewChannelMessage(u) => UpdateEvent::NewMessage { message: u.message },
        U::UpdateNewScheduledMessage(u) => UpdateEvent::NewMessage { message: u.message },
        U::UpdateEditMessage(u) => {
            out.pts = Some(u.pts);
            UpdateEvent::EditMessage { message: u.message }
        }
        U::UpdateEditChannelMessage(u) => UpdateEvent::EditMessage { message: u.message },
        U::UpdateDeleteMessages(u) => {
            out.pts = Some(u.pts);
            UpdateEvent::DeleteMessages { ids: u.messages, channel_id: None }
        }
        U::UpdateDeleteChannelMessages(u) => UpdateEvent::DeleteMessages {
            ids: u.messages,
            channel_id: Some(u.channel_id),
        },
        U::UpdateReadHistoryInbox(u) => UpdateEvent::ReadHistoryInbox {
            peer: u.peer,
            max_id: u.max_id,
            unread_count: u.still_unread_count,
        },
        U::UpdateReadChannelInbox(u) => UpdateEvent::ReadHistoryInbox {
            peer: peer_channel(u.channel_id),
            max_id: u.max_id,
            unread_count: u.still_unread_count,
        },
        U::UpdateReadHistoryOutbox(u) => {
            UpdateEvent::ReadHistoryOutbox { peer: u.peer, max_id: u.max_id }
        }
        U::UpdateReadChannelOutbox(u) => UpdateEvent::ReadHistoryOutbox {
            peer: peer_channel(u.channel_id),
            max_id: u.max_id,
        },
        U::UpdateUserStatus(u) => UpdateEvent::UserStatus {
            user_id: u.user_id,
            online: matches!(u.status, types::UserStatus::UserStatusOnline(_)),
        },
        U::UpdateUserTyping(u) => {
            UpdateEvent::Typing { peer: peer_user(u.user_id), user_id: u.user_id }
        }
        U::UpdateChatUserTyping(u) => {
            UpdateEvent::Typing { peer: peer_chat(u.chat_id), user_id: user_id_of(&u.from_id) }
        }
        other => UpdateEvent::Other { constructor: other.constructor_id() },
    };
    out.events.push(event);
}

/// Normalizes a parsed `Updates` object.
pub fn normalize(updates: types::Updates) -> ParsedUpdates {
    let mut out = ParsedUpdates::default();
    match updates {
        types::Updates::UpdatesTooLong(_) => {}
        types::Updates::UpdateShortMessage(m) => {
            out.pts = Some(m.pts);
            out.date = Some(m.date);
            out.events.push(UpdateEvent::ShortMessage {
                id: m.id,
                out: m.out,
                peer: peer_user(m.user_id),
                from: if m.out { None } else { Some(peer_user(m.user_id)) },
                text: m.message,
                date: m.date,
                pts: m.pts,
            });
        }
        types::Updates::UpdateShortChatMessage(m) => {
            out.pts = Some(m.pts);
            out.date = Some(m.date);
            out.events.push(UpdateEvent::ShortMessage {
                id: m.id,
                out: m.out,
                peer: peer_chat(m.chat_id),
                from: Some(peer_user(m.from_id)),
                text: m.message,
                date: m.date,
                pts: m.pts,
            });
        }
        types::Updates::UpdateShort(short) => {
            out.date = Some(short.date);
            push_update(&mut out, short.update);
        }
        types::Updates::UpdatesCombined(combined) => {
            out.users = combined.users;
            out.chats = combined.chats;
            out.date = Some(combined.date);
            out.seq = Some(combined.seq);
            for update in combined.updates {
                push_update(&mut out, update);
            }
        }
        types::Updates::Updates(updates) => {
            out.users = updates.users;
            out.chats = updates.chats;
            out.date = Some(updates.date);
            out.seq = Some(updates.seq);
            for update in updates.updates {
                push_update(&mut out, update);
            }
        }
        types::Updates::UpdateShortSentMessage(sent) => {
            out.pts = Some(sent.pts);
            out.date = Some(sent.date);
            out.events.push(UpdateEvent::MessageSent {
                id: sent.id,
                pts: sent.pts,
                date: sent.date,
            });
        }
    }
    out
}

/// Parses and normalizes the body of an `Updates` object.
pub fn parse_updates(body: &[u8]) -> Result<ParsedUpdates, ClientError> {
    let mut reader = TlReader::new(body);
    let updates = types::Updates::deserialize(&mut reader)?;
    Ok(normalize(updates))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{sample_message, sample_user};
    use vdsgram_tl::to_bytes;

    fn update(update: types::Update) -> types::Updates {
        types::Updates::Updates(objects::Updates {
            updates: vec![update],
            users: vec![sample_user(7)],
            chats: Vec::new(),
            date: 1_700_000_012,
            seq: 3,
        })
    }

    #[test]
    fn new_messages_carry_their_users_and_the_new_pts() {
        let body = to_bytes(&update(types::Update::UpdateNewMessage(objects::UpdateNewMessage {
            message: sample_message(5, "hello"),
            pts: 42,
            pts_count: 1,
        })));
        let parsed = parse_updates(&body).unwrap();
        assert_eq!(parsed.pts, Some(42));
        assert_eq!(parsed.date, Some(1_700_000_012));
        assert_eq!(parsed.seq, Some(3));
        assert_eq!(parsed.users, vec![sample_user(7)]);
        assert_eq!(parsed.events.len(), 1);
        match &parsed.events[0] {
            UpdateEvent::NewMessage { message } => assert_eq!(message, &sample_message(5, "hello")),
            other => panic!("unexpected event {:?}", other),
        }
    }

    #[test]
    fn short_messages_become_events_without_a_full_message() {
        let body = to_bytes(&types::Updates::UpdateShortMessage(objects::UpdateShortMessage {
            out: false,
            mentioned: false,
            media_unread: false,
            silent: false,
            id: 9,
            user_id: 7,
            message: "hi".to_string(),
            pts: 11,
            pts_count: 1,
            date: 1_700_000_013,
            fwd_from: None,
            via_bot_id: None,
            reply_to: None,
            entities: None,
            ttl_period: None,
        }));
        let parsed = parse_updates(&body).unwrap();
        assert_eq!(parsed.pts, Some(11));
        assert_eq!(
            parsed.events,
            vec![UpdateEvent::ShortMessage {
                id: 9,
                out: false,
                peer: peer_user(7),
                from: Some(peer_user(7)),
                text: "hi".to_string(),
                date: 1_700_000_013,
                pts: 11,
            }]
        );

        let body = to_bytes(&types::Updates::UpdateShortChatMessage(
            objects::UpdateShortChatMessage {
                out: true,
                mentioned: false,
                media_unread: false,
                silent: false,
                id: 10,
                from_id: 7,
                chat_id: -3,
                message: "yo".to_string(),
                pts: 12,
                pts_count: 1,
                date: 1_700_000_014,
                fwd_from: None,
                via_bot_id: None,
                reply_to: None,
                entities: None,
                ttl_period: None,
            },
        ));
        let parsed = parse_updates(&body).unwrap();
        assert_eq!(
            parsed.events,
            vec![UpdateEvent::ShortMessage {
                id: 10,
                out: true,
                peer: peer_chat(-3),
                from: Some(peer_user(7)),
                text: "yo".to_string(),
                date: 1_700_000_014,
                pts: 12,
            }]
        );
    }

    #[test]
    fn deletions_read_marks_and_statuses_are_recognised() {
        let parsed = normalize(update(types::Update::UpdateDeleteChannelMessages(
            objects::UpdateDeleteChannelMessages {
                channel_id: -100,
                messages: vec![1, 2],
                pts: 5,
                pts_count: 2,
            },
        )));
        assert_eq!(
            parsed.events,
            vec![UpdateEvent::DeleteMessages { ids: vec![1, 2], channel_id: Some(-100) }]
        );
        // A channel update does not move the account's pts.
        assert_eq!(parsed.pts, None);

        let parsed = normalize(update(types::Update::UpdateReadChannelInbox(
            objects::UpdateReadChannelInbox {
                folder_id: None,
                channel_id: -100,
                max_id: 77,
                still_unread_count: 3,
                pts: 9,
            },
        )));
        assert_eq!(
            parsed.events,
            vec![UpdateEvent::ReadHistoryInbox {
                peer: peer_channel(-100),
                max_id: 77,
                unread_count: 3
            }]
        );

        let parsed = normalize(update(types::Update::UpdateUserStatus(objects::UpdateUserStatus {
            user_id: 7,
            status: types::UserStatus::UserStatusOnline(objects::UserStatusOnline {
                expires: 1_700_000_100,
            }),
        })));
        assert_eq!(parsed.events, vec![UpdateEvent::UserStatus { user_id: 7, online: true }]);

        let parsed = normalize(update(types::Update::UpdateUserStatus(objects::UpdateUserStatus {
            user_id: 7,
            status: types::UserStatus::UserStatusOffline(objects::UserStatusOffline {
                was_online: 1_700_000_000,
            }),
        })));
        assert_eq!(parsed.events, vec![UpdateEvent::UserStatus { user_id: 7, online: false }]);
    }

    #[test]
    fn unknown_updates_are_kept_as_constructors() {
        let parsed = normalize(update(types::Update::UpdatePtsChanged(objects::UpdatePtsChanged {})));
        assert_eq!(
            parsed.events,
            vec![UpdateEvent::Other { constructor: objects::UpdatePtsChanged {}.constructor_id() }]
        );
        assert!(parse_updates(&[1, 2, 3]).is_err());
    }

    #[test]
    fn too_long_and_sent_messages() {
        let parsed = normalize(types::Updates::UpdatesTooLong(objects::UpdatesTooLong {}));
        assert!(parsed.events.is_empty());

        let parsed = normalize(types::Updates::UpdateShortSentMessage(
            objects::UpdateShortSentMessage {
                out: true,
                id: 3,
                pts: 8,
                pts_count: 1,
                date: 1_700_000_020,
                media: None,
                entities: None,
                ttl_period: None,
            },
        ));
        assert_eq!(
            parsed.events,
            vec![UpdateEvent::MessageSent { id: 3, pts: 8, date: 1_700_000_020 }]
        );
    }
}
