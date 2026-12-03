//! Tests of the client against a simulated server.
//!
//! The simulated server speaks the other side of the key exchange and of an
//! encrypted session. It is driven in two ways:
//!
//! * [`MockServer::handle_raw`] takes one packet and collects the answers,
//!   which is all the engine tests need;
//! * a [`Loopback`] stream pumps the server whenever the client reads, so
//!   the blocking `Client` calls work in a single thread.

use std::cell::RefCell;
use std::io;
use std::rc::Rc;
use std::sync::atomic::{AtomicI64, Ordering};

use vdsgram_api::{functions, objects, types};
use vdsgram_crypto::{decrypt_ige, encrypt_ige, sha1, BigUint, ChaChaRng, Rng};
use vdsgram_mtproto::dh;
use vdsgram_mtproto::handshake::HandshakeType;
use vdsgram_mtproto::message::{
    decode_unencrypted, decrypt_v2, encode_container, encode_unencrypted, encrypt_v2,
    parse_container, AuthKey, Direction, IncomingMessage, OutgoingMessage,
};
use vdsgram_mtproto::pq;
use vdsgram_mtproto::rsa::{RsaPrivateKey, RsaPublicKey};
use vdsgram_mtproto::tl::{
    constructor_id, BadMsgNotification, BadServerSalt, ClientDhInnerData, DhGenOk, DhGenRetry,
    MsgsAck, NewSessionCreated, PingDelayDisconnect, Pong, PQInnerDataDc, PQInnerDataTempDc,
    ReqDhParams, ReqPqMulti, ResPq, RpcError, RpcResult, ServerDhInnerData, ServerDhParamsOk,
    SetClientDhParams, MSGS_ACK, MSG_CONTAINER, PING_DELAY_DISCONNECT, P_Q_INNER_DATA_DC,
    P_Q_INNER_DATA_TEMP_DC, REQ_DH_PARAMS, REQ_PQ_MULTI, SET_CLIENT_DH_PARAMS,
};
use vdsgram_mtproto::Session;
use vdsgram_tl::{to_bytes, TlObject, TlReader};

use crate::api::AppInfo;
use crate::engine::{DcConnection, Incoming};
use crate::error::{ClientError, RpcErrorKind};
use crate::keyexchange::KeyExchange;
use crate::net::{Client, ClientOptions};
use crate::store::{AuthKeyStore, MemoryKeyStore};
use crate::transport::{memory_pair, ByteStream, Connection, MemoryStream, TransportKind};
use crate::updates::{parse_updates, UpdateEvent};

const NOW_MS: i64 = 1_700_000_000_000;
const NOW: i32 = 1_700_000_000;
const SERVER_TIME: i32 = 1_700_000_012;

// The throwaway RSA key of the `vdsgram-mtproto` tests. It is not a server
// key; it only lets the simulated server decrypt `req_DH_params`.
const TEST_KEY_N: &str = "b65d0d5e76c0c0f12ae2888515c12452fe65f3b6fa1f351c3296a4730871ae5dccd6737dc6c833fa2679687d4bc492759692cdacc73c35bd72fecd18623ab7e4d49749640a03e1fb7edd1de0e0aabb2ef1bbbcd3e3d92e9d514d542b2b3f237c4bd34b2fe7019b3a86470ffdd3ae23da9a783104634769afca1b97da161308d56ccc03ebd59cafc3d439858b4c9d69bf5a1b335cc4bbed81c8e6f713246146fd06168c80ba29c19937a50825e013e89e44fe96e00666132e2cf4a2cf6076d924380b1bb9f71c070cc20ed914c63b85e26027ce61397a5736e8158188dfbff2dc853247dbebfe2018427d49f88a5543678c9c7e235ebddc4cb543323c3e87db19";
const TEST_KEY_D: &str = "a1a9e81a20084c82ff53875703ac0ef98c10f176fa510412153eba5647dc0f8993f760b6d5abd17826f7660bfd492bd51640da181b1f633ca95efc8e6b3646a3935af272bef626357f87a1df230bf7986c2fd3fbbb7762fd8f7f8fe81d1481eec481719beb9bdef288eb22601071c5d31b3105b33017b4b763e206420d639e65a63982926146d708afac1631bae6476f26be16bf380a454db2670e9d8c056c89b280842002ba40e58c306b6232d74faa890f120cf4fef55c985e43932a2a10b7f82a977948dcffe2f4d30b5390f31ec4ae8d026149de7f611374620944c0e19ad318ed1567d70d3c2b7c9d5c84f38e9ba640026f8b39611a9081203ec0d5d001";

// The wrappers the server peels off before it looks at the request.
const ID_INIT_CONNECTION: u32 = 0xc1cd_5ea9;
const ID_INVOKE_WITH_LAYER: u32 = 0xda9b_0d0d;

// The requests the simulated server answers.
const ID_GET_CONFIG: u32 = 0xc4f9_186b;
const ID_SEND_CODE: u32 = 0xa677_244f;
const ID_SIGN_IN: u32 = 0x8d52_a951;
const ID_GET_STATE: u32 = 0xedd4_882a;
const ID_GET_DIALOGS: u32 = 0xa0f4_cb4f;
const ID_GET_HISTORY: u32 = 0x4423_e6c5;
const ID_SEND_MESSAGE: u32 = 0xfef4_8f62;

// ---------------------------------------------------------------------------
// Sample API objects
// ---------------------------------------------------------------------------

pub(crate) fn sample_config() -> objects::Config {
    objects::Config {
        default_p2p_contacts: false,
        preload_featured_stickers: false,
        revoke_pm_inbox: false,
        blocked_mode: false,
        force_try_ipv6: false,
        fpnv_allowed: false,
        date: SERVER_TIME,
        expires: SERVER_TIME + 86_400,
        test_mode: false,
        this_dc: 2,
        dc_options: Vec::new(),
        dc_txt_domain_name: "apv3.stel.com".to_string(),
        chat_size_max: 200,
        megagroup_size_max: 200_000,
        forwarded_count_max: 100,
        online_update_period_ms: 12_000,
        offline_blur_timeout_ms: 5_000,
        offline_idle_timeout_ms: 30_000,
        online_cloud_timeout_ms: 300_000,
        notify_cloud_delay_ms: 30_000,
        notify_default_delay_ms: 1_500,
        push_chat_period_ms: 60_000,
        push_chat_limit: 2,
        edit_time_limit: 172_800,
        revoke_time_limit: 172_800,
        revoke_pm_time_limit: 172_800,
        rating_e_decay: 2_419_200,
        stickers_recent_limit: 30,
        channels_read_media_period: 86_400,
        tmp_sessions: None,
        call_receive_timeout_ms: 20_000,
        call_ring_timeout_ms: 90_000,
        call_connect_timeout_ms: 30_000,
        call_packet_timeout_ms: 10_000,
        me_url_prefix: "https://t.me/".to_string(),
        autoupdate_url_prefix: None,
        gif_search_username: None,
        venue_search_username: None,
        img_search_username: None,
        static_maps_provider: None,
        caption_length_max: 1024,
        message_length_max: 4096,
        webfile_dc_id: 4,
        suggested_lang_code: None,
        lang_pack_version: None,
        base_lang_pack_version: None,
        reactions_default: None,
        autologin_token: None,
    }
}

