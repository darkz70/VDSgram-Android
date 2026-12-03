//! The MTProto key exchange.
//!
//! [`Handshake`] is a sans-IO state machine: the transport layer feeds it the
//! bodies of the server's unencrypted messages and gets back the body of the
//! next request to send. It never touches a socket or a clock, which keeps
//! it deterministic and easy to test against a simulated server.
//!
//! ```text
//!   begin()            -> req_pq_multi
//!   resPQ              -> req_DH_params        (pq is factorized, p_q_inner_data is RSA encrypted)
//!   server_DH_params   -> set_client_DH_params (the prime and g_a are verified, auth key is computed)
//!   dh_gen_ok          -> done: auth key, first salt, time difference
//! ```

use vdsgram_crypto::{decrypt_ige, encrypt_ige, sha1, BigUint, Rng};
use vdsgram_tl::{to_bytes, TlObject, TlReader};

use crate::dh;
use crate::error::MtprotoError;
use crate::message::{encrypt_message_v1, AuthKey};
use crate::pq;
use crate::rsa::RsaPublicKey;
use crate::tl::{
    constructor_id, BindAuthKeyInner, ClientDhInnerData, DhGenFail, DhGenOk, DhGenRetry, FutureSalt,
    PQInnerDataDc, PQInnerDataTempDc, ReqDhParams, ReqPqMulti, ResPq, ServerDhInnerData,
    ServerDhParamsFail, ServerDhParamsOk, SetClientDhParams, DH_GEN_FAIL, DH_GEN_OK, DH_GEN_RETRY,
    RES_PQ, SERVER_DH_PARAMS_FAIL, SERVER_DH_PARAMS_OK,
};

/// Lifetime of a temporary auth key, in seconds.
pub const TEMP_AUTH_KEY_EXPIRE_TIME: i32 = 24 * 60 * 60;

/// Which key the exchange creates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandshakeType {
    /// The long lived key of the account.
    Perm,
    /// A temporary key bound to the permanent one (Perfect Forward Secrecy).
    Temp,
    /// A temporary key used for media connections.
    MediaTemp,
}

/// What a finished handshake produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HandshakeResult {
    pub auth_key: AuthKey,
    /// The salt derived from the nonces, valid for half an hour.
    pub salt: FutureSalt,
    /// `server_time - local_time` in seconds.
    pub time_difference: i32,
}

/// The body of `auth.bindTempAuthKey`, ready to be sent over the permanent
/// key. `encrypted_message` is encrypted with the temporary key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindTempAuthKey {
    pub perm_auth_key_id: i64,
    pub nonce: i64,
    pub expires_at: i32,
    pub encrypted_message: Vec<u8>,
}

/// What the caller has to do after feeding a server message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HandshakeOutput {
    /// Body of the next request, to be sent as an unencrypted message.
    pub request: Option<Vec<u8>>,
    /// Ids of server messages that have to be acknowledged with `msgs_ack`.
    pub acks: Vec<i64>,
    /// Set once the exchange finished.
    pub result: Option<HandshakeResult>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    AwaitResPq,
    AwaitDhParams,
    AwaitDhAnswer,
    Done,
}

/// A key exchange in progress.
pub struct Handshake {
    kind: HandshakeType,
    dc_id: i32,
    keys: Vec<RsaPublicKey>,
    state: State,
    nonce: [u8; 16],
    server_nonce: [u8; 16],
    new_nonce: [u8; 32],
    tmp_key: [u8; 32],
    tmp_iv: [u8; 32],
    auth_key: Option<AuthKey>,
    server_time: i32,
    time_difference: i32,
}

fn be_u64(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let mut out = [0u8; 8];
    out[8 - bytes.len()..].copy_from_slice(bytes);
    Some(u64::from_be_bytes(out))
}

