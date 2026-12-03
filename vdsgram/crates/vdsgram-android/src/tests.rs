//! Tests of the Android bridge: the translations of the API objects, the
//! runtime with a fake backend, the worker, and the JNI layer against a
//! fake environment.

// The fake JNI environment is the one place where a test needs `unsafe`.
#![allow(unsafe_code)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use vdsgram_api::{objects, types};
use vdsgram_client::updates::{ParsedUpdates, UpdateEvent};
use vdsgram_client::{ClientError, RpcError};
use vdsgram_ui::{
    Action, AppState, Attachment, AuthStep, Chat, ChatKind, ConnectionState, EntityKind, Event,
    FormattedText, Message, MessageStatus, PeerId, PeerKind, Screen, User,
};

use crate::backend::{Backend, ClientBackend, CodeSent, History, Sent, SignIn};
use crate::config::Config;
use crate::convert::{self, Directory, Translated};
use crate::jni;
use crate::runtime::{describe, Runtime, Shared};
use crate::session::{self, Job, Session};

const NOW: i32 = 1_700_000_000;

// ---------------------------------------------------------------------------
// Objects of the API
// ---------------------------------------------------------------------------

fn peer_user(id: i64) -> types::Peer {
    types::Peer::PeerUser(objects::PeerUser { user_id: id })
}

fn peer_chat(id: i64) -> types::Peer {
    types::Peer::PeerChat(objects::PeerChat { chat_id: id })
}

fn peer_channel(id: i64) -> types::Peer {
    types::Peer::PeerChannel(objects::PeerChannel { channel_id: id })
}

fn tl_user(id: i64, first: &str, last: &str) -> types::User {
    types::User::User(objects::User {
        self_: id == 1,
        contact: false,
        mutual_contact: false,
        deleted: false,
        bot: false,
        bot_chat_history: false,
        bot_nochats: false,
        verified: false,
        restricted: false,
        min: false,
        bot_inline_geo: false,
        support: false,
        scam: false,
        apply_min_photo: false,
        fake: false,
        bot_attach_menu: false,
        premium: false,
        attach_menu_enabled: false,
        bot_can_edit: false,
        close_friend: false,
        stories_hidden: false,
        stories_unavailable: false,
        contact_require_premium: false,
        bot_business: false,
        bot_has_main_app: false,
        bot_forum_view: false,
        bot_forum_can_manage_topics: false,
        bot_can_manage_bots: false,
        bot_guestchat: false,
        bot_guard: false,
        bot_forum_sidebar: false,
        id,
        access_hash: Some(0x1000 + id),
        first_name: Some(first.to_string()),
        last_name: Some(last.to_string()),
        username: None,
        phone: None,
        photo: None,
        status: None,
        bot_info_version: None,
        restriction_reason: None,
        bot_inline_placeholder: None,
        lang_code: None,
        emoji_status: None,
        usernames: None,
        stories_max_id: None,
        color: None,
        profile_color: None,
        bot_active_users: None,
        bot_verification_icon: None,
        send_paid_messages_stars: None,
        linked_community_id: None,
    })
}

fn tl_message(id: i32, peer: types::Peer, from: Option<types::Peer>, text: &str) -> objects::Message {
    objects::Message {
        out: false,
        mentioned: false,
        media_unread: false,
        silent: false,
        post: false,
        from_scheduled: false,
        legacy: false,
        edit_hide: false,
        pinned: false,
        noforwards: false,
        invert_media: false,
        offline: false,
        video_processing_pending: false,
        paid_suggested_post_stars: false,
        paid_suggested_post_ton: false,
        id,
        from_id: from,
        from_boosts_applied: None,
        from_rank: None,
        peer_id: peer,
        saved_peer_id: None,
        fwd_from: None,
        via_bot_id: None,
        via_business_bot_id: None,
        guestchat_via_from: None,
        reply_to: None,
        date: NOW - 60,
        message: text.to_string(),
        media: None,
        reply_markup: None,
        entities: None,
        views: None,
        forwards: None,
        replies: None,
        edit_date: None,
        post_author: None,
        grouped_id: None,
        reactions: None,
        restriction_reason: None,
        ttl_period: None,
        quick_reply_shortcut_id: None,
        effect: None,
        factcheck: None,
        report_delivery_until_date: None,
        paid_message_stars: None,
        suggested_post: None,
        schedule_repeat_period: None,
        summary_from_language: None,
        rich_message: None,
    }
}

fn tl_dialog(peer: types::Peer, top: i32, unread: i32, pinned: bool, mute: Option<i32>) -> types::Dialog {
    types::Dialog::Dialog(objects::Dialog {
        pinned,
        unread_mark: false,
        view_forum_as_messages: false,
        peer,
        top_message: top,
        read_inbox_max_id: top,
        read_outbox_max_id: 0,
        unread_count: unread,
        unread_mentions_count: 0,
        unread_reactions_count: 0,
        unread_poll_votes_count: 0,
        notify_settings: types::PeerNotifySettings::PeerNotifySettings(objects::PeerNotifySettings {
            show_previews: None,
            silent: None,
            mute_until: mute,
            ios_sound: None,
            android_sound: None,
            other_sound: None,
            stories_muted: None,
            stories_hide_sender: None,
            stories_ios_sound: None,
            stories_android_sound: None,
            stories_other_sound: None,
        }),
        pts: None,
        draft: None,
        folder_id: None,
        ttl_period: None,
    })
}

fn tl_chat(id: i64, title: &str) -> types::Chat {
    types::Chat::Chat(objects::Chat {
        creator: false,
        left: false,
        deactivated: false,
        call_active: false,
        call_not_empty: false,
        noforwards: false,
        id,
        title: title.to_string(),
        photo: types::ChatPhoto::ChatPhotoEmpty(objects::ChatPhotoEmpty {}),
        participants_count: 12,
        date: NOW - 100_000,
        version: 1,
        migrated_to: None,
        admin_rights: None,
        default_banned_rights: None,
    })
}

fn tl_channel(id: i64, title: &str, broadcast: bool) -> types::Chat {
    types::Chat::Channel(objects::Channel {
        creator: false,
        left: false,
        broadcast,
        verified: false,
        megagroup: !broadcast,
        restricted: false,
        signatures: false,
        min: false,
        scam: false,
        has_link: false,
        has_geo: false,
        slowmode_enabled: false,
        call_active: false,
        call_not_empty: false,
        fake: false,
        gigagroup: false,
        noforwards: false,
        join_to_send: false,
        join_request: false,
        forum: false,
        stories_hidden: false,
        stories_hidden_min: false,
        stories_unavailable: false,
        signature_profiles: false,
        autotranslation: false,
        broadcast_messages_allowed: false,
        monoforum: false,
        forum_tabs: false,
        in_news: false,
        forum_sidebar: false,
        id,
        access_hash: Some(0x2000 + id),
        title: title.to_string(),
        username: None,
        photo: types::ChatPhoto::ChatPhotoEmpty(objects::ChatPhotoEmpty {}),
        date: NOW - 200_000,
        restriction_reason: None,
        admin_rights: None,
        banned_rights: None,
        default_banned_rights: None,
        participants_count: Some(4821),
        usernames: None,
        stories_max_id: None,
        color: None,
        profile_color: None,
        emoji_status: None,
        level: None,
        subscription_until_date: None,
        bot_verification_icon: None,
        send_paid_messages_stars: None,
        linked_monoforum_id: None,
        linked_community_id: None,
        pinned_msg_id: None,
    })
}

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

fn ui_message(id: i32, peer: PeerId, text: &str, out: bool) -> Message {
    Message {
        id,
        local_id: 0,
        peer,
        from_id: Some(7),
        from_name: Some("Ada Lovelace".to_string()),
        text: FormattedText::plain(text),
        date: NOW - 30,
        edit_date: None,
        out,
        status: if out { MessageStatus::Sent } else { MessageStatus::Read },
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
    /// What the next `connect` answers with.
    connect_error: Option<ClientError>,
    /// What the next `poll` answers with.
    poll_error: Option<ClientError>,
    chats: Vec<Chat>,
    messages: Vec<Message>,
    more: bool,
    sent: Sent,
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
            connect_error: None,
            poll_error: None,
            chats: Vec::new(),
            messages: Vec::new(),
            more: false,
            sent: Sent { id: 1, date: NOW },
            sign_up_required: false,
        }
    }
}

impl Backend for Fake {
    fn is_connected(&self) -> bool {
        self.connected
    }

    fn connect(&mut self) -> Result<(), ClientError> {
        self.calls.push("connect".to_string());
        match self.connect_error.take() {
            Some(error) => Err(error),
            None => {
                self.connected = true;
                Ok(())
            }
        }
    }

    fn disconnect(&mut self) {
        self.connected = false;
    }

    fn forget(&mut self) {
        self.calls.push("forget".to_string());
        self.connected = false;
    }

    fn poll(&mut self, _timeout: Duration) -> Result<Vec<ParsedUpdates>, ClientError> {
        if let Some(error) = self.poll_error.take() {
            return Err(error);
        }
        Ok(self.updates.drain(..).collect())
    }

