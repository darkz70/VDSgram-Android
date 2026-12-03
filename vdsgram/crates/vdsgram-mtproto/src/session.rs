//! The MTProto session: salts, message ids, sequence numbers, acknowledgements
//! and the packing and unpacking of encrypted payloads.
//!
//! A [`Session`] is the state of one connection. It is sans-IO: the caller
//! supplies the current time and the random bytes, hands the produced payload
//! to the transport and feeds received payloads back in.

use vdsgram_crypto::Rng;
use vdsgram_tl::{to_bytes, TlObject, TlReader};

use crate::error::MtprotoError;
use crate::message::{
    decrypt_message_v2, encode_container, encrypt_message_v2, parse_container, unwrap_gzip,
    AuthKey, IncomingMessage, OutgoingMessage,
};
use crate::tl::{
    constructor_id, BadMsgNotification, BadServerSalt, FutureSalt, FutureSalts, MsgsAck,
    MsgDetailedInfo, MsgNewDetailedInfo, NewSessionCreated, Pong, RpcResult, BAD_MSG_NOTIFICATION,
    BAD_SERVER_SALT, FUTURE_SALTS, MSG_CONTAINER, MSG_DETAILED_INFO, MSG_NEW_DETAILED_INFO,
    NEW_SESSION_CREATED, PONG, RPC_RESULT,
};

/// A decrypted payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecryptedPayload {
    /// Id of the outer message.
    pub msg_id: i64,
    /// Sequence number of the outer message.
    pub seqno: i32,
    /// Salt the server used.
    pub salt: i64,
    /// Session id the server used.
    pub session_id: i64,
    /// The messages: one for a lone message, the inner ones for a container.
    pub messages: Vec<IncomingMessage>,
}

/// A message from the server, classified by its constructor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerEvent {
    /// An answer to one of our requests. `result` is the raw TL object.
    RpcResult { req_msg_id: i64, result: Vec<u8> },
    /// Any other Telegram API object (updates, `rpc_error`, ...).
    Update { constructor: u32, body: Vec<u8> },
    NewSessionCreated { first_msg_id: i64, unique_id: i64, server_salt: i64 },
    Pong { msg_id: i64, ping_id: i64 },
    FutureSalts { req_msg_id: i64, salts: Vec<FutureSalt> },
    BadServerSalt { bad_msg_id: i64, bad_msg_seqno: i32, error_code: i32, new_server_salt: i64 },
    BadMsgNotification { bad_msg_id: i64, bad_msg_seqno: i32, error_code: i32 },
    MsgDetailedInfo { msg_id: i64, answer_msg_id: i64, bytes: i32, status: i32 },
    MsgNewDetailedInfo { answer_msg_id: i64, bytes: i32, status: i32 },
}

/// The state of one MTProto session.
pub struct Session {
    id: i64,
    salts: Vec<FutureSalt>,
    /// The counter behind [`Session::next_seqno`].
    next_seqno: u32,
    last_msg_id: i64,
    /// `server_time - local_time` in seconds.
    time_difference: i32,
    acks: Vec<i64>,
    processed_sessions: Vec<i64>,
}

impl Session {
    pub fn new(id: i64) -> Self {
        Session {
            id,
            salts: Vec::new(),
            next_seqno: 0,
            last_msg_id: 0,
            time_difference: 0,
            acks: Vec::new(),
            processed_sessions: Vec::new(),
        }
    }

    /// A session with a random 64 bit id.
    pub fn with_random_id(rng: &mut dyn Rng) -> Self {
        Self::new(rng.next_u64() as i64)
    }

    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn time_difference(&self) -> i32 {
        self.time_difference
    }

    /// Sets `server_time - local_time` in seconds.
    pub fn set_time_difference(&mut self, seconds: i32) {
        self.time_difference = seconds;
    }

    // -- salts -------------------------------------------------------------

    /// The server's time for a local time in seconds.
    fn server_time(&self, now: i32) -> i32 {
        now.wrapping_add(self.time_difference)
    }

    /// Adds a salt the server announced. A salt whose value is already known
    /// is ignored.
    pub fn add_salt(&mut self, salt: FutureSalt) {
        if self.salts.iter().any(|s| s.salt == salt.salt) {
            return;
        }
        self.salts.push(salt);
        self.salts.sort_by_key(|s| s.valid_since);
    }