fn peer_user(user_id: i64) -> types::Peer {
    types::Peer::PeerUser(objects::PeerUser { user_id })
}

pub(crate) fn sample_user(id: i64) -> types::User {
    types::User::User(objects::User {
        self_: true,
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
        access_hash: Some(0x1234),
        first_name: Some("Ada".to_string()),
        last_name: Some("Lovelace".to_string()),
        username: Some("ada".to_string()),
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

pub(crate) fn sample_message(id: i32, text: &str) -> types::Message {
    types::Message::Message(objects::Message {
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
        from_id: Some(peer_user(7)),
        from_boosts_applied: None,
        from_rank: None,
        peer_id: peer_user(7),
        saved_peer_id: None,
        fwd_from: None,
        via_bot_id: None,
        via_business_bot_id: None,
        guestchat_via_from: None,
        reply_to: None,
        date: SERVER_TIME,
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
    })
}

fn sample_dialog() -> types::Dialog {
    types::Dialog::Dialog(objects::Dialog {
        pinned: false,
        unread_mark: false,
        view_forum_as_messages: false,
        peer: peer_user(7),
        top_message: 1,
        read_inbox_max_id: 1,
        read_outbox_max_id: 0,
        unread_count: 0,
        unread_mentions_count: 0,
        unread_reactions_count: 0,
        unread_poll_votes_count: 0,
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
        pts: None,
        draft: None,
        folder_id: None,
        ttl_period: None,
    })
}

fn sample_updates() -> types::Updates {
    types::Updates::Updates(objects::Updates {
        updates: vec![types::Update::UpdateNewMessage(objects::UpdateNewMessage {
            message: sample_message(1, "hello"),
            pts: 11,
            pts_count: 1,
        })],
        users: vec![sample_user(7)],
        chats: Vec::new(),
        date: SERVER_TIME,
        seq: 2,
    })
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).expect("hex"))
        .collect()
}

fn test_auth_key() -> AuthKey {
    let mut key = [0u8; 256];
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = (i * 7 + 3) as u8;
    }
    AuthKey::new(key)
}

fn be_u64(bytes: &[u8]) -> u64 {
    assert!(!bytes.is_empty() && bytes.len() <= 8);
    let mut out = [0u8; 8];
    out[8 - bytes.len()..].copy_from_slice(bytes);
    u64::from_be_bytes(out)
}

fn random_prime(rng: &mut dyn Rng) -> u64 {
    loop {
        let candidate = ((rng.next_u64() % (1 << 31)) + (1 << 31)) | 1;
        if pq::is_prime_u64(candidate) {
            return candidate;
        }
    }
}

/// Finds `data` in `SHA1(data) || data || padding`.
fn strip_hash(plain: &[u8]) -> &[u8] {
    for i in 0..16 {
        if 20 + i > plain.len() {
            break;
        }
        let end = plain.len() - i;
        if sha1(&plain[20..end])[..] == plain[..20] {
            return &plain[20..end];
        }
    }
    panic!("no valid hash in the client's message");
}

/// The query inside `initConnection` and `invokeWithLayer`.
fn query_of(body: &[u8]) -> &[u8] {
    let mut body = body;
    if constructor_id(body) == Some(ID_INIT_CONNECTION) {
        let mut reader = TlReader::new(body);
        reader.read_constructor_id().expect("initConnection");
        let flags = reader.read_u32().expect("flags");
        assert_eq!(flags, 0, "the simulated server has no proxy and no params");
        reader.read_i32().expect("api_id");
        for _ in 0..6 {
            reader.read_string().expect("a string");
        }
        body = reader.peek_rest();
    }
    if constructor_id(body) == Some(ID_INVOKE_WITH_LAYER) {
        let mut reader = TlReader::new(body);
        reader.read_constructor_id().expect("invokeWithLayer");
        reader.read_i32().expect("layer");
        body = reader.peek_rest();
    }
    body
}

fn default_responder(body: &[u8]) -> Vec<u8> {
    match constructor_id(body) {
        Some(ID_GET_CONFIG) => to_bytes(&types::Config::Config(sample_config())),
        Some(ID_SEND_CODE) => {
            to_bytes(&types::auth::SentCode::SentCode(objects::auth::SentCode {
                r#type: types::auth::SentCodeType::SentCodeTypeApp(
                    objects::auth::SentCodeTypeApp { length: 5 },
                ),
                phone_code_hash: "abc123".to_string(),
                next_type: None,
                timeout: Some(60),
            }))
        }
        Some(ID_SIGN_IN) => {
            to_bytes(&types::auth::Authorization::Authorization(objects::auth::Authorization {
                setup_password_required: false,
                otherwise_relogin_days: None,
                tmp_sessions: None,
                future_auth_token: None,
                user: sample_user(7),
            }))
        }
        Some(ID_GET_STATE) => {
            to_bytes(&types::updates::State::State(objects::updates::State {
                pts: 10,
                qts: 0,
                date: SERVER_TIME,
                seq: 1,
                unread_count: 0,
            }))
        }
        Some(ID_GET_DIALOGS) => {
            to_bytes(&types::messages::Dialogs::Dialogs(objects::messages::Dialogs {
                topics: None,
                dialogs: vec![sample_dialog()],
                messages: vec![sample_message(1, "hello")],
                chats: Vec::new(),
                users: vec![sample_user(7)],
            }))
        }
        Some(ID_GET_HISTORY) => {
            to_bytes(&types::messages::Messages::Messages(objects::messages::Messages {
                messages: vec![sample_message(1, "hello")],
                topics: Vec::new(),
                chats: Vec::new(),
                users: vec![sample_user(7)],
            }))
        }
        Some(ID_SEND_MESSAGE) => to_bytes(&sample_updates()),
        _ => to_bytes(&RpcError {
            error_code: 400,
            error_message: "UNKNOWN_REQUEST".to_string(),
        }),
    }
}

fn unknown_responder(_body: &[u8]) -> Vec<u8> {
    to_bytes(&RpcError { error_code: 400, error_message: "UNKNOWN_REQUEST".to_string() })
}

fn flood_responder(_body: &[u8]) -> Vec<u8> {
    to_bytes(&RpcError { error_code: 420, error_message: "FLOOD_WAIT_5".to_string() })
}