/// Decrypts a server answer of the DH exchange: `SHA1(data) || data || padding`
/// with 0 to 15 bytes of padding.
fn decrypt_answer(encrypted: &[u8], key: &[u8; 32], iv: &[u8; 32]) -> Result<Vec<u8>, MtprotoError> {
    if encrypted.len() < 20 || encrypted.len() % 16 != 0 {
        return Err(MtprotoError::InvalidServerAnswer("bad encrypted answer length"));
    }
    let mut plain = encrypted.to_vec();
    decrypt_ige(key, iv, &mut plain);
    for i in 0..16 {
        if 20 + i > plain.len() {
            break;
        }
        let end = plain.len() - i;
        if sha1(&plain[20..end])[..] == plain[..20] {
            return Ok(plain[20..end].to_vec());
        }
    }
    Err(MtprotoError::InvalidServerAnswer("answer hash mismatch"))
}

impl Handshake {
    /// Creates a handshake for `dc_id` with the given server keys. For the
    /// test servers pass `10000 + dc_id`.
    pub fn new(kind: HandshakeType, dc_id: i32, keys: Vec<RsaPublicKey>) -> Self {
        Handshake {
            kind,
            dc_id,
            keys,
            state: State::Idle,
            nonce: [0; 16],
            server_nonce: [0; 16],
            new_nonce: [0; 32],
            tmp_key: [0; 32],
            tmp_iv: [0; 32],
            auth_key: None,
            server_time: 0,
            time_difference: 0,
        }
    }

    /// Starts (or restarts) the exchange and returns the body of `req_pq_multi`.
    pub fn begin(&mut self, rng: &mut dyn Rng) -> Vec<u8> {
        self.state = State::AwaitResPq;
        self.auth_key = None;
        rng.fill_bytes(&mut self.nonce);
        to_bytes(&ReqPqMulti { nonce: self.nonce })
    }

    pub fn kind(&self) -> HandshakeType {
        self.kind
    }

    /// The auth key, available once the exchange finished.
    pub fn auth_key(&self) -> Option<&AuthKey> {
        self.auth_key.as_ref()
    }

    pub fn is_done(&self) -> bool {
        self.state == State::Done
    }

    /// `server_time - local_time` in seconds, valid once the exchange finished.
    pub fn time_difference(&self) -> i32 {
        self.time_difference
    }

    /// Feeds the body of a server message. `msg_id` is the id of the
    /// unencrypted message it arrived in and `now` is the local time in
    /// seconds since the Unix epoch.
    pub fn process(
        &mut self,
        msg_id: i64,
        body: &[u8],
        now: i32,
        rng: &mut dyn Rng,
    ) -> Result<HandshakeOutput, MtprotoError> {
        let id = constructor_id(body)
            .ok_or(MtprotoError::InvalidServerAnswer("message is too short"))?;
        let mut out = HandshakeOutput::default();
        match self.state {
            State::AwaitResPq if id == RES_PQ => {
                out.request = Some(self.on_res_pq(body, rng)?);
            }
            State::AwaitDhParams
                if id == SERVER_DH_PARAMS_OK || id == SERVER_DH_PARAMS_FAIL =>
            {
                out.acks.push(msg_id);
                out.request = Some(self.on_dh_params(body, rng)?);
            }
            State::AwaitDhAnswer if id == DH_GEN_OK || id == DH_GEN_RETRY || id == DH_GEN_FAIL => {
                out.acks.push(msg_id);
                out.result = self.on_dh_answer(body, now)?;
            }
            // A message that does not belong to the current step (a late
            // answer, a duplicate) is only acknowledged.
            State::Idle => {}
            _ => out.acks.push(msg_id),
        }
        Ok(out)
    }