    /// Forgets every known salt and uses `salt` for the next 30 minutes.
    /// This is what a `bad_server_salt` answer means: the server's salt
    /// schedule changed, so everything known about it is stale.
    pub fn set_salt(&mut self, salt: i64, now: i32) {
        let since = self.server_time(now);
        self.salts.clear();
        self.salts.push(FutureSalt {
            valid_since: since,
            valid_until: since.wrapping_add(30 * 60),
            salt,
        });
    }

    /// Forgets every known salt.
    pub fn clear_salts(&mut self) {
        self.salts.clear();
    }

    /// Drops the salts that are no longer valid at local time `now`.
    pub fn prune_salts(&mut self, now: i32) {
        let date = self.server_time(now);
        self.salts.retain(|s| s.valid_until >= date);
    }

    /// The salt to send at local time `now` (seconds): the valid salt that
    /// stays valid the longest, or 0 when none is valid.
    pub fn salt_at(&self, now: i32) -> i64 {
        let date = self.server_time(now);
        let mut result = 0;
        let mut longest = 0;
        for s in &self.salts {
            if s.valid_since <= date && s.valid_until > date {
                let remaining = s.valid_until.wrapping_sub(date);
                if longest == 0 || remaining > longest {
                    longest = remaining;
                    result = s.salt;
                }
            }
        }
        result
    }

    // -- ids ---------------------------------------------------------------

    /// The next message id: the server time in milliseconds scaled by 2^32,
    /// strictly increasing and divisible by four.
    pub fn next_message_id(&mut self, now_ms: i64) -> i64 {
        let server_ms = now_ms as i128 + self.time_difference as i128 * 1000;
        let mut id = ((server_ms << 32) / 1000) as i64;
        if id <= self.last_msg_id {
            id = self.last_msg_id + 1;
        }
        id = (id + 3) & !3;
        self.last_msg_id = id;
        id
    }

    /// The next sequence number. Content related messages (requests) get odd
    /// numbers that advance the counter; everything else (acknowledgements,
    /// containers, pings) gets the even number of the current counter value.
    pub fn next_seqno(&mut self, content_related: bool) -> i32 {
        let value = self.next_seqno;
        if content_related {
            self.next_seqno += 1;
        }
        (value * 2 + content_related as u32) as i32
    }

    /// A message that expects an answer: own id, odd sequence number.
    pub fn new_content_message(&mut self, body: Vec<u8>, now_ms: i64) -> OutgoingMessage {
        OutgoingMessage {
            msg_id: self.next_message_id(now_ms),
            seqno: self.next_seqno(true),
            body,
        }
    }

    /// A message that does not expect an answer: own id, even sequence number.
    pub fn new_service_message(&mut self, body: Vec<u8>, now_ms: i64) -> OutgoingMessage {
        OutgoingMessage {
            msg_id: self.next_message_id(now_ms),
            seqno: self.next_seqno(false),
            body,
        }
    }

    // -- acknowledgements --------------------------------------------------

    /// Remembers a server message id that has to be acknowledged.
    pub fn queue_ack(&mut self, msg_id: i64) {
        if !self.acks.contains(&msg_id) {
            self.acks.push(msg_id);
        }
    }

    pub fn pending_acks(&self) -> &[i64] {
        &self.acks
    }

    pub fn take_acks(&mut self) -> Vec<i64> {
        std::mem::take(&mut self.acks)
    }

    // -- packing -----------------------------------------------------------

    fn is_fresh(&self, msg_id: i64, now_ms: i64) -> bool {
        let message_time = (msg_id as i128 * 1000) >> 32;
        let server_now = now_ms as i128 + self.time_difference as i128 * 1000;
        message_time >= server_now - 30_000 && message_time <= server_now + 25_000
    }

