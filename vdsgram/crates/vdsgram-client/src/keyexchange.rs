//! The key exchange over a connection.
//!
//! [`KeyExchange`] wraps the sans-IO [`Handshake`] of `vdsgram-mtproto` and
//! adds what a connection needs: unencrypted envelopes with valid message
//! ids, `msgs_ack` for every server message, and a restart when the server
//! answers `dh_gen_retry` or `dh_gen_fail`.

use vdsgram_crypto::Rng;
use vdsgram_mtproto::handshake::{Handshake, HandshakeResult, HandshakeType};
use vdsgram_mtproto::keys::builtin_keys;
use vdsgram_mtproto::message::{decode_unencrypted, encode_unencrypted};
use vdsgram_mtproto::rsa::RsaPublicKey;
use vdsgram_mtproto::tl::MsgsAck;
use vdsgram_mtproto::MtprotoError;
use vdsgram_tl::to_bytes;

use crate::error::ClientError;

/// How often the exchange is restarted before giving up.
pub const MAX_RESTARTS: u32 = 5;

/// What the caller has to do after feeding a server message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExchangeOutput {
    /// Unencrypted messages to send, in order.
    pub send: Vec<Vec<u8>>,
    /// Set once the exchange finished.
    pub result: Option<HandshakeResult>,
}

/// A key exchange in progress.
pub struct KeyExchange {
    dc_id: i32,
    kind: HandshakeType,
    handshake: Handshake,
    last_msg_id: i64,
    started: bool,
    done: bool,
    restarts: u32,
}

impl KeyExchange {
    /// An exchange with the compiled-in server keys. For the test servers
    /// `dc_id` is sent as `10000 + dc_id`, as the protocol requires.
    pub fn new(dc_id: i32, kind: HandshakeType, test_mode: bool) -> Self {
        let inner_dc = if test_mode { 10_000 + dc_id } else { dc_id };
        Self::with_keys(inner_dc, kind, builtin_keys())
    }

    /// An exchange with an explicit list of server keys and an explicit
    /// datacenter id for `p_q_inner_data`.
    pub fn with_keys(dc_id: i32, kind: HandshakeType, keys: Vec<RsaPublicKey>) -> Self {
        KeyExchange {
            dc_id,
            kind,
            handshake: Handshake::new(kind, dc_id, keys),
            last_msg_id: 0,
            started: false,
            done: false,
            restarts: 0,
        }
    }

    pub fn dc_id(&self) -> i32 {
        self.dc_id
    }

    pub fn kind(&self) -> HandshakeType {
        self.kind
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    /// The next message id: the local time in milliseconds scaled by 2^32,
    /// strictly increasing and divisible by four.
    fn next_msg_id(&mut self, now_ms: i64) -> i64 {
        let mut id = (((now_ms as i128) << 32) / 1000) as i64;
        if id <= self.last_msg_id {
            id = self.last_msg_id + 1;
        }
        id = (id + 3) & !3;
        self.last_msg_id = id;
        id
    }

    /// Starts (or restarts) the exchange and returns the unencrypted message
    /// with `req_pq_multi`.
    pub fn start(&mut self, now_ms: i64, rng: &mut dyn Rng) -> Vec<u8> {
        self.started = true;
        let body = self.handshake.begin(rng);
        let msg_id = self.next_msg_id(now_ms);
        encode_unencrypted(msg_id, &body)
    }

    /// Feeds a message from the server.
    pub fn process(
        &mut self,
        data: &[u8],
        now_ms: i64,
        rng: &mut dyn Rng,
    ) -> Result<ExchangeOutput, ClientError> {
        if self.done {
            return Err(ClientError::State("the key exchange already finished"));
        }
        if !self.started {
            return Err(ClientError::State("the key exchange was not started"));
        }
        let (msg_id, body) = decode_unencrypted(data)?;
        let now = now_ms.div_euclid(1000) as i32;
        let output = match self.handshake.process(msg_id, &body, now, rng) {
            Ok(output) => output,
            // The server is fine but does not like this attempt: start over.
            Err(MtprotoError::ServerDhRetry) | Err(MtprotoError::ServerDhFailed) => {
                self.restarts += 1;
                if self.restarts > MAX_RESTARTS {
                    return Err(ClientError::Protocol(
                        "the server keeps rejecting the key exchange",
                    ));
                }
                let request = self.start(now_ms, rng);
                return Ok(ExchangeOutput { send: vec![request], result: None });
            }
            Err(e) => return Err(e.into()),
        };

        let mut send = Vec::new();
        for ack in output.acks {
            let body = to_bytes(&MsgsAck { msg_ids: vec![ack] });
            let id = self.next_msg_id(now_ms);
            send.push(encode_unencrypted(id, &body));
        }
        if let Some(request) = output.request {
            let id = self.next_msg_id(now_ms);
            send.push(encode_unencrypted(id, &request));
        }
        if output.result.is_some() {
            self.done = true;
        }
        Ok(ExchangeOutput { send, result: output.result })
    }
}