fn gzip_responder(_body: &[u8]) -> Vec<u8> {
    // gzip_packed with the payload c57377348877665544332211feffffffffffffff.
    unhex("a1cf7230241f8b08000000000002ff3b5a5c6ed2519e16ea62ac24f8ef3f040000055d49eb14000000000000")
}

// ---------------------------------------------------------------------------
// The simulated server
// ---------------------------------------------------------------------------

struct MockServer {
    private: RsaPrivateKey,
    public: RsaPublicKey,
    p: BigUint,
    g: u32,
    a: BigUint,
    pq: u64,
    nonce: [u8; 16],
    server_nonce: [u8; 16],
    new_nonce: [u8; 32],
    auth_key: Option<AuthKey>,
    conn: Connection<MemoryStream>,
    rng: ChaChaRng,
    session_id: i64,
    salt: i64,
    new_salt: i64,
    seqno: i32,
    last_msg_id: i64,
    first_client_msg_id: Option<i64>,
    /// The datacenter id the client put into `p_q_inner_data`.
    inner_dc: i32,
    /// `dh_gen_retry` answers to send before `dh_gen_ok`.
    retries: u32,
    /// How many key exchanges were started.
    handshakes: u32,
    /// The content related messages the client sent: id and body.
    requests: Vec<(i64, Vec<u8>)>,
    /// The message ids the client acknowledged.
    acks: Vec<i64>,
    /// The ids of the messages the server sent.
    sent: Vec<i64>,
    /// Whether `new_session_created` was already sent.
    session_created: bool,
    /// `first_msg_id` of `new_session_created`; the first client message by
    /// default.
    first_msg_id: Option<i64>,
    /// Do not answer requests, only create the session.
    silent: bool,
    /// Reject the next content message with this `bad_msg_notification`
    /// code; 48 is a salt rejection.
    reject_next: Option<i32>,
    /// Reject every content message with this code.
    reject_always: Option<i32>,
    /// An extra object to send with the next answer.
    extra: Option<Vec<u8>>,
    /// Answers requests.
    responder: fn(&[u8]) -> Vec<u8>,
    /// Encrypted payloads that wait to be delivered.
    outgoing: Vec<Vec<u8>>,
    header_skipped: bool,
}

impl MockServer {
    /// A server that starts without an auth key and performs the exchange.
    fn new(conn: Connection<MemoryStream>, rng: ChaChaRng) -> Self {
        let mut server = Self::with_auth_key(conn, rng, AuthKey::new([0; 256]), 0x7777_0000_1111, 0);
        server.auth_key = None;
        server
    }

    /// A server that already shares an auth key with the client.
    fn with_auth_key(
        conn: Connection<MemoryStream>,
        mut rng: ChaChaRng,
        key: AuthKey,
        session_id: i64,
        salt: i64,
    ) -> Self {
        let modulus = BigUint::from_hex(TEST_KEY_N).expect("the modulus");
        MockServer {
            private: RsaPrivateKey::new(
                modulus.clone(),
                BigUint::from_hex(TEST_KEY_D).expect("the private exponent"),
            ),
            public: RsaPublicKey::new(modulus, BigUint::from_u64(65537)),
            p: BigUint::from_hex(dh::GOOD_PRIME_HEX).expect("the prime"),
            g: 3,
            a: dh::random_exponent(&mut rng),
            pq: 0,
            nonce: [0; 16],
            server_nonce: [0; 16],
            new_nonce: [0; 32],
            auth_key: Some(key),
            conn,
            rng,
            session_id,
            salt,
            new_salt: salt,
            seqno: 0,
            last_msg_id: 0,
            first_client_msg_id: None,
            inner_dc: 0,
            retries: 0,
            handshakes: 0,
            requests: Vec::new(),
            acks: Vec::new(),
            sent: Vec::new(),
            session_created: false,
            first_msg_id: None,
            silent: false,
            reject_next: None,
            reject_always: None,
            extra: None,
            responder: default_responder,
            outgoing: Vec::new(),
            header_skipped: false,
        }
    }

    fn next_msg_id(&mut self) -> i64 {
        let base = (((NOW_MS as i128) << 32) / 1000) as i64;
        self.last_msg_id = (self.last_msg_id + 4).max(base);
        self.last_msg_id
    }

    fn next_seqno(&mut self, content_related: bool) -> i32 {
        let value = self.seqno;
        if content_related {
            self.seqno += 1;
        }
        value * 2 + content_related as i32
    }

    fn expected_salt(&self) -> i64 {
        let mut bytes = [0u8; 8];
        for i in 0..8 {
            bytes[i] = self.new_nonce[i] ^ self.server_nonce[i];
        }
        i64::from_be_bytes(bytes)
    }

    /// Handles one packet from the client. Unencrypted packets are answered
    /// directly; encrypted answers are collected in `outgoing`.
    fn handle_raw(&mut self, packet: &[u8]) -> Option<Vec<u8>> {
        if packet.len() >= 20 && packet[..8] == [0u8; 8] {
            let (_msg_id, body) = decode_unencrypted(packet).expect("an unencrypted message");
            return self.handle_handshake(&body);
        }
        self.handle_encrypted(packet);
        None
    }

