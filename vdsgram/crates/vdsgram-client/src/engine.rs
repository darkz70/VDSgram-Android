//! One connection to a datacenter, without any I/O.
//!
//! [`DcConnection`] owns the MTProto [`Session`] and the auth key, keeps
//! track of the requests that wait for an answer and turns the events of the
//! session layer into [`Incoming`] values:
//!
//! * an answer (`rpc_result`, possibly an `rpc_error` or a gzip packed
//!   object) completes the request it belongs to;
//! * `bad_msg_notification` and `bad_server_salt` make the engine resend the
//!   rejected request (up to [`MAX_RESENDS`] times) with a fresh message id,
//!   sequence number and salt;
//! * `new_session_created` tells which older requests the server dropped.
//!
//! Nothing here reads a clock or a socket: the caller passes the time and
//! the random source, and hands the produced payloads to the transport.

use std::collections::BTreeMap;

use vdsgram_crypto::Rng;
use vdsgram_mtproto::message::{unwrap_gzip, AuthKey, OutgoingMessage};
use vdsgram_mtproto::session::{ServerEvent, Session};
use vdsgram_mtproto::tl::{
    constructor_id, FutureSalt, PingDelayDisconnect, RpcError as TlRpcError, RPC_ERROR,
};
use vdsgram_tl::{to_bytes, TlObject, TlReader};

use crate::error::{ClientError, RpcError};

/// How often a rejected request is sent again.
pub const MAX_RESENDS: u32 = 3;

/// `bad_msg_notification` error codes that mean "resend the message".
pub fn is_retryable(code: i32) -> bool {
    matches!(code, 16 | 17 | 19 | 20 | 32 | 33 | 48)
}

fn rejection_reason(code: i32) -> &'static str {
    match code {
        16 | 17 | 19 | 20 => "the message id is out of range",
        32 | 33 => "the sequence number is out of range",
        48 => "the server salt changed",
        _ => "the server rejected the message",
    }
}

#[derive(Clone, Debug)]
struct Pending {
    message: OutgoingMessage,
    /// How often the request was already resent.
    attempts: u32,
}

/// Something the server sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Incoming {
    /// The answer to a request: the raw TL object, or the `rpc_error`.
    RpcResult { req_msg_id: i64, result: Result<Vec<u8>, RpcError> },
    /// A Telegram API object that is not an answer (updates, for example).
    Update { body: Vec<u8> },
    NewSessionCreated { first_msg_id: i64, unique_id: i64, server_salt: i64 },
    Pong { msg_id: i64, ping_id: i64 },
    FutureSalts { req_msg_id: i64, salts: Vec<FutureSalt> },
    /// A request was rejected and is being sent again.
    Resend { old_msg_id: i64, new_msg_id: i64, reason: &'static str },
    /// The server dropped a request when it created a new session.
    Lost { msg_id: i64 },
    /// A request was rejected too often and will not be sent again.
    Failed { msg_id: i64, code: i32 },
}

/// Turns the body of an `rpc_result` into the answer or the error it holds.
fn decode_result(result: Vec<u8>) -> Result<Vec<u8>, RpcError> {
    let malformed = || RpcError::new(0, "MALFORMED_RESULT");
    let result = unwrap_gzip(result).map_err(|_| malformed())?;
    if constructor_id(&result) != Some(RPC_ERROR) {
        return Ok(result);
    }
    let mut reader = TlReader::new(&result);
    match TlRpcError::deserialize(&mut reader) {
        Ok(error) => Err(RpcError::new(error.error_code, error.error_message)),
        Err(_) => Err(malformed()),
    }
}

/// The state of one connection to a datacenter.
pub struct DcConnection {
    dc_id: i32,
    session: Session,
    auth_key: Option<AuthKey>,
    pending: BTreeMap<i64, Pending>,
    /// Message ids of the requests that have to be sent again.
    resend: Vec<i64>,
}

impl DcConnection {
    pub fn new(dc_id: i32, session_id: i64) -> Self {
        DcConnection {
            dc_id,
            session: Session::new(session_id),
            auth_key: None,
            pending: BTreeMap::new(),
            resend: Vec::new(),
        }
    }

    /// A connection that already knows its auth key.
    pub fn with_auth_key(dc_id: i32, session: Session, key: AuthKey) -> Self {
        let mut connection = Self::new(dc_id, session.id());
        connection.auth_key = Some(key);
        connection
    }