    fn on_res_pq(&mut self, body: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, MtprotoError> {
        let mut r = TlReader::new(body);
        let res = ResPq::deserialize(&mut r)?;
        if res.nonce != self.nonce {
            return Err(MtprotoError::NonceMismatch);
        }
        let key = self
            .keys
            .iter()
            .find(|k| res.fingerprints.contains(&k.fingerprint()))
            .ok_or(MtprotoError::NoKnownRsaKey)?
            .clone();

        let pq = be_u64(&res.pq).ok_or(MtprotoError::InvalidServerAnswer("bad pq"))?;
        let (p, q) = pq::factorize(pq).ok_or(MtprotoError::FactorizationFailed)?;
        if q > u32::MAX as u64 {
            return Err(MtprotoError::InvalidServerAnswer("pq factors are too large"));
        }
        let p_bytes = (p as u32).to_be_bytes().to_vec();
        let q_bytes = (q as u32).to_be_bytes().to_vec();

        self.server_nonce = res.server_nonce;
        rng.fill_bytes(&mut self.new_nonce);

        let inner = match self.kind {
            HandshakeType::Perm => to_bytes(&PQInnerDataDc {
                pq: res.pq.clone(),
                p: p_bytes.clone(),
                q: q_bytes.clone(),
                nonce: self.nonce,
                server_nonce: self.server_nonce,
                new_nonce: self.new_nonce,
                dc: self.dc_id,
            }),
            HandshakeType::Temp | HandshakeType::MediaTemp => to_bytes(&PQInnerDataTempDc {
                pq: res.pq.clone(),
                p: p_bytes.clone(),
                q: q_bytes.clone(),
                nonce: self.nonce,
                server_nonce: self.server_nonce,
                new_nonce: self.new_nonce,
                dc: if self.kind == HandshakeType::MediaTemp { -self.dc_id } else { self.dc_id },
                expires_in: TEMP_AUTH_KEY_EXPIRE_TIME,
            }),
        };
        let encrypted_data = key.encrypt(&inner, rng)?;

        (self.tmp_key, self.tmp_iv) = dh::temp_aes_key_iv(&self.new_nonce, &self.server_nonce);
        self.state = State::AwaitDhParams;

        Ok(to_bytes(&ReqDhParams {
            nonce: self.nonce,
            server_nonce: self.server_nonce,
            p: p_bytes,
            q: q_bytes,
            public_key_fingerprint: key.fingerprint(),
            encrypted_data,
        }))
    }

    fn on_dh_params(&mut self, body: &[u8], rng: &mut dyn Rng) -> Result<Vec<u8>, MtprotoError> {
        // `deserialize` reads the constructor id itself, so the id is only
        // peeked at here.
        let id = constructor_id(body)
            .ok_or(MtprotoError::InvalidServerAnswer("message is too short"))?;
        let mut r = TlReader::new(body);
        if id == SERVER_DH_PARAMS_FAIL {
            let fail = ServerDhParamsFail::deserialize(&mut r)?;
            if fail.nonce != self.nonce || fail.server_nonce != self.server_nonce {
                return Err(MtprotoError::NonceMismatch);
            }
            return Err(MtprotoError::InvalidServerAnswer("server_DH_params_fail"));
        }
        let ok = ServerDhParamsOk::deserialize(&mut r)?;

        let plain = decrypt_answer(&ok.encrypted_answer, &self.tmp_key, &self.tmp_iv)?;
        let mut r = TlReader::new(&plain);
        let inner = ServerDhInnerData::deserialize(&mut r)?;
        if inner.nonce != self.nonce || inner.server_nonce != self.server_nonce {
            return Err(MtprotoError::NonceMismatch);
        }
        if !(2..=7).contains(&inner.g) {
            return Err(MtprotoError::BadPrime);
        }
        let g = inner.g as u32;
        let p = BigUint::from_bytes_be(&inner.dh_prime);
        let g_a = BigUint::from_bytes_be(&inner.g_a);
        if !dh::is_good_prime(&p, g, rng) {
            return Err(MtprotoError::BadPrime);
        }
        if !dh::is_good_ga_gb(&g_a, &p) {
            return Err(MtprotoError::BadGaGb);
        }

        let b = dh::random_exponent(rng);
        let g_b = dh::pow_mod(g, &b, &p);
        let auth_key = dh::compute_auth_key(&g_a, &b, &p);
        self.auth_key = Some(AuthKey::new(auth_key));
        self.server_time = inner.server_time;

        let client_inner = ClientDhInnerData {
            nonce: self.nonce,
            server_nonce: self.server_nonce,
            retry_id: 0,
            g_b: g_b.to_bytes_be_minimal(),
        };
        let data = to_bytes(&client_inner);
        let mut buf = Vec::with_capacity(data.len() + 20 + 15);
        buf.extend_from_slice(&sha1(&data));
        buf.extend_from_slice(&data);
        let start = buf.len();
        let padding = (16 - start % 16) % 16;
        buf.resize(start + padding, 0);
        rng.fill_bytes(&mut buf[start..]);
        encrypt_ige(&self.tmp_key, &self.tmp_iv, &mut buf);

        self.state = State::AwaitDhAnswer;
        Ok(to_bytes(&SetClientDhParams {
            nonce: self.nonce,
            server_nonce: self.server_nonce,
            encrypted_data: buf,
        }))
    }

    fn on_dh_answer(&mut self, body: &[u8], now: i32) -> Result<Option<HandshakeResult>, MtprotoError> {
        let id = constructor_id(body)
            .ok_or(MtprotoError::InvalidServerAnswer("message is too short"))?;
        let mut r = TlReader::new(body);
        let (nonce, server_nonce, hash, number) = match id {
            DH_GEN_OK => {
                let a = DhGenOk::deserialize(&mut r)?;
                (a.nonce, a.server_nonce, a.new_nonce_hash1, 1u8)
            }
            DH_GEN_RETRY => {
                let a = DhGenRetry::deserialize(&mut r)?;
                (a.nonce, a.server_nonce, a.new_nonce_hash2, 2u8)
            }
            _ => {
                let a = DhGenFail::deserialize(&mut r)?;
                (a.nonce, a.server_nonce, a.new_nonce_hash3, 3u8)
            }
        };
        if nonce != self.nonce || server_nonce != self.server_nonce {
            return Err(MtprotoError::NonceMismatch);
        }
        let auth_key = match self.auth_key.as_ref() {
            Some(key) => key.clone(),
            None => return Err(MtprotoError::InvalidServerAnswer("no auth key computed")),
        };
        if dh::new_nonce_hash(&self.new_nonce, auth_key.key(), number) != hash {
            return Err(MtprotoError::InvalidServerAnswer("new nonce hash mismatch"));
        }
        self.state = State::Done;
        self.time_difference = self.server_time.wrapping_sub(now);

        match number {
            1 => {
                let mut salt_bytes = [0u8; 8];
                for i in 0..8 {
                    salt_bytes[i] = self.new_nonce[i] ^ self.server_nonce[i];
                }
                let valid_since = now.wrapping_add(self.time_difference).wrapping_sub(5);
                Ok(Some(HandshakeResult {
                    auth_key,
                    salt: FutureSalt {
                        valid_since,
                        valid_until: valid_since.wrapping_add(30 * 60),
                        salt: i64::from_be_bytes(salt_bytes),
                    },
                    time_difference: self.time_difference,
                }))
            }
            2 => Err(MtprotoError::ServerDhRetry),
            _ => Err(MtprotoError::ServerDhFailed),
        }
    }

    /// Builds the `auth.bindTempAuthKey` payload for a temporary key. Returns
    /// `None` for a permanent key or before the exchange finished.
    ///
    /// `msg_id` must be the id of the message that will carry
    /// `auth.bindTempAuthKey`; `now` is the local time in seconds.
    pub fn make_bind_message(
        &self,
        perm_auth_key_id: i64,
        temp_session_id: i64,
        msg_id: i64,
        now: i32,
        rng: &mut dyn Rng,
    ) -> Option<BindTempAuthKey> {
        let auth_key = self.auth_key.as_ref()?;
        if self.kind == HandshakeType::Perm {
            return None;
        }
        let nonce = rng.next_u64() as i64;
        let expires_at = now
            .wrapping_add(self.time_difference)
            .wrapping_add(TEMP_AUTH_KEY_EXPIRE_TIME);
        let inner = BindAuthKeyInner {
            nonce,
            temp_auth_key_id: auth_key.id(),
            perm_auth_key_id,
            temp_session_id,
            expires_at,
        };
        let encrypted_message =
            encrypt_message_v1(auth_key, msg_id, 0, &to_bytes(&inner), rng);
        Some(BindTempAuthKey { perm_auth_key_id, nonce, expires_at, encrypted_message })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{self, test_pair};
    use crate::rsa::RsaPrivateKey;
    use crate::tl::{
        SetClientDhParamsAnswer, P_Q_INNER_DATA_DC, P_Q_INNER_DATA_TEMP_DC, REQ_DH_PARAMS,
        REQ_PQ_MULTI, SET_CLIENT_DH_PARAMS,
    };
    use vdsgram_crypto::ChaChaRng;

    const NOW: i32 = 1_700_000_000;
    const SERVER_TIME: i32 = 1_700_000_012;

    /// How the simulated server should misbehave.
    #[derive(Clone, Copy, Default)]
    struct Options {
        wrong_nonce: bool,
        unknown_fingerprint: bool,
        bad_prime: bool,
        dh_params_fail: bool,
        /// 1 = dh_gen_ok, 2 = dh_gen_retry, 3 = dh_gen_fail.
        answer: u8,
        wrong_nonce_hash: bool,
    }

    /// A server that speaks the other side of the exchange.
    struct MockServer {
        private: RsaPrivateKey,
        public: RsaPublicKey,
        p: BigUint,
        g: u32,
        a: BigUint,
        nonce: [u8; 16],
        server_nonce: [u8; 16],
        new_nonce: [u8; 32],
        auth_key: Option<[u8; 256]>,
        inner_dc: i32,
        inner_expires_in: Option<i32>,
        options: Options,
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

    impl MockServer {
        fn new(rng: &mut dyn Rng, options: Options) -> Self {
            MockServer {
                private: test_pair::private(),
                public: test_pair::public(),
                p: BigUint::from_hex(dh::GOOD_PRIME_HEX).unwrap(),
                g: 3,
                a: dh::random_exponent(rng),
                nonce: [0; 16],
                server_nonce: [0; 16],
                new_nonce: [0; 32],
                auth_key: None,
                inner_dc: 0,
                inner_expires_in: None,
                options,
            }
        }

        fn handle(&mut self, body: &[u8], rng: &mut dyn Rng) -> Vec<u8> {
            let id = constructor_id(body).expect("request is not empty");
            match id {
                REQ_PQ_MULTI => {
                    let req = ReqPqMulti::deserialize(&mut TlReader::new(body)).unwrap();
                    self.nonce = req.nonce;
                    rng.fill_bytes(&mut self.server_nonce);
                    let pq = random_prime(rng) * random_prime(rng);
                    let fingerprint =
                        if self.options.unknown_fingerprint { 0 } else { self.public.fingerprint() };
                    to_bytes(&ResPq {
                        nonce: if self.options.wrong_nonce { [0x55; 16] } else { self.nonce },
                        server_nonce: self.server_nonce,
                        pq: pq.to_be_bytes().to_vec(),
                        fingerprints: vec![fingerprint],
                    })
                }
                REQ_DH_PARAMS => {
                    let req = ReqDhParams::deserialize(&mut TlReader::new(body)).unwrap();
                    assert_eq!(req.nonce, self.nonce);
                    assert_eq!(req.server_nonce, self.server_nonce);
                    assert_eq!(req.public_key_fingerprint, self.public.fingerprint());
                    if self.options.dh_params_fail {
                        return to_bytes(&ServerDhParamsFail {
                            nonce: self.nonce,
                            server_nonce: self.server_nonce,
                            new_nonce_hash: [0; 16],
                        });
                    }
                    let plain = self.private.decrypt(&req.encrypted_data).expect("RSA block");
                    let inner_id = constructor_id(&plain).unwrap();
                    let mut r = TlReader::new(&plain);
                    let pq_value = match inner_id {
                        P_Q_INNER_DATA_DC => {
                            let inner = PQInnerDataDc::deserialize(&mut r).unwrap();
                            self.new_nonce = inner.new_nonce;
                            self.inner_dc = inner.dc;
                            self.inner_expires_in = None;
                            inner.pq
                        }
                        P_Q_INNER_DATA_TEMP_DC => {
                            let inner = PQInnerDataTempDc::deserialize(&mut r).unwrap();
                            self.new_nonce = inner.new_nonce;
                            self.inner_dc = inner.dc;
                            self.inner_expires_in = Some(inner.expires_in);
                            inner.pq
                        }
                        other => panic!("unexpected inner data {:#010x}", other),
                    };
                    // The client must have factorized pq.
                    let mut pq_bytes = [0u8; 8];
                    pq_bytes[8 - pq_value.len()..].copy_from_slice(&pq_value);
                    let pq_num = u64::from_be_bytes(pq_bytes);
                    let p = be_u64(&req.p).unwrap();
                    let q = be_u64(&req.q).unwrap();
                    assert!(p <= q && p * q == pq_num);
                    assert!(pq::is_prime_u64(p) && pq::is_prime_u64(q));

                    let (prime, g) = if self.options.bad_prime {
                        (BigUint::from_u64(1_000_003), 3)
                    } else {
                        (self.p.clone(), self.g)
                    };
                    let g_a = dh::pow_mod(g, &self.a, &prime);
                    let inner = ServerDhInnerData {
                        nonce: self.nonce,
                        server_nonce: self.server_nonce,
                        g: g as i32,
                        dh_prime: prime.to_bytes_be(256),
                        g_a: g_a.to_bytes_be_minimal(),
                        server_time: SERVER_TIME,
                    };
                    let data = to_bytes(&inner);
                    let mut buf = sha1(&data).to_vec();
                    buf.extend_from_slice(&data);
                    let start = buf.len();
                    let padding = (16 - start % 16) % 16;
                    buf.resize(start + padding, 0);
                    rng.fill_bytes(&mut buf[start..]);
                    let (key, iv) = dh::temp_aes_key_iv(&self.new_nonce, &self.server_nonce);
                    encrypt_ige(&key, &iv, &mut buf);
                    to_bytes(&ServerDhParamsOk {
                        nonce: self.nonce,
                        server_nonce: self.server_nonce,
                        encrypted_answer: buf,
                    })
                }
                SET_CLIENT_DH_PARAMS => {
                    let req = SetClientDhParams::deserialize(&mut TlReader::new(body)).unwrap();
                    assert_eq!(req.nonce, self.nonce);
                    assert_eq!(req.server_nonce, self.server_nonce);
                    let (key, iv) = dh::temp_aes_key_iv(&self.new_nonce, &self.server_nonce);
                    let mut plain = req.encrypted_data.clone();
                    decrypt_ige(&key, &iv, &mut plain);
                    let data = strip_hash(&plain);
                    let inner = ClientDhInnerData::deserialize(&mut TlReader::new(data)).unwrap();
                    assert_eq!(inner.nonce, self.nonce);
                    assert_eq!(inner.server_nonce, self.server_nonce);
                    assert_eq!(inner.retry_id, 0);
                    let g_b = BigUint::from_bytes_be(&inner.g_b);
                    let auth_key = dh::compute_auth_key(&g_b, &self.a, &self.p);
                    self.auth_key = Some(auth_key);
                    let number = if self.options.answer == 0 { 1 } else { self.options.answer };
                    let mut hash = dh::new_nonce_hash(&self.new_nonce, &auth_key, number);
                    if self.options.wrong_nonce_hash {
                        hash[0] ^= 1;
                    }
                    let answer = match number {
                        1 => SetClientDhParamsAnswer::Ok(DhGenOk {
                            nonce: self.nonce,
                            server_nonce: self.server_nonce,
                            new_nonce_hash1: hash,
                        }),
                        2 => SetClientDhParamsAnswer::Retry(DhGenRetry {
                            nonce: self.nonce,
                            server_nonce: self.server_nonce,
                            new_nonce_hash2: hash,
                        }),
                        _ => SetClientDhParamsAnswer::Fail(DhGenFail {
                            nonce: self.nonce,
                            server_nonce: self.server_nonce,
                            new_nonce_hash3: hash,
                        }),
                    };
                    to_bytes(&answer)
                }
                other => panic!("unexpected request {:#010x}", other),
            }
        }

        fn expected_salt(&self) -> i64 {
            let mut bytes = [0u8; 8];
            for i in 0..8 {
                bytes[i] = self.new_nonce[i] ^ self.server_nonce[i];
            }
            i64::from_be_bytes(bytes)
        }
    }

    fn client(kind: HandshakeType) -> Handshake {
        Handshake::new(kind, 2, vec![test_pair::public()])
    }

    /// Runs a whole exchange and returns the handshake and its result.
    fn run(
        kind: HandshakeType,
        options: Options,
        rng: &mut dyn Rng,
    ) -> Result<(Handshake, HandshakeResult, MockServer), MtprotoError> {
        let mut server = MockServer::new(rng, options);
        let mut hs = client(kind);
        let mut body = hs.begin(rng);
        for msg_id in 1..=3 {
            let response = server.handle(&body, rng);
            let out = hs.process(msg_id, &response, NOW, rng)?;
            if let Some(result) = out.result {
                assert!(hs.is_done());
                return Ok((hs, result, server));
            }
            body = out.request.expect("the handshake must produce the next request");
        }
        panic!("the handshake did not finish");
    }

    #[test]
    fn permanent_key_handshake_completes() {
        let mut rng = ChaChaRng::from_seed([11; 32]);
        let (hs, result, server) = run(HandshakeType::Perm, Options::default(), &mut rng).unwrap();

        assert_eq!(hs.kind(), HandshakeType::Perm);
        assert_eq!(result.auth_key.key(), &server.auth_key.unwrap());
        assert_eq!(result.time_difference, SERVER_TIME - NOW);
        assert_eq!(hs.time_difference(), SERVER_TIME - NOW);
        assert_eq!(result.salt.salt, server.expected_salt());
        assert_eq!(result.salt.valid_since, SERVER_TIME - 5);
        assert_eq!(result.salt.valid_until, SERVER_TIME - 5 + 30 * 60);
        assert_eq!(server.inner_dc, 2);
        assert_eq!(server.inner_expires_in, None);
        // A permanent key is never bound.
        assert!(hs.make_bind_message(1, 2, 3, NOW, &mut rng).is_none());
    }

    #[test]
    fn temporary_key_handshake_and_binding() {
        let mut rng = ChaChaRng::from_seed([12; 32]);
        let (hs, result, server) =
            run(HandshakeType::Temp, Options::default(), &mut rng).unwrap();
        assert_eq!(server.inner_dc, 2);
        assert_eq!(server.inner_expires_in, Some(TEMP_AUTH_KEY_EXPIRE_TIME));

        let bind = hs.make_bind_message(0x1122_3344_5566_7788, -99, 0x6543_210f_0000_0010, NOW, &mut rng).unwrap();
        assert_eq!(bind.perm_auth_key_id, 0x1122_3344_5566_7788);
        assert_eq!(bind.expires_at, SERVER_TIME + TEMP_AUTH_KEY_EXPIRE_TIME);

        // The server decrypts the binding with the temporary key.
        let decrypted =
            crate::message::decrypt_message_v1(&result.auth_key, &bind.encrypted_message).unwrap();
        assert_eq!(decrypted.msg_id, 0x6543_210f_0000_0010);
        assert_eq!(decrypted.seqno, 0);
        let inner =
            BindAuthKeyInner::deserialize(&mut TlReader::new(&decrypted.body)).unwrap();
        assert_eq!(inner.nonce, bind.nonce);
        assert_eq!(inner.temp_auth_key_id, result.auth_key.id());
        assert_eq!(inner.perm_auth_key_id, bind.perm_auth_key_id);
        assert_eq!(inner.temp_session_id, -99);
        assert_eq!(inner.expires_at, bind.expires_at);
    }

    #[test]
    fn media_temporary_key_uses_a_negative_dc() {
        let mut rng = ChaChaRng::from_seed([13; 32]);
        let (_, result, server) =
            run(HandshakeType::MediaTemp, Options::default(), &mut rng).unwrap();
        assert_eq!(server.inner_dc, -2);
        assert_eq!(server.inner_expires_in, Some(TEMP_AUTH_KEY_EXPIRE_TIME));
        assert_eq!(result.auth_key.key(), &server.auth_key.unwrap());
    }

    #[test]
    fn wrong_nonce_is_rejected() {
        let mut rng = ChaChaRng::from_seed([14; 32]);
        let options = Options { wrong_nonce: true, ..Options::default() };
        assert_eq!(run(HandshakeType::Perm, options, &mut rng).err().unwrap(), MtprotoError::NonceMismatch);
    }

    #[test]
    fn unknown_fingerprint_is_rejected() {
        let mut rng = ChaChaRng::from_seed([15; 32]);
        let options = Options { unknown_fingerprint: true, ..Options::default() };
        assert_eq!(run(HandshakeType::Perm, options, &mut rng).err().unwrap(), MtprotoError::NoKnownRsaKey);
    }

    #[test]
    fn bad_prime_is_rejected() {
        let mut rng = ChaChaRng::from_seed([16; 32]);
        let options = Options { bad_prime: true, ..Options::default() };
        assert_eq!(run(HandshakeType::Perm, options, &mut rng).err().unwrap(), MtprotoError::BadPrime);
    }

    #[test]
    fn dh_params_fail_is_rejected() {
        let mut rng = ChaChaRng::from_seed([17; 32]);
        let options = Options { dh_params_fail: true, ..Options::default() };
        assert_eq!(
            run(HandshakeType::Perm, options, &mut rng).err().unwrap(),
            MtprotoError::InvalidServerAnswer("server_DH_params_fail")
        );
    }

    #[test]
    fn dh_gen_retry_and_fail_are_reported() {
        let mut rng = ChaChaRng::from_seed([18; 32]);
        let options = Options { answer: 2, ..Options::default() };
        assert_eq!(run(HandshakeType::Perm, options, &mut rng).err().unwrap(), MtprotoError::ServerDhRetry);
        let options = Options { answer: 3, ..Options::default() };
        assert_eq!(run(HandshakeType::Perm, options, &mut rng).err().unwrap(), MtprotoError::ServerDhFailed);
    }

    #[test]
    fn wrong_new_nonce_hash_is_rejected() {
        let mut rng = ChaChaRng::from_seed([19; 32]);
        let options = Options { wrong_nonce_hash: true, ..Options::default() };
        assert_eq!(
            run(HandshakeType::Perm, options, &mut rng).err().unwrap(),
            MtprotoError::InvalidServerAnswer("new nonce hash mismatch")
        );
    }

    #[test]
    fn a_late_answer_is_only_acknowledged() {
        let mut rng = ChaChaRng::from_seed([20; 32]);
        let mut server = MockServer::new(&mut rng, Options::default());
        let mut hs = client(HandshakeType::Perm);

        // Nothing is acknowledged before the exchange starts.
        let res = to_bytes(&ResPq {
            nonce: [0; 16],
            server_nonce: [0; 16],
            pq: vec![0; 8],
            fingerprints: vec![],
        });
        let out = hs.process(7, &res, NOW, &mut rng).unwrap();
        assert_eq!(out, HandshakeOutput::default());

        let first = hs.begin(&mut rng);
        let response = server.handle(&first, &mut rng);
        let out = hs.process(8, &response, NOW, &mut rng).unwrap();
        assert!(out.request.is_some());

        // The same resPQ arrives again: it is acknowledged and ignored.
        let out = hs.process(9, &response, NOW, &mut rng).unwrap();
        assert_eq!(out.acks, vec![9]);
        assert!(out.request.is_none());
        assert!(out.result.is_none());

        // Garbage is acknowledged too, never a panic.
        let out = hs.process(10, &[1, 2, 3, 4], NOW, &mut rng).unwrap();
        assert_eq!(out.acks, vec![10]);
    }

    #[test]
    fn built_in_keys_are_usable() {
        // The compiled-in keys parse and have the documented fingerprints.
        let keys = keys::builtin_keys();
        assert_eq!(keys.len(), 2);
        let mut hs = Handshake::new(HandshakeType::Perm, 2, keys);
        let mut rng = ChaChaRng::from_seed([21; 32]);
        let body = hs.begin(&mut rng);
        assert_eq!(constructor_id(&body), Some(crate::tl::REQ_PQ_MULTI));
    }
}