    fn handle_handshake(&mut self, body: &[u8]) -> Option<Vec<u8>> {
        let id = constructor_id(body).expect("a request");
        let response = match id {
            MSGS_ACK => {
                let ack = MsgsAck::deserialize(&mut TlReader::new(body)).expect("msgs_ack");
                self.acks.extend(ack.msg_ids);
                return None;
            }
            REQ_PQ_MULTI => {
                self.handshakes += 1;
                let request = ReqPqMulti::deserialize(&mut TlReader::new(body)).expect("req_pq");
                self.nonce = request.nonce;
                self.rng.fill_bytes(&mut self.server_nonce);
                self.pq = random_prime(&mut self.rng) * random_prime(&mut self.rng);
                to_bytes(&ResPq {
                    nonce: self.nonce,
                    server_nonce: self.server_nonce,
                    pq: self.pq.to_be_bytes().to_vec(),
                    fingerprints: vec![self.public.fingerprint()],
                })
            }
            REQ_DH_PARAMS => {
                let request = ReqDhParams::deserialize(&mut TlReader::new(body)).expect("req_DH");
                assert_eq!(request.nonce, self.nonce);
                assert_eq!(request.server_nonce, self.server_nonce);
                assert_eq!(request.public_key_fingerprint, self.public.fingerprint());
                let plain = self.private.decrypt(&request.encrypted_data).expect("an RSA block");
                let mut reader = TlReader::new(&plain);
                let (new_nonce, inner_dc) = match constructor_id(&plain).expect("inner data") {
                    P_Q_INNER_DATA_DC => {
                        let inner = PQInnerDataDc::deserialize(&mut reader).expect("inner data");
                        (inner.new_nonce, inner.dc)
                    }
                    P_Q_INNER_DATA_TEMP_DC => {
                        let inner =
                            PQInnerDataTempDc::deserialize(&mut reader).expect("inner data");
                        (inner.new_nonce, inner.dc)
                    }
                    other => panic!("unexpected inner data {:#010x}", other),
                };
                self.new_nonce = new_nonce;
                self.inner_dc = inner_dc;
                // The client must have factorized pq.
                let p = be_u64(&request.p);
                let q = be_u64(&request.q);
                assert!(p <= q && p * q == self.pq);
                assert!(pq::is_prime_u64(p) && pq::is_prime_u64(q));

                let g_a = dh::pow_mod(self.g, &self.a, &self.p);
                let inner = ServerDhInnerData {
                    nonce: self.nonce,
                    server_nonce: self.server_nonce,
                    g: self.g as i32,
                    dh_prime: self.p.to_bytes_be(256),
                    g_a: g_a.to_bytes_be_minimal(),
                    server_time: SERVER_TIME,
                };
                let data = to_bytes(&inner);
                let mut buf = sha1(&data).to_vec();
                buf.extend_from_slice(&data);
                let start = buf.len();
                let padding = (16 - start % 16) % 16;
                buf.resize(start + padding, 0);
                self.rng.fill_bytes(&mut buf[start..]);
                let (key, iv) = dh::temp_aes_key_iv(&self.new_nonce, &self.server_nonce);
                encrypt_ige(&key, &iv, &mut buf);
                to_bytes(&ServerDhParamsOk {
                    nonce: self.nonce,
                    server_nonce: self.server_nonce,
                    encrypted_answer: buf,
                })
            }
            SET_CLIENT_DH_PARAMS => {
                let request =
                    SetClientDhParams::deserialize(&mut TlReader::new(body)).expect("set_client");
                assert_eq!(request.nonce, self.nonce);
                assert_eq!(request.server_nonce, self.server_nonce);
                let (key, iv) = dh::temp_aes_key_iv(&self.new_nonce, &self.server_nonce);
                let mut plain = request.encrypted_data.clone();
                decrypt_ige(&key, &iv, &mut plain);
                let data = strip_hash(&plain);
                let inner =
                    ClientDhInnerData::deserialize(&mut TlReader::new(data)).expect("client inner");
                assert_eq!(inner.nonce, self.nonce);
                assert_eq!(inner.server_nonce, self.server_nonce);
                assert_eq!(inner.retry_id, 0);
                let g_b = BigUint::from_bytes_be(&inner.g_b);
                let auth_key = dh::compute_auth_key(&g_b, &self.a, &self.p);
                self.auth_key = Some(AuthKey::new(auth_key));
                self.salt = self.expected_salt();
                self.new_salt = self.salt;
                let retry = self.retries > 0;
                if retry {
                    self.retries -= 1;
                }
                if retry {
                    to_bytes(&DhGenRetry {
                        nonce: self.nonce,
                        server_nonce: self.server_nonce,
                        new_nonce_hash2: dh::new_nonce_hash(&self.new_nonce, &auth_key, 2),
                    })
                } else {
                    to_bytes(&DhGenOk {
                        nonce: self.nonce,
                        server_nonce: self.server_nonce,
                        new_nonce_hash1: dh::new_nonce_hash(&self.new_nonce, &auth_key, 1),
                    })
                }
            }
            other => panic!("unexpected unencrypted request {:#010x}", other),
        };
        let msg_id = self.next_msg_id();
        self.sent.push(msg_id);
        Some(encode_unencrypted(msg_id, &response))
    }

    fn handle_encrypted(&mut self, packet: &[u8]) {
        let key = self.auth_key.clone().expect("an encrypted message before the exchange");
        let plain = decrypt_v2(&key, Direction::ClientToServer, packet).expect("a client payload");
        let messages = if constructor_id(&plain.body) == Some(MSG_CONTAINER) {
            parse_container(&plain.body).expect("a container")
        } else {
            vec![IncomingMessage {
                msg_id: plain.msg_id,
                seqno: plain.seqno,
                body: plain.body,
            }]
        };

        let mut replies: Vec<OutgoingMessage> = Vec::new();
        if let Some(extra) = self.extra.take() {
            let msg_id = self.next_msg_id();
            self.sent.push(msg_id);
            replies.push(OutgoingMessage {
                msg_id,
                seqno: self.next_seqno(true),
                body: extra,
            });
        }
        for message in messages {
            let id = constructor_id(&message.body).unwrap_or(0);
            if id == MSGS_ACK {
                let ack = MsgsAck::deserialize(&mut TlReader::new(&message.body)).expect("msgs_ack");
                self.acks.extend(ack.msg_ids);
                continue;
            }
            if id == PING_DELAY_DISCONNECT {
                let ping = PingDelayDisconnect::deserialize(&mut TlReader::new(&message.body))
                    .expect("a ping");
                let msg_id = self.next_msg_id();
                self.sent.push(msg_id);
                replies.push(OutgoingMessage {
                    msg_id,
                    seqno: self.next_seqno(true),
                    body: to_bytes(&Pong { msg_id: message.msg_id, ping_id: ping.ping_id }),
                });
                continue;
            }
            // Only content related messages are requests.
            if message.seqno & 1 == 0 {
                continue;
            }
            if self.first_client_msg_id.is_none() {
                self.first_client_msg_id = Some(message.msg_id);
            }
            self.requests.push((message.msg_id, message.body.clone()));
            if self.silent {
                continue;
            }
            let reject = self.reject_always.or(self.reject_next.take());
            let body = match reject {
                Some(48) => {
                    self.salt = self.new_salt;
                    to_bytes(&BadServerSalt {
                        bad_msg_id: message.msg_id,
                        bad_msg_seqno: message.seqno,
                        error_code: 48,
                        new_server_salt: self.new_salt,
                    })
                }
                Some(code) => to_bytes(&BadMsgNotification {
                    bad_msg_id: message.msg_id,
                    bad_msg_seqno: message.seqno,
                    error_code: code,
                }),
                None => to_bytes(&RpcResult {
                    req_msg_id: message.msg_id,
                    result: (self.responder)(query_of(&message.body)),
                }),
            };
            let msg_id = self.next_msg_id();
            self.sent.push(msg_id);
            replies.push(OutgoingMessage { msg_id, seqno: self.next_seqno(true), body });
        }

        if !self.session_created {
            self.session_created = true;
            let first_msg_id = self.first_msg_id.or(self.first_client_msg_id).unwrap_or(0);
            let msg_id = self.next_msg_id();
            replies.insert(
                0,
                OutgoingMessage {
                    msg_id,
                    seqno: self.next_seqno(true),
                    body: to_bytes(&NewSessionCreated {
                        first_msg_id,
                        unique_id: 0x1122_3344_5566_7788,
                        server_salt: self.salt,
                    }),
                },
            );
        }
        if replies.is_empty() {
            return;
        }
        let container = encode_container(&replies);
        let msg_id = self.next_msg_id();
        let seqno = self.next_seqno(false);
        let payload = encrypt_v2(
            &key,
            Direction::ServerToClient,
            self.salt,
            self.session_id,
            msg_id,
            seqno,
            &container,
            &mut self.rng,
        );
        self.outgoing.push(payload);
    }