    /// Encrypts `messages` for the server.
    ///
    /// A single fresh message is sent alone. Everything else goes into a
    /// container: several messages, a message with a stale id, or any payload
    /// that carries pending acknowledgements (as a `msgs_ack` message).
    pub fn pack(
        &mut self,
        auth_key: &AuthKey,
        messages: Vec<OutgoingMessage>,
        now_ms: i64,
        rng: &mut dyn Rng,
    ) -> Vec<u8> {
        let now = now_ms.div_euclid(1000) as i32;
        self.prune_salts(now);
        let salt = self.salt_at(now);
        let single_fresh = messages.len() == 1
            && self.acks.is_empty()
            && self.is_fresh(messages[0].msg_id, now_ms);
        if single_fresh {
            let m = &messages[0];
            return encrypt_message_v2(
                auth_key,
                salt,
                self.id,
                m.msg_id,
                m.seqno,
                &m.body,
                rng,
            );
        }

        let acks = self.take_acks();
        let mut items = Vec::with_capacity(messages.len() + 1);
        if !acks.is_empty() {
            items.push(self.new_service_message(to_bytes(&MsgsAck { msg_ids: acks }), now_ms));
        }
        items.extend(messages);
        let body = encode_container(&items);
        let msg_id = self.next_message_id(now_ms);
        let seqno = self.next_seqno(false);
        encrypt_message_v2(auth_key, salt, self.id, msg_id, seqno, &body, rng)
    }

    // -- unpacking ---------------------------------------------------------

    /// Decrypts a payload from the server and returns its messages.
    pub fn unpack(
        &mut self,
        auth_key: &AuthKey,
        data: &[u8],
    ) -> Result<DecryptedPayload, MtprotoError> {
        let plain = decrypt_message_v2(auth_key, data)?;
        let mut messages = if constructor_id(&plain.body) == Some(MSG_CONTAINER) {
            parse_container(&plain.body)?
        } else {
            vec![IncomingMessage {
                msg_id: plain.msg_id,
                seqno: plain.seqno,
                body: plain.body,
            }]
        };
        for m in &mut messages {
            m.body = unwrap_gzip(std::mem::take(&mut m.body))?;
        }
        Ok(DecryptedPayload {
            msg_id: plain.msg_id,
            seqno: plain.seqno,
            salt: plain.salt,
            session_id: plain.session_id,
            messages,
        })
    }

    /// Classifies one server message and applies the session level effects
    /// (new salts, `bad_server_salt`).
    pub fn classify(&mut self, msg: &IncomingMessage, now: i32) -> Result<ServerEvent, MtprotoError> {
        let id = constructor_id(&msg.body)
            .ok_or(MtprotoError::InvalidMessage("message is too short"))?;
        let mut r = TlReader::new(&msg.body);
        match id {
            RPC_RESULT => {
                let result = RpcResult::deserialize(&mut r)?;
                Ok(ServerEvent::RpcResult { req_msg_id: result.req_msg_id, result: result.result })
            }
            NEW_SESSION_CREATED => {
                let n = NewSessionCreated::deserialize(&mut r)?;
                if !self.processed_sessions.contains(&n.unique_id) {
                    if self.processed_sessions.len() >= 100 {
                        self.processed_sessions.remove(0);
                    }
                    self.processed_sessions.push(n.unique_id);
                    let since = self.server_time(now);
                    self.add_salt(FutureSalt {
                        valid_since: since,
                        valid_until: since.wrapping_add(30 * 60),
                        salt: n.server_salt,
                    });
                }
                Ok(ServerEvent::NewSessionCreated {
                    first_msg_id: n.first_msg_id,
                    unique_id: n.unique_id,
                    server_salt: n.server_salt,
                })
            }
            PONG => {
                let p = Pong::deserialize(&mut r)?;
                Ok(ServerEvent::Pong { msg_id: p.msg_id, ping_id: p.ping_id })
            }
            FUTURE_SALTS => {
                let f = FutureSalts::deserialize(&mut r)?;
                for salt in &f.salts {
                    self.add_salt(salt.clone());
                }
                Ok(ServerEvent::FutureSalts { req_msg_id: f.req_msg_id, salts: f.salts })
            }
            BAD_SERVER_SALT => {
                let b = BadServerSalt::deserialize(&mut r)?;
                self.set_salt(b.new_server_salt, now);
                Ok(ServerEvent::BadServerSalt {
                    bad_msg_id: b.bad_msg_id,
                    bad_msg_seqno: b.bad_msg_seqno,
                    error_code: b.error_code,
                    new_server_salt: b.new_server_salt,
                })
            }
            BAD_MSG_NOTIFICATION => {
                let b = BadMsgNotification::deserialize(&mut r)?;
                Ok(ServerEvent::BadMsgNotification {
                    bad_msg_id: b.bad_msg_id,
                    bad_msg_seqno: b.bad_msg_seqno,
                    error_code: b.error_code,
                })
            }
            MSG_DETAILED_INFO => {
                let d = MsgDetailedInfo::deserialize(&mut r)?;
                Ok(ServerEvent::MsgDetailedInfo {
                    msg_id: d.msg_id,
                    answer_msg_id: d.answer_msg_id,
                    bytes: d.bytes,
                    status: d.status,
                })
            }
            MSG_NEW_DETAILED_INFO => {
                let d = MsgNewDetailedInfo::deserialize(&mut r)?;
                Ok(ServerEvent::MsgNewDetailedInfo {
                    answer_msg_id: d.answer_msg_id,
                    bytes: d.bytes,
                    status: d.status,
                })
            }
            _ => Ok(ServerEvent::Update { constructor: id, body: msg.body.clone() }),
        }
    }