    fn random_id(&mut self) -> i64 {
        0x1234
    }

    fn send_code(&mut self, phone: &str) -> Result<CodeSent, ClientError> {
        self.calls.push(format!("send_code {}", phone));
        match self.error.take() {
            Some(error) => Err(error),
            None => Ok(CodeSent::Sent { phone_code_hash: "hash".to_string() }),
        }
    }

    fn sign_in(&mut self, phone: &str, hash: &str, code: &str) -> Result<SignIn, ClientError> {
        self.calls.push(format!("sign_in {} {} {}", phone, hash, code));
        match self.error.take() {
            Some(error) => Err(error),
            None if self.sign_up_required => Ok(SignIn::SignUpRequired),
            None => Ok(SignIn::Authorized(ui_user())),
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
        match self.error.take() {
            Some(error) => Err(error),
            None => Ok(ui_user()),
        }
    }

    fn log_out(&mut self) -> Result<(), ClientError> {
        self.calls.push("log_out".to_string());
        Ok(())
    }

    fn dialogs(&mut self, limit: i32) -> Result<Vec<Chat>, ClientError> {
        self.calls.push(format!("dialogs {}", limit));
        match self.error.take() {
            Some(error) => Err(error),
            None => Ok(self.chats.clone()),
        }
    }

    fn history(&mut self, peer: PeerId, limit: i32, offset_id: i32) -> Result<History, ClientError> {
        self.calls.push(format!("history {} {} {}", peer, limit, offset_id));
        match self.error.take() {
            Some(error) => Err(error),
            None => Ok(History { messages: self.messages.clone(), more: self.more }),
        }
    }

    fn send_message(&mut self, peer: PeerId, text: &str, random_id: i64) -> Result<Sent, ClientError> {
        self.calls.push(format!("send {} {} {}", peer, text, random_id));
        match self.error.take() {
            Some(error) => Err(error),
            None => Ok(self.sent),
        }
    }

    fn read_history(&mut self, peer: PeerId, max_id: i32) -> Result<(), ClientError> {
        self.calls.push(format!("read {} {}", peer, max_id));
        match self.error.take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn delete_messages(&mut self, peer: PeerId, ids: &[i32]) -> Result<(), ClientError> {
        self.calls.push(format!("delete {} {:?}", peer, ids));
        match self.error.take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    fn directory(&self) -> &Directory {
        &self.directory
    }
}

fn runtime(fake: Fake) -> Runtime<Fake> {
    Runtime::with_clock(fake, AppState::new(), Box::new(|| NOW))
}

/// A runtime that is signed in and has one chat.
fn signed_in(fake: Fake) -> Runtime<Fake> {
    let runtime = runtime(fake);
    let shared = runtime.shared();
    shared.apply(Event::SignedIn { user: ui_user() });
    shared.apply(Event::Dialogs { chats: vec![ui_chat(PeerId::user(7), "Ada Lovelace")] });
    runtime
}

// ---------------------------------------------------------------------------
// Translations
// ---------------------------------------------------------------------------

#[test]
fn peers_round_trip() {
    for peer in [PeerId::user(7), PeerId::chat(-100), PeerId::channel(1 << 40)] {
        assert_eq!(convert::peer_from_tl(&convert::peer_to_tl(peer)), peer);
    }
    assert_eq!(convert::peer_from_tl(&peer_user(7)), PeerId::user(7));
    assert_eq!(convert::peer_from_tl(&peer_chat(7)), PeerId::chat(7));
    assert_eq!(convert::peer_from_tl(&peer_channel(7)), PeerId::channel(7));
}

#[test]
fn users_and_chats_are_translated() {
    let mut user = tl_user(7, "Ada", "Lovelace");
    if let types::User::User(user) = &mut user {
        user.status = Some(types::UserStatus::UserStatusOnline(objects::UserStatusOnline {
            expires: NOW + 300,
        }));
        user.username = Some("ada".to_string());
    }
    let user = convert::user_from_tl(&user).unwrap();
    assert_eq!(user.display_name(), "Ada Lovelace");
    assert_eq!(user.online, Some(true));
    assert_eq!(user.username.as_deref(), Some("ada"));

    let mut user = tl_user(8, "Grace", "Hopper");
    if let types::User::User(user) = &mut user {
        user.status = Some(types::UserStatus::UserStatusLastWeek(objects::UserStatusLastWeek {
            by_me: false,
        }));
        user.bot = true;
    }
    let user = convert::user_from_tl(&user).unwrap();
    assert_eq!(user.online, Some(false));
    assert!(user.bot);
    assert_eq!(convert::private_chat(&user).kind, ChatKind::Bot);

    let deleted = convert::user_from_tl(&types::User::UserEmpty(objects::UserEmpty { id: 9 })).unwrap();
    assert_eq!(deleted.display_name(), "Deleted account");

    let group = convert::chat_from_tl(&tl_chat(100, "VDSgram team")).unwrap();
    assert_eq!(group.peer, PeerId::chat(100));
    assert_eq!(group.kind, ChatKind::Group);
    assert_eq!(group.members, Some(12));

    let channel = convert::chat_from_tl(&tl_channel(200, "Rust News", true)).unwrap();
    assert_eq!(channel.peer, PeerId::channel(200));
    assert_eq!(channel.kind, ChatKind::Channel);
    assert_eq!(channel.members, Some(4821));

    let megagroup = convert::chat_from_tl(&tl_channel(201, "Rust Chat", false)).unwrap();
    assert_eq!(megagroup.kind, ChatKind::Group);

    let forbidden = convert::chat_from_tl(&types::Chat::ChatForbidden(objects::ChatForbidden {
        id: 101,
        title: "Old group".to_string(),
    }))
    .unwrap();
    assert_eq!(forbidden.title, "Old group");

    assert!(convert::chat_from_tl(&types::Chat::ChatEmpty(objects::ChatEmpty { id: 0 })).is_none());
}

#[test]
fn the_directory_remembers_names_and_hashes() {
    let mut directory = Directory::default();
    directory.add_users(&[tl_user(1, "VDSgram", "User"), tl_user(7, "Ada", "Lovelace")]);
    directory.add_chats(&[tl_channel(200, "Rust News", true)]);
    assert_eq!(directory.self_id(), Some(1));
    assert_eq!(directory.access_hash(PeerId::user(7)), Some(0x1007));
    assert_eq!(directory.access_hash(PeerId::channel(200)), Some(0x2000 + 200));
    assert_eq!(directory.access_hash(PeerId::chat(100)), None);
    assert_eq!(directory.name_of(PeerId::user(7)).as_deref(), Some("Ada Lovelace"));
    assert_eq!(directory.name_of(PeerId::channel(200)).as_deref(), Some("Rust News"));
    assert_eq!(directory.name_of(PeerId::user(99)), None);
    assert_eq!(directory.chat_for(PeerId::user(7)).unwrap().title, "Ada Lovelace");
    assert_eq!(directory.chat_for(PeerId::channel(200)).unwrap().kind, ChatKind::Channel);
    assert_eq!(directory.chat_for(PeerId::user(99)), None);
}

#[test]
fn entities_keep_their_utf16_offsets() {
    let text = "😀 bold";
    let entities = vec![
        types::MessageEntity::MessageEntityBold(objects::MessageEntityBold { offset: 3, length: 4 }),
        types::MessageEntity::MessageEntityTextUrl(objects::MessageEntityTextUrl {
            offset: 3,
            length: 4,
            url: "https://example.com".to_string(),
        }),
        types::MessageEntity::MessageEntityUrl(objects::MessageEntityUrl { offset: 0, length: 2 }),
        types::MessageEntity::MessageEntityPre(objects::MessageEntityPre {
            offset: 3,
            length: 4,
            language: "rust".to_string(),
        }),
        types::MessageEntity::MessageEntityMentionName(objects::MessageEntityMentionName {
            offset: 3,
            length: 4,
            user_id: 7,
        }),
        // Nothing in the interface knows what to do with these.
        types::MessageEntity::MessageEntityBotCommand(objects::MessageEntityBotCommand {
            offset: 0,
            length: 2,
        }),
        types::MessageEntity::MessageEntityBold(objects::MessageEntityBold {
            offset: -1,
            length: 4,
        }),
        types::MessageEntity::MessageEntityBold(objects::MessageEntityBold { offset: 0, length: 0 }),
    ];
    let converted = convert::entities_from_tl(&entities, text);
    assert_eq!(converted.len(), 5);
    assert_eq!(converted[0].kind, EntityKind::Bold);
    assert_eq!((converted[0].offset, converted[0].length), (3, 4));
    assert_eq!(converted[1].url.as_deref(), Some("https://example.com"));
    assert_eq!(converted[2].kind, EntityKind::TextUrl);
    assert_eq!(converted[2].url.as_deref(), Some("😀"));
    assert_eq!(converted[3].language.as_deref(), Some("rust"));
    assert_eq!(converted[4].kind, EntityKind::Mention);

    let formatted = FormattedText { text: text.to_string(), entities: converted };
    let spans = formatted.spans();
    let bold = spans.iter().find(|span| span.text == "bold").unwrap();
    assert!(bold.style.bold && bold.style.code && bold.style.pre && bold.style.mention);
    assert_eq!(bold.style.link.as_deref(), Some("https://example.com"));
}

fn tl_document(mime: &str, size: i64, attributes: Vec<types::DocumentAttribute>) -> types::MessageMedia {
    types::MessageMedia::MessageMediaDocument(objects::MessageMediaDocument {
        nopremium: false,
        spoiler: false,
        video: false,
        round: false,
        voice: false,
        document: Some(types::Document::Document(objects::Document {
            id: 5,
            access_hash: 0,
            file_reference: Vec::new(),
            date: NOW,
            mime_type: mime.to_string(),
            size,
            thumbs: None,
            video_thumbs: None,
            dc_id: 2,
            attributes,
        })),
        alt_documents: None,
        video_cover: None,
        video_timestamp: None,
        ttl_seconds: None,
    })
}

#[test]
fn attachments_are_recognised() {
    let photo = types::MessageMedia::MessageMediaPhoto(objects::MessageMediaPhoto {
        spoiler: false,
        live_photo: false,
        photo: Some(types::Photo::Photo(objects::Photo {
            has_stickers: false,
            id: 1,
            access_hash: 0,
            file_reference: Vec::new(),
            date: NOW,
            sizes: vec![
                types::PhotoSize::PhotoSize(objects::PhotoSize {
                    r#type: "s".to_string(),
                    w: 100,
                    h: 100,
                    size: 1000,
                }),
                types::PhotoSize::PhotoSize(objects::PhotoSize {
                    r#type: "x".to_string(),
                    w: 800,
                    h: 600,
                    size: 90_000,
                }),
                types::PhotoSize::PhotoStrippedSize(objects::PhotoStrippedSize {
                    r#type: "i".to_string(),
                    bytes: vec![1, 2, 3],
                }),
            ],
            video_sizes: None,
            dc_id: 2,
        })),
        ttl_seconds: None,
        video: None,
    });
    assert_eq!(
        convert::attachment_from_tl(&photo),
        Some(Attachment::Photo { width: 800, height: 600, caption: None })
    );

    let video = tl_document(
        "video/mp4",
        1000,
        vec![types::DocumentAttribute::DocumentAttributeVideo(objects::DocumentAttributeVideo {
            round_message: false,
            supports_streaming: true,
            nosound: false,
            duration: 12.0,
            w: 640,
            h: 480,
            preload_prefix_size: None,
            video_start_ts: None,
            video_codec: None,
        })],
    );
    assert_eq!(
        convert::attachment_from_tl(&video),
        Some(Attachment::Video { duration: 12, width: 640, height: 480 })
    );

    let voice = tl_document(
        "audio/ogg",
        500,
        vec![types::DocumentAttribute::DocumentAttributeAudio(objects::DocumentAttributeAudio {
            voice: true,
            duration: 5,
            title: None,
            performer: None,
            waveform: None,
        })],
    );
    assert_eq!(convert::attachment_from_tl(&voice), Some(Attachment::Voice { duration: 5 }));

    let sticker = tl_document(
        "image/webp",
        300,
        vec![types::DocumentAttribute::DocumentAttributeSticker(objects::DocumentAttributeSticker {
            mask: false,
            alt: "👍".to_string(),
            stickerset: types::InputStickerSet::InputStickerSetEmpty(objects::InputStickerSetEmpty {}),
            mask_coords: None,
        })],
    );
    assert_eq!(
        convert::attachment_from_tl(&sticker),
        Some(Attachment::Sticker { emoji: "👍".to_string() })
    );

    let file = tl_document(
        "application/pdf",
        2048,
        vec![types::DocumentAttribute::DocumentAttributeFilename(objects::DocumentAttributeFilename {
            file_name: "report.pdf".to_string(),
        })],
    );
    assert_eq!(
        convert::attachment_from_tl(&file),
        Some(Attachment::File { name: "report.pdf".to_string(), size: 2048 })
    );

    // Without a name the type of the file speaks for it.
    let unnamed = tl_document("application/zip", 10, Vec::new());
    assert_eq!(
        convert::attachment_from_tl(&unnamed),
        Some(Attachment::File { name: "application/zip".to_string(), size: 10 })
    );

    let contact = types::MessageMedia::MessageMediaContact(objects::MessageMediaContact {
        phone_number: "+12345678900".to_string(),
        first_name: "Ada".to_string(),
        last_name: "Lovelace".to_string(),
        vcard: String::new(),
        user_id: 7,
    });
    assert_eq!(
        convert::attachment_from_tl(&contact),
        Some(Attachment::Contact {
            name: "Ada Lovelace".to_string(),
            phone: "+12345678900".to_string()
        })
    );

    let geo = types::MessageMedia::MessageMediaGeo(objects::MessageMediaGeo {
        geo: types::GeoPoint::GeoPoint(objects::GeoPoint {
            long: 18.6466,
            lat: 54.3520,
            access_hash: 0,
            accuracy_radius: None,
        }),
    });
    assert_eq!(
        convert::attachment_from_tl(&geo),
        Some(Attachment::Location { latitude: 54.3520, longitude: 18.6466 })
    );

    let poll = types::MessageMedia::MessageMediaPoll(Box::new(objects::MessageMediaPoll {
        poll: types::Poll::Poll(objects::Poll {
            id: 1,
            closed: false,
            public_voters: false,
            multiple_choice: false,
            quiz: false,
            open_answers: false,
            revoting_disabled: false,
            shuffle_answers: false,
            hide_results_until_close: false,
            creator: false,
            subscribers_only: false,
            question: types::TextWithEntities::TextWithEntities(objects::TextWithEntities {
                text: "Tea?".to_string(),
                entities: Vec::new(),
            }),
            answers: Vec::new(),
            close_period: None,
            close_date: None,
            countries_iso2: None,
            hash: 0,
        }),
        results: types::PollResults::PollResults(Box::new(objects::PollResults {
            min: false,
            has_unread_votes: false,
            can_view_stats: false,
            results: None,
            total_voters: None,
            recent_voters: None,
            solution: None,
            solution_entities: None,
            solution_media: None,
        })),
        attached_media: None,
    }));
    assert_eq!(
        convert::attachment_from_tl(&poll),
        Some(Attachment::Poll { question: "Tea?".to_string() })
    );

    let dice = types::MessageMedia::MessageMediaDice(objects::MessageMediaDice {
        value: 4,
        emoticon: "🎲".to_string(),
        game_outcome: None,
    });
    assert_eq!(
        convert::attachment_from_tl(&dice),
        Some(Attachment::Unsupported { name: "Dice 🎲".to_string() })
    );

    // A web page preview is not an attachment: the link is in the text.
    let page = types::MessageMedia::MessageMediaWebPage(objects::MessageMediaWebPage {
        force_large_media: false,
        force_small_media: false,
        manual: false,
        safe: false,
        webpage: types::WebPage::WebPageEmpty(objects::WebPageEmpty { id: 0, url: None }),
    });
    assert_eq!(convert::attachment_from_tl(&page), None);
    assert_eq!(
        convert::attachment_from_tl(&types::MessageMedia::MessageMediaEmpty(
            objects::MessageMediaEmpty {}
        )),
        None
    );
}

#[test]
fn messages_are_translated() {
    let mut directory = Directory::default();
    directory.add_users(&[tl_user(1, "VDSgram", "User"), tl_user(7, "Ada", "Lovelace")]);

    let mut message = tl_message(5, peer_user(7), Some(peer_user(7)), "hello");
    message.out = true;
    message.edit_date = Some(NOW - 10);
    message.entities = Some(vec![types::MessageEntity::MessageEntityItalic(
        objects::MessageEntityItalic { offset: 0, length: 5 },
    )]);
    message.reply_to = Some(types::MessageReplyHeader::MessageReplyHeader(
        objects::MessageReplyHeader {
            reply_to_scheduled: false,
            forum_topic: false,
            quote: false,
            reply_to_ephemeral: false,
            reply_to_msg_id: Some(4),
            reply_to_peer_id: None,
            reply_from: None,
            reply_media: None,
            reply_to_top_id: None,
            quote_text: None,
            quote_entities: None,
            quote_offset: None,
            todo_item_id: None,
            poll_option: None,
            quote_rich: None,
        },
    ));
    message.fwd_from = Some(types::MessageFwdHeader::MessageFwdHeader(objects::MessageFwdHeader {
        imported: false,
        saved_out: false,
        from_id: Some(peer_user(1)),
        from_name: None,
        date: NOW - 500,
        channel_post: None,
        post_author: None,
        saved_from_peer: None,
        saved_from_msg_id: None,
        saved_from_id: None,
        saved_from_name: None,
        saved_date: None,
        psa_type: None,
    }));
    let message = convert::message_from_tl(&message.into(), &directory).unwrap();
    assert_eq!(message.id, 5);
    assert_eq!(message.peer, PeerId::user(7));
    assert_eq!(message.from_id, Some(7));
    assert_eq!(message.from_name.as_deref(), Some("Ada Lovelace"));
    assert!(message.out);
    assert_eq!(message.status, MessageStatus::Sent);
    assert_eq!(message.edit_date, Some(NOW - 10));
    assert_eq!(message.reply_to, Some(4));
    assert_eq!(message.forward_from.as_deref(), Some("VDSgram User"));
    assert_eq!(message.text.entities[0].kind, EntityKind::Italic);

    // A channel post has no author but may name one.
    let mut post = tl_message(6, peer_channel(200), None, "news");
    post.post = true;
    post.post_author = Some("Editor".to_string());
    let post = convert::message_from_tl(&post.into(), &directory).unwrap();
    assert_eq!(post.from_id, None);
    assert_eq!(post.from_name.as_deref(), Some("Editor"));
    assert_eq!(post.status, MessageStatus::Read);

    let service = types::Message::MessageService(objects::MessageService {
        out: false,
        mentioned: false,
        media_unread: false,
        reactions_are_possible: false,
        silent: false,
        post: false,
        legacy: false,
        id: 7,
        from_id: Some(peer_user(7)),
        peer_id: peer_chat(100),
        saved_peer_id: None,
        reply_to: None,
        date: NOW - 20,
        action: types::MessageAction::MessageActionChatEditTitle(objects::MessageActionChatEditTitle {
            title: "VDSgram team".to_string(),
        }),
        reactions: None,
        ttl_period: None,
    });
    let service = convert::message_from_tl(&service, &directory).unwrap();
    assert_eq!(service.text.text, "Renamed the group to «VDSgram team»");
    assert_eq!(service.from_name.as_deref(), Some("Ada Lovelace"));

    let left = types::Message::MessageService(objects::MessageService {
        out: false,
        mentioned: false,
        media_unread: false,
        reactions_are_possible: false,
        silent: false,
        post: false,
        legacy: false,
        id: 8,
        from_id: Some(peer_user(7)),
        peer_id: peer_chat(100),
        saved_peer_id: None,
        reply_to: None,
        date: NOW - 20,
        action: types::MessageAction::MessageActionChatDeleteUser(objects::MessageActionChatDeleteUser {
            user_id: 7,
        }),
        reactions: None,
        ttl_period: None,
    });
    let left = convert::message_from_tl(&left, &directory).unwrap();
    assert_eq!(left.text.text, "Ada Lovelace left the group");

    let unknown = types::Message::MessageService(objects::MessageService {
        out: false,
        mentioned: false,
        media_unread: false,
        reactions_are_possible: false,
        silent: false,
        post: false,
        legacy: false,
        id: 9,
        from_id: None,
        peer_id: peer_chat(100),
        saved_peer_id: None,
        reply_to: None,
        date: NOW - 20,
        action: types::MessageAction::MessageActionEmpty(objects::MessageActionEmpty {}),
        reactions: None,
        ttl_period: None,
    });
    assert_eq!(
        convert::message_from_tl(&unknown, &directory).unwrap().text.text,
        "Service message"
    );

    let empty = types::Message::MessageEmpty(objects::MessageEmpty { id: 0, peer_id: None });
    assert!(convert::message_from_tl(&empty, &directory).is_none());
}

#[test]
fn dialogs_become_the_chat_list() {
    let mut directory = Directory::default();
    let mut top = tl_message(11, peer_user(7), Some(peer_user(7)), "The analytical engine weaves");
    top.media = Some(types::MessageMedia::MessageMediaPhoto(objects::MessageMediaPhoto {
        spoiler: false,
        live_photo: false,
        photo: None,
        ttl_seconds: None,
        video: None,
    }));
    let dialogs = types::messages::Dialogs::Dialogs(objects::messages::Dialogs {
        topics: None,
        dialogs: vec![
            tl_dialog(peer_user(7), 11, 2, true, None),
            tl_dialog(peer_channel(200), 21, 5, false, Some(i32::MAX)),
            // A dialog of a user we know nothing about is left out.
            tl_dialog(peer_user(99), 1, 0, false, None),
            // Communities are not shown yet.
            types::Dialog::DialogCommunity(objects::DialogCommunity {
                pinned: false,
                community_id: 300,
                notify_settings: types::PeerNotifySettings::PeerNotifySettings(
                    objects::PeerNotifySettings {
                        show_previews: None,
                        silent: None,
                        mute_until: None,
                        ios_sound: None,
                        android_sound: None,
                        other_sound: None,
                        stories_muted: None,
                        stories_hide_sender: None,
                        stories_ios_sound: None,
                        stories_android_sound: None,
                        stories_other_sound: None,
                    },
                ),
            }),
        ],
        messages: vec![
            top.into(),
            tl_message(21, peer_channel(200), None, "Rust 1.99 is out").into(),
        ],
        chats: vec![tl_channel(200, "Rust News", true)],
        users: vec![tl_user(1, "VDSgram", "User"), tl_user(7, "Ada", "Lovelace")],
    });
    let chats = convert::dialogs_from_tl(&dialogs, &mut directory);
    assert_eq!(chats.len(), 2);

    let ada = &chats[0];
    assert_eq!(ada.peer, PeerId::user(7));
    assert_eq!(ada.title, "Ada Lovelace");
    assert_eq!(ada.kind, ChatKind::Private);
    assert_eq!(ada.unread, 2);
    assert!(ada.pinned && !ada.muted);
    let preview = ada.last_message.as_ref().unwrap();
    assert_eq!(preview.text, "Photo");
    assert_eq!(preview.date, NOW - 60);

    let news = &chats[1];
    assert_eq!(news.peer, PeerId::channel(200));
    assert_eq!(news.kind, ChatKind::Channel);
    assert_eq!(news.unread, 5);
    assert!(news.muted);
    assert_eq!(news.last_message.as_ref().unwrap().text, "Rust 1.99 is out");

    // Nothing changed since the last answer.
    let same = types::messages::Dialogs::DialogsNotModified(objects::messages::DialogsNotModified {
        count: 2,
    });
    assert!(convert::dialogs_from_tl(&same, &mut directory).is_empty());
}

#[test]
fn history_pages_know_whether_more_exists() {
    let mut directory = Directory::default();
    let peer = PeerId::user(7);
    let message: types::Message = tl_message(1, peer_user(7), Some(peer_user(7)), "one").into();
    let other: types::Message = tl_message(2, peer_user(8), Some(peer_user(8)), "elsewhere").into();

    let page = types::messages::Messages::Messages(objects::messages::Messages {
        messages: vec![message.clone(), other.clone()],
        topics: Vec::new(),
        chats: Vec::new(),
        users: vec![tl_user(7, "Ada", "Lovelace")],
    });
    let (messages, more) = convert::history_from_tl(&page, peer, &mut directory);
    assert_eq!(messages.len(), 1);
    assert!(!more);

    let slice = types::messages::Messages::MessagesSlice(objects::messages::MessagesSlice {
        inexact: false,
        count: 120,
        next_rate: None,
        offset_id_offset: None,
        search_flood: None,
        messages: vec![message.clone()],
        topics: Vec::new(),
        chats: Vec::new(),
        users: Vec::new(),
    });
    let (messages, more) = convert::history_from_tl(&slice, peer, &mut directory);
    assert_eq!(messages.len(), 1);
    assert!(more);

    let channel = types::messages::Messages::ChannelMessages(objects::messages::ChannelMessages {
        inexact: false,
        pts: 5,
        count: 1,
        offset_id_offset: None,
        messages: vec![tl_message(21, peer_channel(200), None, "news").into()],
        topics: Vec::new(),
        chats: vec![tl_channel(200, "Rust News", true)],
        users: Vec::new(),
    });
    let (messages, more) = convert::history_from_tl(&channel, PeerId::channel(200), &mut directory);
    assert_eq!(messages.len(), 1);
    assert!(!more);
    assert_eq!(directory.name_of(PeerId::channel(200)).as_deref(), Some("Rust News"));

    let same = types::messages::Messages::MessagesNotModified(objects::messages::MessagesNotModified {
        count: 1,
    });
    assert_eq!(convert::history_from_tl(&same, peer, &mut directory), (Vec::new(), false));
}

#[test]
fn updates_are_translated() {
    let mut directory = Directory::default();
    directory.add_users(&[tl_user(7, "Ada", "Lovelace")]);

    let new = UpdateEvent::NewMessage { message: tl_message(1, peer_user(7), Some(peer_user(7)), "hi").into() };
    match convert::translate_update(&new, &directory) {
        Some(Translated::Event(Event::NewMessage { message, chat })) => {
            assert_eq!(message.text.text, "hi");
            assert!(chat.is_none());
        }
        other => panic!("unexpected {:?}", other),
    }

    let short = UpdateEvent::ShortMessage {
        id: 2,
        out: false,
        peer: peer_user(7),
        from: Some(peer_user(7)),
        text: "short".to_string(),
        date: NOW,
        pts: 3,
    };
    match convert::translate_update(&short, &directory) {
        Some(Translated::Event(Event::NewMessage { message, .. })) => {
            assert_eq!(message.id, 2);
            assert_eq!(message.from_name.as_deref(), Some("Ada Lovelace"));
            assert_eq!(message.status, MessageStatus::Read);
        }
        other => panic!("unexpected {:?}", other),
    }

    let edit = UpdateEvent::EditMessage { message: tl_message(1, peer_user(7), None, "edited").into() };
    assert!(matches!(
        convert::translate_update(&edit, &directory),
        Some(Translated::Event(Event::MessageEdited { .. }))
    ));

    let deleted = UpdateEvent::DeleteMessages { ids: vec![1, 2], channel_id: Some(200) };
    assert_eq!(
        convert::translate_update(&deleted, &directory),
        Some(Translated::Deleted { peer: Some(PeerId::channel(200)), ids: vec![1, 2] })
    );
    let deleted = UpdateEvent::DeleteMessages { ids: vec![3], channel_id: None };
    assert_eq!(
        convert::translate_update(&deleted, &directory),
        Some(Translated::Deleted { peer: None, ids: vec![3] })
    );

    let outbox = UpdateEvent::ReadHistoryOutbox { peer: peer_user(7), max_id: 9 };
    assert_eq!(
        convert::translate_update(&outbox, &directory),
        Some(Translated::Event(Event::ReadHistory {
            peer: PeerId::user(7),
            max_id: 9,
            outbox: true,
            unread: None
        }))
    );
    let inbox = UpdateEvent::ReadHistoryInbox { peer: peer_user(7), max_id: 9, unread_count: 4 };
    assert_eq!(
        convert::translate_update(&inbox, &directory),
        Some(Translated::Event(Event::ReadHistory {
            peer: PeerId::user(7),
            max_id: 9,
            outbox: false,
            unread: Some(4)
        }))
    );

    let status = UpdateEvent::UserStatus { user_id: 7, online: true };
    assert_eq!(
        convert::translate_update(&status, &directory),
        Some(Translated::Event(Event::UserStatus { user_id: 7, online: true }))
    );

    let typing = UpdateEvent::Typing { peer: peer_chat(100), user_id: 7 };
    assert_eq!(
        convert::translate_update(&typing, &directory),
        Some(Translated::Event(Event::Typing {
            peer: PeerId::chat(100),
            user_id: 7,
            name: Some("Ada Lovelace".to_string())
        }))
    );

    let sent = UpdateEvent::MessageSent { id: 1, pts: 2, date: NOW };
    assert_eq!(convert::translate_update(&sent, &directory), None);
    let other = UpdateEvent::Other { constructor: 0x1234 };
    assert_eq!(convert::translate_update(&other, &directory), None);
}

// ---------------------------------------------------------------------------
// The configuration
// ---------------------------------------------------------------------------

#[test]
fn the_configuration_is_read_from_json() {
    let text = r#"{
        "api_id": 12345, "api_hash": "0123456789abcdef",
        "test_mode": true, "dc_id": 4, "data_dir": "/data/vdsgram",
        "device_model": "Pixel 8", "system_version": "Android 15",
        "app_version": "2.0", "lang_code": "ru", "dark": true, "timeout_ms": 5000
    }"#;
    let config = Config::from_json(text).unwrap();
    assert_eq!(config.api_id, 12345);
    assert_eq!(config.api_hash, "0123456789abcdef");
    assert!(config.test_mode && config.dark);
    assert_eq!(config.dc_id, 4);
    assert_eq!(config.data_dir.as_deref(), Some(std::path::Path::new("/data/vdsgram")));
    assert_eq!(config.device_model, "Pixel 8");
    assert_eq!(config.system_version, "Android 15");
    assert_eq!(config.app_version, "2.0");
    assert_eq!(config.lang_code, "ru");
    assert_eq!(config.timeout_ms, 5000);
    assert_eq!(Config::from_json(&config.to_json()).unwrap(), config);

    let minimal = Config::from_json(r#"{"api_id": 1, "api_hash": "x"}"#).unwrap();
    assert_eq!(minimal, Config { api_id: 1, api_hash: "x".to_string(), ..Config::default() });

    let clamped =
        Config::from_json(r#"{"api_id": 1, "api_hash": "x", "timeout_ms": 1, "dc_id": -5}"#).unwrap();
    assert_eq!(clamped.timeout_ms, 1_000);
    assert_eq!(clamped.dc_id, 0);

    for bad in [
        "",
        "not json",
        "{}",
        r#"{"api_id": 1}"#,
        r#"{"api_id": 0, "api_hash": "x"}"#,
        r#"{"api_id": -1, "api_hash": "x"}"#,
        r#"{"api_id": 4294967296, "api_hash": "x"}"#,
        r#"{"api_id": "1", "api_hash": "x"}"#,
        r#"{"api_id": 1, "api_hash": ""}"#,
    ] {
        assert!(Config::from_json(bad).is_err(), "{:?} should be refused", bad);
    }
}

// ---------------------------------------------------------------------------
// The runtime
// ---------------------------------------------------------------------------

#[test]
fn signing_in_loads_the_chat_list() {
    let fake = Fake { chats: vec![ui_chat(PeerId::user(7), "Ada Lovelace")], ..Fake::default() };
    let mut runtime = runtime(fake);
    let shared = runtime.shared();

    runtime.dispatch(Action::InputChanged {
        id: "phone".to_string(),
        value: "+1 234 567 89 00".to_string(),
    });
    runtime.dispatch(Action::SubmitPhone);
    assert_eq!(runtime.backend().calls, vec!["connect", "send_code +12345678900"]);
    assert_eq!(
        shared.with_state(|state| state.auth.clone()),
        AuthStep::Code { phone_code_hash: "hash".to_string() }
    );
    assert_eq!(shared.with_state(|state| state.connection), ConnectionState::Ready);
    assert!(!shared.with_state(|state| state.busy));

    runtime.dispatch(Action::InputChanged { id: "code".to_string(), value: "12345".to_string() });
    runtime.dispatch(Action::SubmitCode);
    assert_eq!(
        runtime.backend().calls[2..],
        ["sign_in +12345678900 hash 12345", "dialogs 40"]
    );
    assert_eq!(shared.with_state(|state| state.screen.clone()), Screen::ChatList);
    assert_eq!(shared.with_state(|state| state.user.clone()), Some(ui_user()));
    assert_eq!(shared.with_state(|state| state.chats.len()), 1);
}

#[test]
fn a_new_account_is_created_after_the_code() {
    let fake = Fake { sign_up_required: true, ..Fake::default() };
    let mut runtime = runtime(fake);
    let shared = runtime.shared();

    runtime.dispatch(Action::InputChanged { id: "phone".to_string(), value: "+12345678900".to_string() });
    runtime.dispatch(Action::SubmitPhone);
    runtime.dispatch(Action::InputChanged { id: "code".to_string(), value: "12345".to_string() });
    runtime.dispatch(Action::SubmitCode);
    assert_eq!(
        shared.with_state(|state| state.auth.clone()),
        AuthStep::SignUp { phone_code_hash: "hash".to_string() }
    );

    runtime.dispatch(Action::InputChanged { id: "first_name".to_string(), value: "Ada".to_string() });
    runtime.dispatch(Action::InputChanged { id: "last_name".to_string(), value: "Lovelace".to_string() });
    runtime.dispatch(Action::SubmitName);
    assert!(runtime.backend().calls.iter().any(|call| call == "sign_up +12345678900 hash Ada Lovelace"));
    assert_eq!(shared.with_state(|state| state.screen.clone()), Screen::ChatList);
}

#[test]
fn opening_a_chat_loads_and_reads_the_history() {
    let peer = PeerId::user(7);
    let fake = Fake {
        messages: vec![ui_message(1, peer, "one", false), ui_message(2, peer, "two", false)],
        more: true,
        ..Fake::default()
    };
    let mut runtime = signed_in(fake);
    let shared = runtime.shared();

    runtime.dispatch(Action::OpenChat { peer });
    assert_eq!(runtime.backend().calls, vec!["connect", "history u7 40 0"]);
    assert_eq!(shared.with_state(|state| state.messages(peer).len()), 2);
    assert_eq!(shared.with_state(|state| state.loading.contains(&peer)), false);
    assert_eq!(shared.with_state(|state| state.more.get(&peer).copied()), Some(true));

    // The second time the newest message is known, so it is read.
    runtime.dispatch(Action::OpenChat { peer });
    assert_eq!(runtime.backend().calls[2..], ["history u7 40 0", "read u7 2"]);

    // Older messages are asked for by their id.
    runtime.dispatch(Action::LoadMore { peer });
    assert_eq!(runtime.backend().calls.last().unwrap(), "history u7 40 1");
}

#[test]
fn sending_a_message_confirms_it() {
    let peer = PeerId::user(7);
    let fake = Fake { sent: Sent { id: 77, date: NOW - 5 }, ..Fake::default() };
    let mut runtime = signed_in(fake);
    let shared = runtime.shared();

    runtime.dispatch(Action::OpenChat { peer });
    runtime.dispatch(Action::InputChanged { id: "composer".to_string(), value: "hello".to_string() });
    runtime.dispatch(Action::SendMessage { peer });
    assert_eq!(runtime.backend().calls.last().unwrap(), "send u7 hello 4660");

    let sent = shared.with_state(|state| state.messages(peer).last().cloned()).unwrap();
    assert_eq!(sent.text.text, "hello");
    assert_eq!(sent.id, 77);
    assert_eq!(sent.date, NOW - 5);
    assert_eq!(sent.status, MessageStatus::Sent);
    assert_eq!(shared.with_state(|state| state.draft(peer).to_string()), String::new());
}

#[test]
fn a_failed_message_can_be_sent_again() {
    let peer = PeerId::user(7);
    let fake = Fake { sent: Sent { id: 78, date: NOW }, ..Fake::default() };
    let mut runtime = signed_in(fake);
    let shared = runtime.shared();

    runtime.dispatch(Action::OpenChat { peer });
    runtime.dispatch(Action::InputChanged { id: "composer".to_string(), value: "hello".to_string() });
    runtime.backend_mut().error = Some(ClientError::Rpc(RpcError::new(420, "FLOOD_WAIT_17")));
    runtime.dispatch(Action::SendMessage { peer });

    let failed = shared.with_state(|state| state.messages(peer).last().cloned()).unwrap();
    assert_eq!(failed.status, MessageStatus::Failed);
    assert_eq!(failed.local_id, 1);
    let toast = shared.with_state(|state| state.toast.clone()).unwrap();
    assert!(toast.error);
    assert_eq!(toast.message, "Too many requests. Try again in 17 seconds.");

    runtime.dispatch(Action::RetryMessage { peer, local_id: failed.local_id });
    let sent = shared.with_state(|state| state.messages(peer).last().cloned()).unwrap();
    assert_eq!(sent.status, MessageStatus::Sent);
    assert_eq!(sent.id, 78);
    assert_eq!(runtime.backend().calls.last().unwrap(), "send u7 hello 4660");
}

#[test]
fn a_message_that_cannot_connect_fails_right_away() {
    let peer = PeerId::user(7);
    let mut runtime = signed_in(Fake::default());
    let shared = runtime.shared();
    runtime.dispatch(Action::OpenChat { peer });
    runtime.dispatch(Action::InputChanged { id: "composer".to_string(), value: "hello".to_string() });
    // The connection is gone and cannot be opened again.
    runtime.backend_mut().connected = false;
    runtime.backend_mut().connect_error = Some(ClientError::Io("network is unreachable".to_string()));
    runtime.dispatch(Action::SendMessage { peer });
    let failed = shared.with_state(|state| state.messages(peer).last().cloned()).unwrap();
    assert_eq!(failed.status, MessageStatus::Failed);
    assert_eq!(
        shared.with_state(|state| state.toast.clone().unwrap().message),
        "I/O error: network is unreachable"
    );
    assert_eq!(shared.with_state(|state| state.connection), ConnectionState::Disconnected);
}

#[test]
fn updates_reach_the_state() {
    let peer = PeerId::user(7);
    let other = PeerId::user(8);
    let mut runtime = signed_in(Fake::default());
    let shared = runtime.shared();
    shared.dispatch(Action::OpenChat { peer });
    shared.apply(Event::NewMessage { message: ui_message(3, peer, "mine", true), chat: None });

    {
        let backend = runtime.backend_mut();
        backend.connected = true;
        backend.directory.add_users(&[tl_user(8, "Grace", "Hopper")]);
        backend.updates.push_back(ParsedUpdates {
            events: vec![
                UpdateEvent::NewMessage {
                    message: tl_message(5, peer_user(8), Some(peer_user(8)), "hello").into(),
                },
                UpdateEvent::Typing { peer: peer_user(8), user_id: 8 },
                UpdateEvent::ReadHistoryOutbox { peer: peer_user(7), max_id: 3 },
                UpdateEvent::DeleteMessages { ids: vec![5], channel_id: None },
            ],
            users: vec![tl_user(8, "Grace", "Hopper")],
            chats: Vec::new(),
            pts: Some(12),
            date: Some(NOW),
            seq: None,
        });
    }
    runtime.poll(Duration::ZERO);

    // The message came from someone new, so the chat appeared with it.
    let chat = shared.with_state(|state| state.chat(other).cloned()).unwrap();
    assert_eq!(chat.title, "Grace Hopper");
    assert_eq!(chat.unread, 1);
    assert!(shared.with_state(|state| state.messages(other).is_empty()));
    let typing = shared.with_state(|state| state.typing.get(&other).cloned()).unwrap();
    assert_eq!(typing.name.as_deref(), Some("Grace Hopper"));
    assert_eq!(typing.until, NOW + 6);
    let mine = shared.with_state(|state| state.messages(peer).last().cloned()).unwrap();
    assert_eq!(mine.status, MessageStatus::Read);

    let events = shared.take_events();
    for kind in ["new_message", "typing", "read_history", "messages_deleted", "dialogs"] {
        assert!(events.iter().any(|event| event.contains(kind)), "{} is missing", kind);
    }
}

#[test]
fn a_known_chat_is_not_added_again() {
    let peer = PeerId::user(7);
    let mut runtime = signed_in(Fake::default());
    let shared = runtime.shared();
    // What signing in produced is not what this test is about.
    shared.take_events();
    {
        let backend = runtime.backend_mut();
        backend.connected = true;
        backend.directory.add_users(&[tl_user(7, "Ada", "Lovelace")]);
        backend.updates.push_back(ParsedUpdates {
            events: vec![UpdateEvent::NewMessage {
                message: tl_message(5, peer_user(7), Some(peer_user(7)), "hello").into(),
            }],
            ..ParsedUpdates::default()
        });
    }
    runtime.poll(Duration::ZERO);
    assert_eq!(shared.with_state(|state| state.chats.len()), 1);
    assert_eq!(shared.with_state(|state| state.messages(peer).len()), 1);
    let events = shared.take_events();
    assert!(!events.iter().any(|event| event.contains("dialogs")));
}

#[test]
fn errors_are_explained() {
    assert_eq!(
        describe(&ClientError::Rpc(RpcError::new(420, "FLOOD_WAIT_3"))),
        "Too many requests. Try again in 3 seconds."
    );
    assert_eq!(
        describe(&ClientError::Rpc(RpcError::new(400, "PHONE_CODE_INVALID"))),
        "The code is invalid."
    );
    assert_eq!(
        describe(&ClientError::Rpc(RpcError::new(401, "SESSION_PASSWORD_NEEDED"))),
        "Two-step verification is not supported yet."
    );
    assert_eq!(
        describe(&ClientError::Rpc(RpcError::new(400, "PEER_ID_INVALID"))),
        "The server refused the request: PEER_ID_INVALID"
    );
    assert_eq!(describe(&ClientError::Timeout), "The server did not answer in time.");
    assert_eq!(describe(&ClientError::Closed), "The connection was closed.");
    assert_eq!(describe(&ClientError::State("x")), "invalid state: x");
}

#[test]
fn a_refused_code_keeps_the_user_on_the_code_step() {
    let mut runtime = runtime(Fake::default());
    let shared = runtime.shared();
    runtime.dispatch(Action::InputChanged { id: "phone".to_string(), value: "+12345678900".to_string() });
    runtime.dispatch(Action::SubmitPhone);
    runtime.dispatch(Action::InputChanged { id: "code".to_string(), value: "00000".to_string() });
    // The server does not like the code.
    runtime.backend_mut().error = Some(ClientError::Rpc(RpcError::new(400, "PHONE_CODE_INVALID")));
    runtime.dispatch(Action::SubmitCode);
    assert_eq!(
        shared.with_state(|state| state.auth.clone()),
        AuthStep::Code { phone_code_hash: "hash".to_string() }
    );
    assert!(!shared.with_state(|state| state.busy));
    assert_eq!(
        shared.with_state(|state| state.toast.clone().unwrap().message),
        "The code is invalid."
    );
}

#[test]
fn an_expired_key_signs_the_user_out() {
    let fake = Fake {
        error: Some(ClientError::Rpc(RpcError::new(401, "AUTH_KEY_UNREGISTERED"))),
        ..Fake::default()
    };
    let mut runtime = signed_in(fake);
    let shared = runtime.shared();
    runtime.dispatch(Action::Refresh);
    assert_eq!(shared.with_state(|state| state.screen.clone()), Screen::Auth);
    assert_eq!(shared.with_state(|state| state.user.clone()), None);
    assert!(runtime.backend().calls.iter().any(|call| call == "forget"));
    assert!(!runtime.backend().is_connected());
}

#[test]
fn a_lost_connection_is_not_an_error() {
    let mut runtime = signed_in(Fake::default());
    let shared = runtime.shared();
    runtime.backend_mut().connected = true;
    runtime.backend_mut().poll_error = Some(ClientError::Closed);
    runtime.poll(Duration::ZERO);
    assert_eq!(shared.with_state(|state| state.connection), ConnectionState::Disconnected);
    assert_eq!(shared.with_state(|state| state.toast.clone()), None);
    assert!(!runtime.backend().is_connected());

    // Something that is not the network is worth a message.
    runtime.backend_mut().connected = true;
    runtime.backend_mut().poll_error = Some(ClientError::Transport("bad frame"));
    runtime.poll(Duration::ZERO);
    assert_eq!(
        shared.with_state(|state| state.toast.clone().unwrap().message),
        "transport error: bad frame"
    );
}

#[test]
fn reading_and_deleting_reach_the_backend() {
    let peer = PeerId::user(7);
    let mut runtime = signed_in(Fake::default());
    let shared = runtime.shared();
    shared.apply(Event::NewMessage { message: ui_message(4, peer, "mine", true), chat: None });
    runtime.backend_mut().connected = true;

    runtime.dispatch(Action::OpenChat { peer });
    assert!(runtime.backend().calls.iter().any(|call| call == "read u7 4"));

    runtime.dispatch(Action::DeleteMessage { peer, id: 4 });
    assert!(runtime.backend().calls.iter().any(|call| call == "delete u7 [4]"));
    assert!(shared.with_state(|state| state.messages(peer).is_empty()));
}

#[test]
fn an_action_that_is_not_understood_is_reported() {
    let mut runtime = runtime(Fake::default());
    let shared = runtime.shared();
    assert!(runtime.dispatch_text(r#"{"type":"open_chat","peer":"u7"}"#));
    assert!(!runtime.dispatch_text(r#"{"type":"fly"}"#));
    assert!(!runtime.dispatch_text("not json"));
    // The first action opened a chat; the others changed nothing.
    assert_eq!(
        shared.with_state(|state| state.screen.clone()),
        Screen::Chat { peer: PeerId::user(7) }
    );
    let toast = shared.with_state(|state| state.toast.clone()).unwrap();
    assert!(toast.error);
    assert!(toast.message.starts_with("Invalid action: "));
}

#[test]
fn the_view_and_the_revision_follow_the_state() {
    let runtime = signed_in(Fake::default());
    let shared = runtime.shared();
    let before = shared.revision();
    let view = shared.view_json();
    assert!(view.contains("Ada Lovelace"));
    assert!(view.contains("\"type\":\"column\""));
    // Looking does not change anything.
    assert_eq!(shared.revision(), before);

    shared.dispatch(Action::OpenSettings);
    assert!(shared.revision() > before);
    assert!(shared.view_json().contains("Log out"));
}

#[test]
fn waiting_returns_the_events_and_the_revision() {
    let shared = Shared::new(AppState::new());
    let (revision, events) = shared.wait(Duration::ZERO);
    assert_eq!(revision, 0);
    assert!(events.is_empty());

    shared.apply(Event::Connection(ConnectionState::Ready));
    let (revision, events) = shared.wait(Duration::ZERO);
    assert_eq!(revision, 1);
    assert_eq!(events.len(), 1);
    assert!(events[0].contains("connection"));

    // Nothing new: the same revision, no events, and the wait ends at
    // the timeout.
    let (again, events) = shared.wait(Duration::from_millis(1));
    assert_eq!(again, 1);
    assert!(events.is_empty());

    // The clock is not an event.
    shared.tick(5);
    let (_, events) = shared.wait(Duration::ZERO);
    assert!(events.is_empty());
}

#[test]
fn the_clock_only_counts_when_the_screen_changes() {
    let clock = Arc::new(AtomicI32::new(NOW));
    let mut runtime = Runtime::with_clock(Fake::default(), AppState::new(), {
        let clock = clock.clone();
        Box::new(move || clock.load(Ordering::SeqCst))
    });
    let shared = runtime.shared();
    shared.apply(Event::Error { message: "boom".to_string() });
    let before = shared.revision();

    // The same second changes nothing at all.
    runtime.tick();
    assert_eq!(shared.revision(), before);
    // Neither does a later second while an error is shown: it stays until
    // it is dismissed.
    clock.store(NOW + 1, Ordering::SeqCst);
    runtime.tick();
    assert_eq!(shared.revision(), before);
    assert_eq!(shared.with_state(|state| state.now), NOW + 1);

    // A message that leaves after five seconds is a change.
    shared.apply(Event::LoggedOut);
    let before = shared.revision();
    clock.store(NOW + 10, Ordering::SeqCst);
    runtime.tick();
    assert!(shared.revision() > before);
    assert_eq!(shared.with_state(|state| state.toast.clone()), None);
}

#[test]
fn the_client_backend_waits_for_what_it_needs() {
    let config = Config { api_id: 1, api_hash: "hash".to_string(), ..Config::default() };
    let mut backend = ClientBackend::new(&config);
    assert!(!backend.is_connected());
    assert_eq!(backend.dc_id(), 2);
    assert!(backend.directory().self_id().is_none());
    assert_eq!(backend.poll(Duration::ZERO).unwrap().len(), 0);
    assert_ne!(backend.random_id(), 0);

    // A user or a channel can only be named with its access hash.
    let error = backend.history(PeerId::user(7), 10, 0).unwrap_err();
    assert!(matches!(error, ClientError::State(_)));
    let error = backend.read_history(PeerId::channel(200), 1).unwrap_err();
    assert!(matches!(error, ClientError::State(_)));
    let error = backend.delete_messages(PeerId::channel(200), &[1]).unwrap_err();
    assert!(matches!(error, ClientError::State(_)));

    // A datacenter that does not exist is refused before any socket.
    let config = Config { dc_id: 99, ..config };
    let mut backend = ClientBackend::new(&config);
    assert_eq!(backend.dc_id(), 99);
    let error = backend.history(PeerId::chat(100), 10, 0).unwrap_err();
    assert!(matches!(error, ClientError::State(_)));
    assert!(backend.connect().is_err());
}

// ---------------------------------------------------------------------------
// The worker and the sessions
// ---------------------------------------------------------------------------

#[test]
fn the_worker_runs_the_actions_that_are_queued() {
    let fake = Fake { chats: vec![ui_chat(PeerId::user(7), "Ada Lovelace")], ..Fake::default() };
    let runtime = runtime(fake);
    let shared = runtime.shared();
    let (jobs, inbox) = mpsc::channel();
    jobs.send(Job::Action(
        r#"{"type":"input_changed","id":"phone","value":"+1 234 567 89 00"}"#.to_string(),
    ))
    .unwrap();
    jobs.send(Job::Action(r#"{"type":"submit_phone"}"#.to_string())).unwrap();
    jobs.send(Job::Action(r#"{"type":"nonsense"}"#.to_string())).unwrap();
    drop(jobs);

    session::run_worker(runtime, inbox);

    assert_eq!(
        shared.with_state(|state| state.auth.clone()),
        AuthStep::Code { phone_code_hash: "hash".to_string() }
    );
    let events = shared.take_events();
    assert!(events.iter().any(|event| event.contains("code_sent")));
    assert!(events.iter().any(|event| event.contains("Invalid action")));
}

#[test]
fn the_worker_stops_when_it_is_told_to() {
    let runtime = runtime(Fake::default());
    let shared = runtime.shared();
    let (jobs, inbox) = mpsc::channel();
    jobs.send(Job::Stop).unwrap();
    session::run_worker(runtime, inbox);
    assert_eq!(shared.revision(), 0);

    // A worker whose sender is gone stops as well.
    let (jobs, inbox) = mpsc::channel::<Job>();
    drop(jobs);
    session::run_worker(crate::runtime::Runtime::new(Fake::default(), AppState::new()), inbox);
}

#[test]
fn a_session_checks_the_actions_it_takes() {
    let runtime = runtime(Fake::default());
    let (jobs, inbox) = mpsc::channel();
    let session = Session::attached(runtime.shared(), jobs);
    assert!(session.send(r#"{"type":"back"}"#).is_ok());
    assert!(session.send("not json").is_err());
    assert!(session.send(r#"{"type":"fly"}"#).is_err());
    assert_eq!(inbox.try_recv().unwrap(), Job::Action(r#"{"type":"back"}"#.to_string()));
    assert!(inbox.try_recv().is_err());
}

#[test]
fn sessions_are_kept_under_their_handles() {
    let runtime = runtime(Fake::default());
    let shared = runtime.shared();
    let (jobs, _inbox) = mpsc::channel();
    let handle = session::register(Session::attached(shared.clone(), jobs));
    assert!(session::shared(handle).is_some());
    assert!(session::sender(handle).is_some());
    assert!(session::close(handle));
    assert!(session::shared(handle).is_none());
    assert!(!session::close(handle));
}

// ---------------------------------------------------------------------------
// The JNI layer, against a fake environment
// ---------------------------------------------------------------------------

struct FakeString {
    units: Vec<u16>,
}

type FakeNewString =
    unsafe extern "C" fn(*mut jni::JniEnv, *const jni::jchar, jni::jsize) -> jni::jstring;
type FakeGetStringLength = unsafe extern "C" fn(*mut jni::JniEnv, jni::jstring) -> jni::jsize;
type FakeGetStringChars =
    unsafe extern "C" fn(*mut jni::JniEnv, jni::jstring, *mut jni::jboolean) -> *const jni::jchar;
type FakeReleaseStringChars =
    unsafe extern "C" fn(*mut jni::JniEnv, jni::jstring, *const jni::jchar);

unsafe extern "C" fn fake_new_string(
    _env: *mut jni::JniEnv,
    chars: *const jni::jchar,
    length: jni::jsize,
) -> jni::jstring {
    let units = if chars.is_null() || length <= 0 {
        Vec::new()
    } else {
        std::slice::from_raw_parts(chars, length as usize).to_vec()
    };
    Box::into_raw(Box::new(FakeString { units })) as jni::jstring
}

unsafe extern "C" fn fake_length(_env: *mut jni::JniEnv, text: jni::jstring) -> jni::jsize {
    (*(text as *const FakeString)).units.len() as jni::jsize
}

unsafe extern "C" fn fake_chars(
    _env: *mut jni::JniEnv,
    text: jni::jstring,
    _copy: *mut jni::jboolean,
) -> *const jni::jchar {
    (*(text as *const FakeString)).units.as_ptr()
}

unsafe extern "C" fn fake_release(
    _env: *mut jni::JniEnv,
    _text: jni::jstring,
    _chars: *const jni::jchar,
) {
}

fn fake_env() -> *mut jni::JniEnv {
    let mut table: Vec<*const c_void> = vec![ptr::null(); 180];
    table[163] = fake_new_string as FakeNewString as *const c_void;
    table[164] = fake_length as FakeGetStringLength as *const c_void;
    table[165] = fake_chars as FakeGetStringChars as *const c_void;
    table[166] = fake_release as FakeReleaseStringChars as *const c_void;
    let table = Box::leak(table.into_boxed_slice());
    Box::into_raw(Box::new(jni::JniEnv { functions: table.as_ptr() }))
}

fn fake_jstring(text: &str) -> jni::jstring {
    Box::into_raw(Box::new(FakeString { units: text.encode_utf16().collect() })) as jni::jstring
}

unsafe fn take_jstring(text: jni::jstring) -> String {
    let owned = Box::from_raw(text as *mut FakeString);
    String::from_utf16_lossy(&owned.units)
}

#[test]
fn strings_cross_the_boundary_as_utf16() {
    let env = fake_env();
    unsafe {
        let text = "VDSgram 😀 «привет»";
        assert_eq!(jni::read_string(env, fake_jstring(text)).unwrap(), text);
        assert_eq!(take_jstring(jni::make_string(env, text)), text);
        assert_eq!(take_jstring(jni::make_string(env, "")), "");
        assert_eq!(jni::read_string(env, ptr::null_mut()), None);
        assert!(jni::make_string(ptr::null_mut(), "x").is_null());
        // A lone surrogate is replaced instead of failing.
        let broken = Box::into_raw(Box::new(FakeString { units: vec![0xd83d, 0x41] }))
            as jni::jstring;
        assert_eq!(jni::read_string(env, broken).unwrap(), "\u{fffd}A");
    }
}

#[test]
fn unknown_handles_are_harmless() {
    let env = fake_env();
    unsafe {
        assert!(jni::Java_org_vdsgram_bridge_VdsgramNative_nativeView(env, ptr::null_mut(), 0)
            .is_null());
        assert!(jni::Java_org_vdsgram_bridge_VdsgramNative_nativePoll(
            env,
            ptr::null_mut(),
            12345,
            0
        )
        .is_null());
        assert_eq!(
            jni::Java_org_vdsgram_bridge_VdsgramNative_nativeAction(
                env,
                ptr::null_mut(),
                0,
                fake_jstring(r#"{"type":"back"}"#)
            ),
            0
        );
        jni::Java_org_vdsgram_bridge_VdsgramNative_nativeClose(env, ptr::null_mut(), 0);
        // A configuration without credentials opens nothing.
        assert_eq!(
            jni::Java_org_vdsgram_bridge_VdsgramNative_nativeOpen(
                env,
                ptr::null_mut(),
                fake_jstring("{}")
            ),
            0
        );
        assert_eq!(
            jni::Java_org_vdsgram_bridge_VdsgramNative_nativeOpen(
                env,
                ptr::null_mut(),
                ptr::null_mut()
            ),
            0
        );
    }
    assert_eq!(jni::JNI_OnLoad(ptr::null_mut(), ptr::null_mut()), 0x0001_0006);
}

#[test]
fn the_jni_functions_drive_a_session() {
    let env = fake_env();
    let mut runtime = runtime(Fake::default());
    let shared = runtime.shared();
    let (jobs, inbox) = mpsc::channel();
    let handle = session::register(Session::attached(shared.clone(), jobs));

    unsafe {
        let view = jni::Java_org_vdsgram_bridge_VdsgramNative_nativeView(env, ptr::null_mut(), handle);
        let view = take_jstring(view);
        assert!(view.contains("\"type\":\"input\""));
        assert!(view.contains("\"id\":\"phone\""));

        let queued = jni::Java_org_vdsgram_bridge_VdsgramNative_nativeAction(
            env,
            ptr::null_mut(),
            handle,
            fake_jstring(r#"{"type":"input_changed","id":"phone","value":"+1 234 567 89 00"}"#),
        );
        assert_eq!(queued, 1);
        // The host plays the worker here.
        match inbox.try_recv().unwrap() {
            Job::Action(text) => assert!(runtime.dispatch_text(&text)),
            other => panic!("unexpected {:?}", other),
        }

        let polled = jni::Java_org_vdsgram_bridge_VdsgramNative_nativePoll(env, ptr::null_mut(), handle, 0);
        let polled = take_jstring(polled);
        assert!(polled.contains("\"revision\":1"));
        assert!(polled.contains("\"events\":[]"));

        let queued = jni::Java_org_vdsgram_bridge_VdsgramNative_nativeAction(
            env,
            ptr::null_mut(),
            handle,
            fake_jstring(r#"{"type":"submit_phone"}"#),
        );
        assert_eq!(queued, 1);
        match inbox.try_recv().unwrap() {
            Job::Action(text) => assert!(runtime.dispatch_text(&text)),
            other => panic!("unexpected {:?}", other),
        }

        let polled = jni::Java_org_vdsgram_bridge_VdsgramNative_nativePoll(env, ptr::null_mut(), handle, 0);
        let polled = take_jstring(polled);
        assert!(polled.contains("\"type\":\"code_sent\""));
        assert!(polled.contains("\"type\":\"connection\""));

        let view = jni::Java_org_vdsgram_bridge_VdsgramNative_nativeView(env, ptr::null_mut(), handle);
        assert!(take_jstring(view).contains("\"id\":\"code\""));

        jni::Java_org_vdsgram_bridge_VdsgramNative_nativeClose(env, ptr::null_mut(), handle);
        assert!(jni::Java_org_vdsgram_bridge_VdsgramNative_nativeView(env, ptr::null_mut(), handle)
            .is_null());
    }
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn waiting_wakes_up_when_something_happens() {
    let shared = Shared::new(AppState::new());
    let other = shared.clone();
    let worker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        other.apply(Event::Connection(ConnectionState::Ready));
    });
    let (revision, events) = shared.wait(Duration::from_secs(5));
    worker.join().unwrap();
    assert_eq!(revision, 1);
    assert_eq!(events.len(), 1);
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn a_session_runs_on_its_own_thread() {
    let fake = Fake { chats: vec![ui_chat(PeerId::user(7), "Ada Lovelace")], ..Fake::default() };
    let mut session = Session::spawn(fake, AppState::new()).unwrap();
    let shared = session.shared().clone();
    session
        .send(r#"{"type":"input_changed","id":"phone","value":"+1 234 567 89 00"}"#)
        .unwrap();
    session.send(r#"{"type":"submit_phone"}"#).unwrap();
    assert!(session.send("not json").is_err());

    let mut step = None;
    for _ in 0..500 {
        let auth = shared.with_state(|state| state.auth.clone());
        if matches!(auth, AuthStep::Code { .. }) {
            step = Some(auth);
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(step, Some(AuthStep::Code { phone_code_hash: "hash".to_string() }));
    session.close();
    assert!(session.post(Job::Stop).is_err());
}

#[cfg(not(target_os = "wasi"))]
#[test]
fn the_jni_layer_opens_a_real_session() {
    let env = fake_env();
    unsafe {
        let config = r#"{"api_id": 1, "api_hash": "hash", "dc_id": 99}"#;
        let handle = jni::Java_org_vdsgram_bridge_VdsgramNative_nativeOpen(
            env,
            ptr::null_mut(),
            fake_jstring(config),
        );
        assert!(handle > 0);
        let view = jni::Java_org_vdsgram_bridge_VdsgramNative_nativeView(env, ptr::null_mut(), handle);
        assert!(take_jstring(view).contains("\"id\":\"phone\""));
        jni::Java_org_vdsgram_bridge_VdsgramNative_nativeClose(env, ptr::null_mut(), handle);
        assert!(jni::Java_org_vdsgram_bridge_VdsgramNative_nativeView(env, ptr::null_mut(), handle)
            .is_null());
    }
}