    /// The encrypted payloads the server produced.
    fn take_outgoing(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.outgoing)
    }

    /// Reads everything the client sent and answers it.
    fn pump(&mut self) {
        if !self.header_skipped {
            self.header_skipped = true;
            let header = self.conn.kind().header().len();
            if header > 0 {
                self.conn.skip(header).expect("the transport header");
            }
        }
        loop {
            let packet = match self.conn.receive() {
                Ok(packet) => packet,
                Err(ClientError::Timeout) => break,
                Err(e) => panic!("the simulated server cannot read: {}", e),
            };
            if let Some(response) = self.handle_raw(&packet) {
                self.conn.send(&response).expect("an unencrypted answer");
            }
            for payload in self.take_outgoing() {
                self.conn.send(&payload).expect("an encrypted answer");
            }
        }
    }
}

/// A stream that lets the simulated server answer whenever the client reads.
struct Loopback {
    client: MemoryStream,
    server: Rc<RefCell<MockServer>>,
}

impl ByteStream for Loopback {
    fn read_some(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.server.borrow_mut().pump();
        self.client.read_some(buf)
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.client.write_all(buf)
    }
}

/// A clock that moves on by 100 ms on every call, so a blocking call that
/// waits for an answer that never comes ends instead of spinning forever.
fn advancing_clock() -> Box<dyn Fn() -> i64 + Send> {
    let calls = AtomicI64::new(0);
    Box::new(move || NOW_MS + calls.fetch_add(1, Ordering::Relaxed) * 100)
}

fn client_over(
    client_end: MemoryStream,
    server: Rc<RefCell<MockServer>>,
    store: MemoryKeyStore,
) -> Client<Loopback> {
    let options = ClientOptions {
        app: AppInfo { api_id: 12345, api_hash: "hash".to_string(), ..AppInfo::default() },
        rsa_keys: Some(vec![server.borrow().public.clone()]),
        ..ClientOptions::default()
    };
    Client::with_parts(
        Loopback { client: client_end, server },
        2,
        options,
        Box::new(store),
        Box::new(ChaChaRng::from_seed([5; 32])),
        advancing_clock(),
    )
    .expect("a client")
}

fn loopback_client() -> (Client<Loopback>, Rc<RefCell<MockServer>>) {
    let (client_end, server_end) = memory_pair();
    let conn = Connection::passive(server_end, TransportKind::Abridged);
    let server = Rc::new(RefCell::new(MockServer::new(conn, ChaChaRng::from_seed([6; 32]))));
    (client_over(client_end, server.clone(), MemoryKeyStore::default()), server)
}

fn engine_and_server() -> (DcConnection, MockServer, ChaChaRng) {
    let key = test_auth_key();
    let engine = DcConnection::with_auth_key(2, Session::new(0x1234_5678), key.clone());
    let (_unused, server_end) = memory_pair();
    let server = MockServer::with_auth_key(
        Connection::passive(server_end, TransportKind::Abridged),
        ChaChaRng::from_seed([9; 32]),
        key,
        0x1234_5678,
        0x0bad_5a17,
    );
    (engine, server, ChaChaRng::from_seed([8; 32]))
}

/// Delivers everything the server produced to the engine.
fn deliver(engine: &mut DcConnection, server: &mut MockServer) -> Vec<Incoming> {
    let mut events = Vec::new();
    for payload in server.take_outgoing() {
        events.extend(engine.receive(&payload, NOW_MS).expect("a server payload"));
    }
    events
}

fn get_config_request() -> Vec<u8> {
    to_bytes(&functions::help::GetConfig {})
}

// ---------------------------------------------------------------------------
// Key exchange
// ---------------------------------------------------------------------------

#[test]
fn key_exchange_completes_against_the_server() {
    let mut rng = ChaChaRng::from_seed([3; 32]);
    let (_unused, server_end) = memory_pair();
    let mut server = MockServer::new(
        Connection::passive(server_end, TransportKind::Abridged),
        ChaChaRng::from_seed([4; 32]),
    );
    let mut exchange =
        KeyExchange::with_keys(2, HandshakeType::Perm, vec![server.public.clone()]);

    let mut message = exchange.start(NOW_MS, &mut rng);
    let mut steps = 0;
    let mut acked = Vec::new();
    let result = loop {
        let response = server.handle_raw(&message).expect("an answer");
        let output = exchange.process(&response, NOW_MS, &mut rng).expect("a valid answer");
        steps += 1;
        assert!(steps < 8, "the exchange does not finish");
        // Everything the client sends is handed to the server: the
        // acknowledgements are swallowed, the request is answered.
        let mut request = None;
        for packet in &output.send {
            let (_, body) = decode_unencrypted(packet).expect("an unencrypted message");
            if constructor_id(&body) == Some(MSGS_ACK) {
                let ack = MsgsAck::deserialize(&mut TlReader::new(&body)).expect("msgs_ack");
                acked.extend(ack.msg_ids);
                assert!(server.handle_raw(packet).is_none());
            } else {
                assert!(request.is_none(), "one request per step");
                request = Some(packet.clone());
            }
        }
        if let Some(result) = output.result {
            assert!(request.is_none(), "no request after the last answer");
            break result;
        }
        message = request.expect("the next request");
    };

    assert_eq!(steps, 3);
    // `resPQ` is not acknowledged, the two encrypted answers are
    // (Handshake.cpp:343, 587 and 834).
    assert_eq!(acked, server.sent[1..]);
    assert_eq!(server.acks, server.sent[1..]);
    assert!(exchange.is_done());
    assert_eq!(server.handshakes, 1);
    assert_eq!(server.inner_dc, 2);
    assert_eq!(result.auth_key, server.auth_key.clone().unwrap());
    assert_eq!(result.time_difference, SERVER_TIME - NOW);
    assert_eq!(result.salt.salt, server.expected_salt());
    assert_eq!(result.salt.valid_since, SERVER_TIME - 5);
    assert_eq!(result.salt.valid_until, SERVER_TIME - 5 + 30 * 60);
    assert_eq!(exchange.process(&[], NOW_MS, &mut rng).unwrap_err(), ClientError::State(
        "the key exchange already finished"
    ));
}