    pub fn dc_id(&self) -> i32 {
        self.dc_id
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    pub fn auth_key(&self) -> Option<&AuthKey> {
        self.auth_key.as_ref()
    }

    /// Installs the auth key of a finished key exchange.
    pub fn set_auth_key(
        &mut self,
        key: AuthKey,
        salt: Option<FutureSalt>,
        time_difference: Option<i32>,
    ) {
        self.auth_key = Some(key);
        self.pending.clear();
        self.resend.clear();
        if let Some(seconds) = time_difference {
            self.session.set_time_difference(seconds);
        }
        self.session.clear_salts();
        if let Some(salt) = salt {
            self.session.add_salt(salt);
        }
    }

    /// The number of requests that wait for an answer.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Sends a request. Returns its message id and the payload to write.
    pub fn send(
        &mut self,
        body: Vec<u8>,
        now_ms: i64,
        rng: &mut dyn Rng,
    ) -> Result<(i64, Vec<u8>), ClientError> {
        let key = self.auth_key.clone().ok_or(ClientError::NoAuthKey)?;
        let message = self.session.new_content_message(body, now_ms);
        let msg_id = message.msg_id;
        let payload = self.session.pack(&key, vec![message.clone()], now_ms, rng);
        self.pending.insert(msg_id, Pending { message, attempts: 0 });
        Ok((msg_id, payload))
    }

    /// Sends `ping_delay_disconnect`; the server answers with `pong`.
    pub fn ping(&mut self, ping_id: i64, now_ms: i64, rng: &mut dyn Rng) -> Option<Vec<u8>> {
        let key = self.auth_key.clone()?;
        let body = to_bytes(&PingDelayDisconnect { ping_id, disconnect_delay: 75 });
        let message = self.session.new_service_message(body, now_ms);
        Some(self.session.pack(&key, vec![message], now_ms, rng))
    }

    /// Forgets a request; returns whether it was still waiting.
    pub fn cancel(&mut self, msg_id: i64) -> bool {
        self.resend.retain(|id| *id != msg_id);
        self.pending.remove(&msg_id).is_some()
    }

    /// Feeds a payload from the server.
    pub fn receive(&mut self, data: &[u8], now_ms: i64) -> Result<Vec<Incoming>, ClientError> {
        let key = self.auth_key.clone().ok_or(ClientError::NoAuthKey)?;
        let now = now_ms.div_euclid(1000) as i32;
        let (_payload, events) = self.session.handle(&key, data, now)?;
        let mut out = Vec::with_capacity(events.len());
        for event in events {
            match event {
                ServerEvent::RpcResult { req_msg_id, result } => {
                    self.pending.remove(&req_msg_id);
                    out.push(Incoming::RpcResult { req_msg_id, result: decode_result(result) });
                }
                ServerEvent::Update { body, .. } => out.push(Incoming::Update { body }),
                ServerEvent::NewSessionCreated { first_msg_id, unique_id, server_salt } => {
                    // The server forgot everything that was sent before the
                    // first message of the new session.
                    let lost: Vec<i64> =
                        self.pending.range(..first_msg_id).map(|(id, _)| *id).collect();
                    for id in lost {
                        self.pending.remove(&id);
                        self.resend.retain(|pending| *pending != id);
                        out.push(Incoming::Lost { msg_id: id });
                    }
                    out.push(Incoming::NewSessionCreated { first_msg_id, unique_id, server_salt });
                }
                ServerEvent::BadMsgNotification { bad_msg_id, error_code, .. } => {
                    self.reject(bad_msg_id, error_code, now_ms, &mut out)
                }
                ServerEvent::BadServerSalt { bad_msg_id, .. } => {
                    self.reject(bad_msg_id, 48, now_ms, &mut out)
                }
                ServerEvent::Pong { msg_id, ping_id } => out.push(Incoming::Pong { msg_id, ping_id }),
                ServerEvent::FutureSalts { req_msg_id, salts } => {
                    out.push(Incoming::FutureSalts { req_msg_id, salts })
                }
                ServerEvent::MsgDetailedInfo { .. } | ServerEvent::MsgNewDetailedInfo { .. } => {}
            }
        }
        Ok(out)
    }

    /// A rejected request: send it again or give up.
    fn reject(&mut self, bad_msg_id: i64, code: i32, now_ms: i64, out: &mut Vec<Incoming>) {
        let pending = match self.pending.remove(&bad_msg_id) {
            Some(pending) => pending,
            None => return,
        };
        if !is_retryable(code) || pending.attempts >= MAX_RESENDS {
            out.push(Incoming::Failed { msg_id: bad_msg_id, code });
            return;
        }
        if matches!(code, 16 | 17 | 19 | 20) {
            self.adjust_clock(bad_msg_id, now_ms);
        }
        let message = self.session.new_content_message(pending.message.body, now_ms);
        let new_msg_id = message.msg_id;
        self.pending.insert(new_msg_id, Pending { message, attempts: pending.attempts + 1 });
        self.resend.push(new_msg_id);
        out.push(Incoming::Resend {
            old_msg_id: bad_msg_id,
            new_msg_id,
            reason: rejection_reason(code),
        });
    }

    /// The server rejected a message id: trust its clock from now on.
    fn adjust_clock(&mut self, bad_msg_id: i64, now_ms: i64) {
        let message_time = ((bad_msg_id as i128) * 1000) >> 32;
        let difference = (message_time - now_ms as i128) / 1000;
        // A nonsensical id must not move the clock by years.
        if (-86_400..=86_400).contains(&difference) {
            self.session.set_time_difference(difference as i32);
        }
    }

    /// The next payload to send without a new request: resent requests
    /// first, then pending acknowledgements.
    pub fn poll(&mut self, now_ms: i64, rng: &mut dyn Rng) -> Option<Vec<u8>> {
        let key = self.auth_key.clone()?;
        if !self.resend.is_empty() {
            let ids = std::mem::take(&mut self.resend);
            let messages: Vec<OutgoingMessage> = ids
                .iter()
                .filter_map(|id| self.pending.get(id).map(|p| p.message.clone()))
                .collect();
            if !messages.is_empty() {
                return Some(self.session.pack(&key, messages, now_ms, rng));
            }
        }
        if !self.session.pending_acks().is_empty() {
            // `pack` wraps the acknowledgement in a container.
            return Some(self.session.pack(&key, Vec::new(), now_ms, rng));
        }
        None
    }
}