    /// Decrypts a payload, queues the acknowledgements its content related
    /// messages need and classifies every message.
    pub fn handle(
        &mut self,
        auth_key: &AuthKey,
        data: &[u8],
        now: i32,
    ) -> Result<(DecryptedPayload, Vec<ServerEvent>), MtprotoError> {
        let payload = self.unpack(auth_key, data)?;
        if payload.seqno & 1 == 1 {
            self.queue_ack(payload.msg_id);
        }
        for m in &payload.messages {
            if m.seqno & 1 == 1 {
                self.queue_ack(m.msg_id);
            }
        }
        let mut events = Vec::with_capacity(payload.messages.len());
        for m in &payload.messages {
            events.push(self.classify(m, now)?);
        }
        Ok((payload, events))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::message::{decrypt_v2, encrypt_v2, Direction};
    use crate::tl::RpcError;
    use vdsgram_crypto::ChaChaRng;

    const NOW_MS: i64 = 1_700_000_000_000;
    const NOW: i32 = 1_700_000_000;

    /// A key whose bytes differ, so that the two directions of the key
    /// derivation stay distinguishable.
    fn auth_key() -> AuthKey {
        let mut key = [0u8; 256];
        for (i, b) in key.iter_mut().enumerate() {
            *b = (i * 7 + 3) as u8;
        }
        AuthKey::new(key)
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    /// Encrypts a message the way the server would.
    fn from_server(
        key: &AuthKey,
        session_id: i64,
        msg_id: i64,
        seqno: i32,
        body: Vec<u8>,
        rng: &mut dyn Rng,
    ) -> Vec<u8> {
        encrypt_v2(key, Direction::ServerToClient, 0x0bad_5a17, session_id, msg_id, seqno, &body, rng)
    }

    /// What the server sees in a payload the client packed: the outer id and
    /// sequence number and the inner messages.
    fn unpack_client_payload(key: &AuthKey, data: &[u8]) -> (i64, i32, Vec<IncomingMessage>) {
        let plain = decrypt_v2(key, Direction::ClientToServer, data).unwrap();
        let messages = if constructor_id(&plain.body) == Some(MSG_CONTAINER) {
            parse_container(&plain.body).unwrap()
        } else {
            vec![IncomingMessage { msg_id: plain.msg_id, seqno: plain.seqno, body: plain.body }]
        };
        (plain.msg_id, plain.seqno, messages)
    }

    #[test]
    fn seqno_numbering() {
        let mut s = Session::new(1);
        assert_eq!(s.next_seqno(false), 0);
        assert_eq!(s.next_seqno(true), 1);
        assert_eq!(s.next_seqno(false), 2);
        assert_eq!(s.next_seqno(true), 3);
        assert_eq!(s.next_seqno(true), 5);
        assert_eq!(s.next_seqno(false), 6);
    }

    #[test]
    fn message_ids_encode_time_and_stay_aligned() {
        let mut s = Session::new(1);
        let a = s.next_message_id(NOW_MS);
        let b = s.next_message_id(NOW_MS);
        let c = s.next_message_id(NOW_MS + 1000);
        assert_eq!(a % 4, 0);
        assert_eq!(b % 4, 0);
        assert_eq!(c % 4, 0);
        assert!(b > a);
        assert!(c > b);
        let ms = (a as i128 * 1000) >> 32;
        assert!((ms - NOW_MS as i128).abs() <= 1, "id encodes {} ms", ms);
        // A far future clock cannot overflow.
        let d = s.next_message_id(i64::MAX / 4);
        assert!(d > c);
        assert_eq!(d % 4, 0);
        // The server time offset is applied.
        let mut s = Session::new(1);
        s.set_time_difference(10);
        let shifted = s.next_message_id(NOW_MS);
        assert!(shifted > a);
        assert_eq!(s.time_difference(), 10);
    }

    #[test]
    fn salt_selection() {
        let mut s = Session::new(1);
        assert_eq!(s.salt_at(100), 0);
        s.add_salt(FutureSalt { valid_since: 100, valid_until: 200, salt: 11 });
        assert_eq!(s.salt_at(99), 0);
        assert_eq!(s.salt_at(100), 11);
        assert_eq!(s.salt_at(199), 11);
        assert_eq!(s.salt_at(200), 0);
        s.add_salt(FutureSalt { valid_since: 300, valid_until: 400, salt: 22 });
        assert_eq!(s.salt_at(150), 11);
        assert_eq!(s.salt_at(250), 0);
        assert_eq!(s.salt_at(350), 22);
        // Overlapping salts: the one that stays valid the longest wins.
        s.add_salt(FutureSalt { valid_since: 180, valid_until: 320, salt: 33 });
        assert_eq!(s.salt_at(150), 11);
        assert_eq!(s.salt_at(190), 33);
        assert_eq!(s.salt_at(210), 33);
        assert_eq!(s.salt_at(310), 22);
        assert_eq!(s.salt_at(350), 22);
        // The same salt value is not stored twice.
        s.add_salt(FutureSalt { valid_since: 500, valid_until: 600, salt: 33 });
        assert_eq!(s.salt_at(550), 0);
        // Expired salts are pruned.
        s.prune_salts(401);
        assert_eq!(s.salt_at(550), 0);
        s.set_salt(-5, 1000);
        assert_eq!(s.salt_at(999), 0);
        assert_eq!(s.salt_at(1000), -5);
        assert_eq!(s.salt_at(2799), -5);
        assert_eq!(s.salt_at(2800), 0);
        s.clear_salts();
        assert_eq!(s.salt_at(1000), 0);
        // Validity is judged by the server's time.
        let mut s = Session::new(1);
        s.set_time_difference(10);
        s.add_salt(FutureSalt { valid_since: 110, valid_until: 200, salt: 7 });
        assert_eq!(s.salt_at(99), 0);
        assert_eq!(s.salt_at(100), 7);
        s.set_salt(8, 300);
        assert_eq!(s.salt_at(300), 8);
    }

    #[test]
    fn single_message_round_trip() {
        let key = auth_key();
        let mut rng = ChaChaRng::from_seed([31; 32]);
        let mut s = Session::new(0x1234);
        let m = s.new_content_message(b"hello".to_vec(), NOW_MS);
        assert_eq!(m.seqno, 1);
        let payload = s.pack(&key, vec![m.clone()], NOW_MS, &mut rng);

        let (msg_id, seqno, messages) = unpack_client_payload(&key, &payload);
        assert_eq!(msg_id, m.msg_id);
        assert_eq!(seqno, 1);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].msg_id, m.msg_id);
        assert_eq!(messages[0].seqno, 1);
        assert_eq!(messages[0].body, b"hello");

        // The client never accepts its own outgoing payload as an incoming
        // one, and another key cannot open it either.
        assert!(s.unpack(&key, &payload).is_err());
        assert!(decrypt_v2(&AuthKey::new([8u8; 256]), Direction::ClientToServer, &payload).is_err());
    }