#[test]
fn key_exchange_restarts_when_the_server_asks_for_a_retry() {
    let mut rng = ChaChaRng::from_seed([13; 32]);
    let (_unused, server_end) = memory_pair();
    let mut server = MockServer::new(
        Connection::passive(server_end, TransportKind::Abridged),
        ChaChaRng::from_seed([14; 32]),
    );
    server.retries = 1;
    let mut exchange =
        KeyExchange::with_keys(2, HandshakeType::Perm, vec![server.public.clone()]);

    let mut message = exchange.start(NOW_MS, &mut rng);
    let mut steps = 0;
    let result = loop {
        let response = server.handle_raw(&message).expect("an answer");
        let mut output = exchange.process(&response, NOW_MS, &mut rng).expect("a valid answer");
        steps += 1;
        if let Some(result) = output.result {
            break result;
        }
        message = output.send.pop().expect("the next request");
        assert!(steps < 12, "the exchange does not finish");
    };

    // Three steps, a retry that starts over, three more steps.
    assert_eq!(steps, 6);
    assert_eq!(server.handshakes, 2);
    assert_eq!(result.auth_key, server.auth_key.clone().unwrap());
}

#[test]
fn key_exchange_rejects_garbage_and_tracks_the_datacenter() {
    let mut rng = ChaChaRng::from_seed([23; 32]);
    let mut exchange = KeyExchange::with_keys(2, HandshakeType::Perm, Vec::new());
    // Not started yet.
    assert_eq!(
        exchange.process(&[0; 20], NOW_MS, &mut rng).unwrap_err(),
        ClientError::State("the key exchange was not started")
    );
    exchange.start(NOW_MS, &mut rng);
    assert!(exchange.process(&[1, 2, 3], NOW_MS, &mut rng).is_err());

    assert_eq!(KeyExchange::new(2, HandshakeType::Perm, false).dc_id(), 2);
    assert_eq!(KeyExchange::new(2, HandshakeType::Perm, true).dc_id(), 10_002);
    assert_eq!(KeyExchange::new(2, HandshakeType::MediaTemp, false).kind(), HandshakeType::MediaTemp);
}

// ---------------------------------------------------------------------------
// The engine
// ---------------------------------------------------------------------------

#[test]
fn engine_answers_requests_and_classifies_errors() {
    let (mut engine, mut server, mut rng) = engine_and_server();
    server.session_created = true;

    let (id, payload) = engine.send(get_config_request(), NOW_MS, &mut rng).unwrap();
    assert_eq!(engine.pending(), 1);
    server.handle_raw(&payload);
    let events = deliver(&mut engine, &mut server);
    assert_eq!(events.len(), 1);
    match &events[0] {
        Incoming::RpcResult { req_msg_id, result: Ok(bytes) } => {
            assert_eq!(*req_msg_id, id);
            let config = types::Config::deserialize(&mut TlReader::new(bytes)).unwrap();
            assert!(matches!(config, types::Config::Config(_)));
        }
        other => panic!("unexpected event {:?}", other),
    }
    assert_eq!(engine.pending(), 0);
    assert_eq!(server.requests.len(), 1);
    assert_eq!(server.requests[0].0, id);
    // A lone fresh message is sent without a container.
    assert_eq!(server.requests[0].1, get_config_request());

    // An unknown request is answered with rpc_error.
    server.responder = unknown_responder;
    let (id, payload) = engine.send(vec![1, 2, 3, 4, 5, 6, 7, 8], NOW_MS, &mut rng).unwrap();
    server.handle_raw(&payload);
    let events = deliver(&mut engine, &mut server);
    match &events[0] {
        Incoming::RpcResult { req_msg_id, result: Err(error) } => {
            assert_eq!(*req_msg_id, id);
            assert_eq!(error.code, 400);
            assert_eq!(error.message, "UNKNOWN_REQUEST");
            assert_eq!(error.kind, RpcErrorKind::Other);
        }
        other => panic!("unexpected event {:?}", other),
    }

    // FLOOD_WAIT is recognized.
    server.responder = flood_responder;
    let (_id, payload) = engine.send(get_config_request(), NOW_MS, &mut rng).unwrap();
    server.handle_raw(&payload);
    let events = deliver(&mut engine, &mut server);
    match &events[0] {
        Incoming::RpcResult { result: Err(error), .. } => {
            assert_eq!(error.code, 420);
            assert_eq!(error.kind, RpcErrorKind::FloodWait(5));
        }
        other => panic!("unexpected event {:?}", other),
    }
    assert_eq!(engine.pending(), 0);
}

#[test]
fn engine_unwraps_gzip_results() {
    let (mut engine, mut server, mut rng) = engine_and_server();
    server.session_created = true;
    server.responder = gzip_responder;
    let (_id, payload) = engine.send(get_config_request(), NOW_MS, &mut rng).unwrap();
    server.handle_raw(&payload);
    let events = deliver(&mut engine, &mut server);
    match &events[0] {
        Incoming::RpcResult { result: Ok(bytes), .. } => {
            assert_eq!(bytes, &unhex("c57377348877665544332211feffffffffffffff"));
        }
        other => panic!("unexpected event {:?}", other),
    }
}

#[test]
fn engine_needs_an_auth_key() {
    let mut rng = ChaChaRng::from_seed([1; 32]);
    let mut engine = DcConnection::new(2, 1);
    assert_eq!(engine.send(vec![0; 4], NOW_MS, &mut rng).unwrap_err(), ClientError::NoAuthKey);
    assert_eq!(engine.receive(&[], NOW_MS).unwrap_err(), ClientError::NoAuthKey);
    assert!(engine.ping(1, NOW_MS, &mut rng).is_none());
    assert!(engine.poll(NOW_MS, &mut rng).is_none());
}

#[test]
fn engine_resends_after_a_salt_rejection() {
    let (mut engine, mut server, mut rng) = engine_and_server();
    server.session_created = true;
    server.reject_next = Some(48);
    server.new_salt = 0x7777;

    let (old, payload) = engine.send(get_config_request(), NOW_MS, &mut rng).unwrap();
    server.handle_raw(&payload);
    let events = deliver(&mut engine, &mut server);
    let new = match &events[0] {
        Incoming::Resend { old_msg_id, new_msg_id, reason } => {
            assert_eq!(*old_msg_id, old);
            assert_ne!(*new_msg_id, old);
            assert_eq!(*reason, "the server salt changed");
            *new_msg_id
        }
        other => panic!("unexpected event {:?}", other),
    };
    // The request is still pending, under a new id.
    assert_eq!(engine.pending(), 1);
    assert!(engine.cancel(old) == false);

    let payload = engine.poll(NOW_MS, &mut rng).expect("the request is sent again");
    server.handle_raw(&payload);
    let events = deliver(&mut engine, &mut server);
    match &events[0] {
        Incoming::RpcResult { req_msg_id, result: Ok(_) } => assert_eq!(*req_msg_id, new),
        other => panic!("unexpected event {:?}", other),
    }
    assert_eq!(engine.pending(), 0);
    // The new salt replaced everything that was known.
    assert_eq!(engine.session().salt_at(NOW), 0x7777);
    assert_eq!(server.requests.len(), 2);
}

#[test]
fn engine_adjusts_its_clock_after_a_bad_message_id() {
    let (mut engine, mut server, mut rng) = engine_and_server();
    server.session_created = true;
    server.reject_next = Some(16);

    let (_old, payload) = engine.send(get_config_request(), NOW_MS, &mut rng).unwrap();
    server.handle_raw(&payload);
    // The answer arrives twelve seconds later: the server's clock is ahead.
    let mut events = Vec::new();
    for payload in server.take_outgoing() {
        events.extend(engine.receive(&payload, NOW_MS + 12_000).unwrap());
    }
    assert!(matches!(events[0], Incoming::Resend { .. }));
    assert_eq!(engine.session().time_difference(), -12);

    // A nonsensical id leaves the clock alone.
    let mut engine = DcConnection::with_auth_key(2, Session::new(1), test_auth_key());
    let _ = engine.send(get_config_request(), NOW_MS, &mut rng).unwrap();
    engine.receive(&[], NOW_MS);
    assert_eq!(engine.session().time_difference(), 0);
}

#[test]
fn engine_gives_up_after_three_resends() {
    let (mut engine, mut server, mut rng) = engine_and_server();
    server.session_created = true;
    server.reject_always = Some(32);

    let (first, mut payload) = engine.send(get_config_request(), NOW_MS, &mut rng).unwrap();
    // Every attempt gets a new id; `current` follows them.
    let mut current = first;
    let mut resends = 0;
    let mut failed = false;
    for _ in 0..6 {
        server.handle_raw(&payload);
        for event in deliver(&mut engine, &mut server) {
            match event {
                Incoming::Resend { old_msg_id, new_msg_id, .. } => {
                    assert_eq!(old_msg_id, current);
                    current = new_msg_id;
                    resends += 1;
                }
                Incoming::Failed { msg_id, code } => {
                    // The attempt that was given up is the last one.
                    assert_eq!(msg_id, current);
                    assert_ne!(msg_id, first);
                    assert_eq!(code, 32);
                    failed = true;
                }
                other => panic!("unexpected event {:?}", other),
            }
        }
        if failed {
            break;
        }
        payload = engine.poll(NOW_MS, &mut rng).expect("a resend");
    }
    assert!(failed);
    assert_eq!(resends, 3);
    assert_eq!(engine.pending(), 0);

    // A rejection that must not be retried fails at once.
    server.reject_always = Some(18);
    let (id, payload) = engine.send(get_config_request(), NOW_MS, &mut rng).unwrap();
    server.handle_raw(&payload);
    let events = deliver(&mut engine, &mut server);
    assert_eq!(events, vec![Incoming::Failed { msg_id: id, code: 18 }]);
    assert_eq!(engine.pending(), 0);
}

#[test]
fn new_session_created_reports_lost_requests() {
    let (mut engine, mut server, mut rng) = engine_and_server();
    server.silent = true;
    server.first_msg_id = Some(i64::MAX);

    let (first, payload) = engine.send(get_config_request(), NOW_MS, &mut rng).unwrap();
    let (second, payload2) = engine.send(get_config_request(), NOW_MS, &mut rng).unwrap();
    server.handle_raw(&payload);
    server.handle_raw(&payload2);
    let events = deliver(&mut engine, &mut server);
    assert_eq!(
        events,
        vec![
            Incoming::Lost { msg_id: first },
            Incoming::Lost { msg_id: second },
            Incoming::NewSessionCreated {
                first_msg_id: i64::MAX,
                unique_id: 0x1122_3344_5566_7788,
                server_salt: 0x0bad_5a17,
            },
        ]
    );
    assert_eq!(engine.pending(), 0);
    // The salt of the new session is used from now on.
    assert_eq!(engine.session().salt_at(NOW), 0x0bad_5a17);
}

#[test]
fn engine_acknowledges_updates() {
    let (mut engine, mut server, mut rng) = engine_and_server();
    server.session_created = true;
    server.extra = Some(to_bytes(&sample_updates()));

    let (_id, payload) = engine.send(get_config_request(), NOW_MS, &mut rng).unwrap();
    server.handle_raw(&payload);
    let events = deliver(&mut engine, &mut server);
    assert_eq!(events.len(), 2);
    let update = match &events[0] {
        Incoming::Update { body } => body.clone(),
        other => panic!("unexpected event {:?}", other),
    };
    assert!(matches!(&events[1], Incoming::RpcResult { result: Ok(_), .. }));
    let parsed = parse_updates(&update).unwrap();
    assert_eq!(parsed.events.len(), 1);
    assert!(matches!(parsed.events[0], UpdateEvent::NewMessage { .. }));

    // Both content related messages are acknowledged, in one container.
    let ack = engine.poll(NOW_MS, &mut rng).expect("an acknowledgement");
    server.handle_raw(&ack);
    assert_eq!(server.acks, server.sent);
    assert_eq!(server.acks.len(), 2);
    assert!(engine.poll(NOW_MS, &mut rng).is_none());
}

#[test]
fn engine_answers_pings() {
    let (mut engine, mut server, mut rng) = engine_and_server();
    server.session_created = true;
    let payload = engine.ping(0x1234, NOW_MS, &mut rng).expect("an auth key");
    server.handle_raw(&payload);
    let events = deliver(&mut engine, &mut server);
    assert_eq!(events, vec![Incoming::Pong { msg_id: server.sent[0], ping_id: 0x1234 }]);
    // A ping is not a request.
    assert!(server.requests.is_empty());
    assert_eq!(engine.pending(), 0);
}

// ---------------------------------------------------------------------------
// The client
// ---------------------------------------------------------------------------