    #[test]
    fn container_carries_messages_and_acks() {
        let key = auth_key();
        let mut rng = ChaChaRng::from_seed([32; 32]);
        let mut s = Session::new(7);
        s.queue_ack(100);
        s.queue_ack(200);
        s.queue_ack(100);
        assert_eq!(s.pending_acks(), &[100, 200]);

        let m1 = s.new_content_message(vec![1, 2, 3], NOW_MS);
        let m2 = s.new_content_message(vec![4, 5], NOW_MS);
        assert_eq!((m1.seqno, m2.seqno), (1, 3));
        let payload = s.pack(&key, vec![m1.clone(), m2.clone()], NOW_MS, &mut rng);
        assert!(s.pending_acks().is_empty());

        let (outer_id, outer_seqno, messages) = unpack_client_payload(&key, &payload);
        assert_eq!(outer_seqno % 2, 0, "a container is not content related");
        assert_ne!(outer_id, m1.msg_id);
        assert_eq!(messages.len(), 3);
        assert_eq!(constructor_id(&messages[0].body), Some(crate::tl::MSGS_ACK));
        let ack = MsgsAck::deserialize(&mut TlReader::new(&messages[0].body)).unwrap();
        assert_eq!(ack.msg_ids, vec![100, 200]);
        assert_eq!(messages[0].seqno % 2, 0);
        // Inner bodies keep their padding to a multiple of four bytes.
        assert_eq!(messages[1].msg_id, m1.msg_id);
        assert_eq!(messages[1].body, vec![1, 2, 3, 0]);
        assert_eq!(messages[2].msg_id, m2.msg_id);
        assert_eq!(messages[2].body, vec![4, 5, 0, 0]);
    }