#[test]
fn client_runs_the_key_exchange_and_calls_the_api() {
    let (mut client, server) = loopback_client();
    assert!(client.auth_key().is_none());

    let key = client.ensure_auth_key().unwrap();
    assert_eq!(Some(&key), server.borrow().auth_key.as_ref());
    assert!(!client.is_handshaking());
    assert_eq!(server.borrow().handshakes, 1);
    assert_eq!(server.borrow().inner_dc, 2);
    // A second call does not start another exchange.
    assert_eq!(client.ensure_auth_key().unwrap(), key);
    assert_eq!(server.borrow().handshakes, 1);

    let config = client.get_config().unwrap();
    assert_eq!(config.this_dc, 2);
    assert_eq!(config.message_length_max, 4096);

    // The first request was wrapped in initConnection and invokeWithLayer.
    let first = server.borrow().requests[0].1.clone();
    assert_eq!(&first[..4], &0xc1cd_5ea9u32.to_le_bytes());
    assert!(first.windows(4).any(|w| w == 0xda9b_0d0du32.to_le_bytes()));
    assert_eq!(&first[first.len() - 4..], &ID_GET_CONFIG.to_le_bytes());
    // The second one is sent as it is.
    let sent = client.send_code("+10000000000").unwrap();
    match sent {
        types::auth::SentCode::SentCode(code) => assert_eq!(code.phone_code_hash, "abc123"),
        other => panic!("unexpected answer {:?}", other),
    }
    // auth.sendCode: phone_number, then the credentials of the application.
    let second = server.borrow().requests[1].1.clone();
    assert_eq!(constructor_id(&second), Some(ID_SEND_CODE));
    assert!(second.windows(4).any(|w| w == 12345i32.to_le_bytes()));
    assert!(second.windows(4).any(|w| w == b"hash"));
    assert!(second.windows(12).any(|w| w == b"+10000000000"));

    let authorization = client.sign_in("+10000000000", "abc123", "12345").unwrap();
    match authorization {
        types::auth::Authorization::Authorization(a) => assert_eq!(a.user, sample_user(7)),
        other => panic!("unexpected answer {:?}", other),
    }

    let dialogs = client.get_dialogs(20).unwrap();
    match dialogs {
        types::messages::Dialogs::Dialogs(d) => {
            assert_eq!(d.dialogs, vec![sample_dialog()]);
            assert_eq!(d.messages, vec![sample_message(1, "hello")]);
            assert_eq!(d.users, vec![sample_user(7)]);
        }
        other => panic!("unexpected answer {:?}", other),
    }

    let peer: types::InputPeer = objects::InputPeerUser { user_id: 7, access_hash: 0x1234 }.into();
    let history = client.get_history(peer.clone(), 10).unwrap();
    match history {
        types::messages::Messages::Messages(m) => {
            assert_eq!(m.messages, vec![sample_message(1, "hello")])
        }
        other => panic!("unexpected answer {:?}", other),
    }
    let updates = client.send_message(peer, "hello", 1).unwrap();
    assert_eq!(updates, sample_updates());

    let state = client.get_state().unwrap();
    match state {
        types::updates::State::State(s) => assert_eq!(s.pts, 10),
    }

    // Every answer was acknowledged and nothing is left waiting.
    assert!(!server.borrow().acks.is_empty());
    assert_eq!(client.pending_requests(), 0);
    assert_eq!(server.borrow().requests.len(), 7);
}

#[test]
fn client_reuses_a_stored_auth_key() {
    let key = test_auth_key();
    let mut store = MemoryKeyStore::default();
    store.save(2, &key);

    let (client_end, server_end) = memory_pair();
    let server = Rc::new(RefCell::new(MockServer::with_auth_key(
        Connection::passive(server_end, TransportKind::Abridged),
        ChaChaRng::from_seed([6; 32]),
        key.clone(),
        0x7777_0000_1111,
        0x0bad_5a17,
    )));
    let mut client = client_over(client_end, server.clone(), store);

    // No exchange: the key is already known.
    assert_eq!(client.ensure_auth_key().unwrap(), key);
    assert_eq!(server.borrow().handshakes, 0);
    assert!(client.begin_handshake().is_err());

    let state = client.get_state().unwrap();
    match state {
        types::updates::State::State(s) => assert_eq!(s.pts, 10),
    }
}

#[test]
fn client_reports_rpc_errors() {
    let (mut client, server) = loopback_client();
    client.ensure_auth_key().unwrap();
    server.borrow_mut().responder = flood_responder;

    match client.get_state() {
        Err(ClientError::Rpc(error)) => {
            assert_eq!(error.code, 420);
            assert_eq!(error.kind, RpcErrorKind::FloodWait(5));
        }
        other => panic!("unexpected result {:?}", other),
    }
    // An unknown call is an error too.
    server.borrow_mut().responder = unknown_responder;
    assert!(matches!(client.get_config(), Err(ClientError::Rpc(_))));
    assert_eq!(client.pending_requests(), 0);
}

#[test]
fn client_queues_updates() {
    let (mut client, server) = loopback_client();
    client.ensure_auth_key().unwrap();
    server.borrow_mut().extra = Some(to_bytes(&sample_updates()));

    let state = client.get_state().unwrap();
    match state {
        types::updates::State::State(s) => assert_eq!(s.pts, 10),
    }
    let updates = client.take_updates();
    assert_eq!(updates.len(), 1);
    let parsed = parse_updates(&updates[0]).unwrap();
    assert_eq!(parsed.pts, Some(11));
    assert_eq!(parsed.users, vec![sample_user(7)]);
    assert_eq!(parsed.events.len(), 1);
    assert!(matches!(parsed.events[0], UpdateEvent::NewMessage { .. }));
    assert!(client.take_updates().is_empty());
}

#[test]
fn client_survives_a_salt_rejection() {
    let (mut client, server) = loopback_client();
    client.ensure_auth_key().unwrap();
    server.borrow_mut().reject_next = Some(48);
    server.borrow_mut().new_salt = 0x9999;

    let config = client.get_config().unwrap();
    assert_eq!(config.this_dc, 2);
    // The request was sent twice: once rejected, once with the new salt.
    assert_eq!(server.borrow().requests.len(), 2);
    assert_ne!(server.borrow().requests[0].0, server.borrow().requests[1].0);
    assert_eq!(client.engine().session().salt_at(NOW), 0x9999);
    assert_eq!(client.pending_requests(), 0);
}

#[test]
fn client_reports_dropped_requests() {
    let (mut client, server) = loopback_client();
    client.ensure_auth_key().unwrap();
    server.borrow_mut().silent = true;
    server.borrow_mut().first_msg_id = Some(i64::MAX);

    let id = client.start(&functions::updates::GetState {}).unwrap();
    assert_eq!(client.pending_requests(), 1);
    assert_eq!(
        client.poll_request(id).unwrap_err(),
        ClientError::Protocol("the server dropped the request")
    );
    assert_eq!(client.pending_requests(), 0);
}

#[test]
fn client_answers_pings() {
    let (mut client, server) = loopback_client();
    client.ensure_auth_key().unwrap();

    let ping_id = client.ping().unwrap();
    let events = client.receive_step().unwrap();
    assert!(
        events.iter().any(|event| matches!(event, Incoming::Pong { ping_id: id, .. } if *id == ping_id)),
        "no pong in {:?}",
        events
    );
    // The pong is acknowledged.
    assert!(!server.borrow().acks.is_empty());
}