    #[test]
    fn stale_message_is_wrapped_in_a_container() {
        let key = auth_key();
        let mut rng = ChaChaRng::from_seed([33; 32]);
        let mut s = Session::new(7);
        let m = s.new_content_message(b"late".to_vec(), NOW_MS);
        // A minute later the id is too old to be sent alone.
        let payload = s.pack(&key, vec![m.clone()], NOW_MS + 60_000, &mut rng);
        let (outer_id, _, messages) = unpack_client_payload(&key, &payload);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].msg_id, m.msg_id);
        assert_ne!(outer_id, m.msg_id);
    }

    #[test]
    fn handle_classifies_messages_and_queues_acks() {
        let key = auth_key();
        let mut rng = ChaChaRng::from_seed([34; 32]);
        let mut s = Session::new(9);
        let mut next_id = 0x6543_210f_0000_0000i64;
        let mut id = || {
            next_id += 4;
            next_id
        };

        // rpc_result: content related, acknowledged.
        let result = to_bytes(&Pong { msg_id: 5, ping_id: 6 });
        let rpc = to_bytes(&RpcResult { req_msg_id: 42, result: result.clone() });
        let data = from_server(&key, 9, id(), 1, rpc, &mut rng);
        let (payload, events) = s.handle(&key, &data, NOW).unwrap();
        assert_eq!(events, vec![ServerEvent::RpcResult { req_msg_id: 42, result: result.clone() }]);
        assert_eq!(payload.salt, 0x0bad_5a17);
        assert_eq!(s.take_acks(), vec![payload.msg_id]);

        // pong: not content related, not acknowledged.
        let data = from_server(&key, 9, id(), 2, to_bytes(&Pong { msg_id: 77, ping_id: -8 }), &mut rng);
        let (_, events) = s.handle(&key, &data, NOW).unwrap();
        assert_eq!(events, vec![ServerEvent::Pong { msg_id: 77, ping_id: -8 }]);
        assert!(s.pending_acks().is_empty());

        // new_session_created: adopts the salt, once per unique id.
        let created = NewSessionCreated { first_msg_id: 1, unique_id: 0xabc, server_salt: 0x1111 };
        let data = from_server(&key, 9, id(), 3, to_bytes(&created), &mut rng);
        let (_, events) = s.handle(&key, &data, NOW).unwrap();
        assert_eq!(
            events,
            vec![ServerEvent::NewSessionCreated {
                first_msg_id: 1,
                unique_id: 0xabc,
                server_salt: 0x1111
            }]
        );
        assert_eq!(s.salt_at(NOW), 0x1111);
        let again = NewSessionCreated { first_msg_id: 1, unique_id: 0xabc, server_salt: 0x2222 };
        let data = from_server(&key, 9, id(), 5, to_bytes(&again), &mut rng);
        s.handle(&key, &data, NOW).unwrap();
        assert_eq!(s.salt_at(NOW), 0x1111, "a duplicate must not change the salt");

        // future_salts
        let salts = FutureSalts {
            req_msg_id: 12,
            now: NOW,
            salts: vec![FutureSalt {
                valid_since: NOW + 1900,
                valid_until: NOW + 2000,
                salt: 0x3333,
            }],
        };
        let data = from_server(&key, 9, id(), 0, to_bytes(&salts), &mut rng);
        let (_, events) = s.handle(&key, &data, NOW).unwrap();
        assert_eq!(
            events,
            vec![ServerEvent::FutureSalts { req_msg_id: 12, salts: salts.salts.clone() }]
        );
        assert_eq!(s.salt_at(NOW + 1950), 0x3333);
        assert_eq!(s.salt_at(NOW), 0x1111);

        // bad_server_salt switches immediately.
        let bad = BadServerSalt {
            bad_msg_id: 1,
            bad_msg_seqno: 2,
            error_code: 48,
            new_server_salt: 0x4444,
        };
        let data = from_server(&key, 9, id(), 0, to_bytes(&bad), &mut rng);
        let (_, events) = s.handle(&key, &data, NOW).unwrap();
        assert_eq!(
            events,
            vec![ServerEvent::BadServerSalt {
                bad_msg_id: 1,
                bad_msg_seqno: 2,
                error_code: 48,
                new_server_salt: 0x4444
            }]
        );
        assert_eq!(s.salt_at(NOW), 0x4444);
        assert_eq!(s.salt_at(NOW + 1950), 0, "stale salts were dropped");

        // bad_msg_notification
        let bad = BadMsgNotification { bad_msg_id: 3, bad_msg_seqno: 4, error_code: 16 };
        let data = from_server(&key, 9, id(), 0, to_bytes(&bad), &mut rng);
        let (_, events) = s.handle(&key, &data, NOW).unwrap();
        assert_eq!(
            events,
            vec![ServerEvent::BadMsgNotification { bad_msg_id: 3, bad_msg_seqno: 4, error_code: 16 }]
        );

        // detailed info
        let info = MsgDetailedInfo { msg_id: 1, answer_msg_id: 2, bytes: 3, status: 4 };
        let data = from_server(&key, 9, id(), 0, to_bytes(&info), &mut rng);
        let (_, events) = s.handle(&key, &data, NOW).unwrap();
        assert_eq!(
            events,
            vec![ServerEvent::MsgDetailedInfo {
                msg_id: 1,
                answer_msg_id: 2,
                bytes: 3,
                status: 4
            }]
        );
        let info = MsgNewDetailedInfo { answer_msg_id: 2, bytes: 3, status: 4 };
        let data = from_server(&key, 9, id(), 0, to_bytes(&info), &mut rng);
        let (_, events) = s.handle(&key, &data, NOW).unwrap();
        assert_eq!(
            events,
            vec![ServerEvent::MsgNewDetailedInfo { answer_msg_id: 2, bytes: 3, status: 4 }]
        );

        // Anything else is an update with its raw body.
        let body = to_bytes(&RpcError { error_code: 400, error_message: "NOPE".into() });
        let data = from_server(&key, 9, id(), 7, body.clone(), &mut rng);
        let (payload, events) = s.handle(&key, &data, NOW).unwrap();
        assert_eq!(
            events,
            vec![ServerEvent::Update { constructor: crate::tl::RPC_ERROR, body }]
        );
        // The three content related messages since the last check.
        let acks = s.take_acks();
        assert_eq!(acks.len(), 3);
        assert_eq!(acks[2], payload.msg_id);

        // Garbage that still decrypts is reported, not accepted.
        let data = from_server(&key, 9, id(), 0, vec![1, 2], &mut rng);
        assert!(s.handle(&key, &data, NOW).is_err());
    }

    #[test]
    fn gzip_packed_container_is_unpacked() {
        let key = auth_key();
        let mut rng = ChaChaRng::from_seed([35; 32]);
        let mut s = Session::new(3);
        let packed = unhex("a1cf7230241f8b08000000000002ff3b5a5c6ed2519e16ea62ac24f8ef3f040000055d49eb14000000000000");
        let inner = OutgoingMessage { msg_id: 0x6543_210f_0000_0100, seqno: 9, body: packed };
        let container = encode_container(&[inner]);
        let data = from_server(&key, 3, 0x6543_210f_0000_0104, 0, container, &mut rng);
        let (payload, events) = s.handle(&key, &data, NOW).unwrap();
        assert_eq!(payload.messages.len(), 1);
        assert_eq!(events, vec![ServerEvent::Pong { msg_id: 0x1122_3344_5566_7788, ping_id: -2 }]);
        // The inner content related message is acknowledged.
        assert_eq!(s.take_acks(), vec![0x6543_210f_0000_0100]);
    }
}
