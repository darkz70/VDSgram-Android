//! The blocking client: a stream, a key exchange and a datacenter
//! connection.
//!
//! [`Client`] is a thin, synchronous layer over [`Connection`] and
//! [`DcConnection`]. It offers two ways of working:
//!
//! * step by step - [`Client::begin_handshake`], [`Client::handshake_step`],
//!   [`Client::start`] and [`Client::poll_request`] process one packet at a
//!   time and never wait;
//! * blocking - [`Client::ensure_auth_key`] and [`Client::invoke`] do the
//!   waiting.
//!
//! Updates that arrive while a request is waiting are kept in a queue
//! ([`Client::take_updates`]) instead of being lost.

use std::collections::BTreeMap;
use std::net::TcpStream;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use vdsgram_crypto::{Rng, SystemRng};
use vdsgram_mtproto::handshake::HandshakeType;
use vdsgram_mtproto::rsa::RsaPublicKey;
use vdsgram_mtproto::AuthKey;
use vdsgram_tl::{to_bytes, Request, TlObject, TlReader};

use crate::api::{wrap_init_connection, AppInfo};
use crate::dc::DcAddress;
use crate::engine::{DcConnection, Incoming};
use crate::error::ClientError;
use crate::keyexchange::KeyExchange;
use crate::store::{AuthKeyStore, MemoryKeyStore};
use crate::transport::{ByteStream, Connection, TransportKind};

/// The current time in milliseconds since the Unix epoch.
pub fn system_now_ms() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_millis() as i64,
        Err(error) => -(error.duration().as_millis() as i64),
    }
}

/// How a client connects and who it claims to be.
#[derive(Clone, Debug)]
pub struct ClientOptions {
    pub transport: TransportKind,
    /// Connect to the test servers.
    pub test_mode: bool,
    pub app: AppInfo,
    /// How long a blocking call waits for a packet.
    pub timeout: Duration,
    /// Server keys to use instead of the compiled-in ones. Keys rotate, so
    /// a client can replace them without a rebuild.
    pub rsa_keys: Option<Vec<RsaPublicKey>>,
}

impl Default for ClientOptions {
    fn default() -> Self {
        ClientOptions {
            transport: TransportKind::Abridged,
            test_mode: false,
            app: AppInfo::default(),
            timeout: Duration::from_secs(30),
            rsa_keys: None,
        }
    }
}

/// A request that was sent and waits for its answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RequestId(i64);

/// A client that speaks to one datacenter over one stream.
pub struct Client<S: ByteStream> {
    conn: Connection<S>,
    engine: DcConnection,
    exchange: Option<KeyExchange>,
    options: ClientOptions,
    store: Box<dyn AuthKeyStore + Send>,
    rng: Box<dyn Rng + Send>,
    clock: Box<dyn Fn() -> i64 + Send>,
    /// `initConnection` was already sent on this connection.
    initialized: bool,
    /// Original message id -> the id the request currently has.
    tracked: BTreeMap<i64, i64>,
    updates: Vec<Vec<u8>>,
}

impl Client<TcpStream> {
    /// Opens a TCP connection to `address`.
    pub fn connect(
        address: &DcAddress,
        dc_id: i32,
        options: ClientOptions,
    ) -> Result<Self, ClientError> {
        let stream = TcpStream::connect((address.ip.as_str(), address.port))?;
        let _ = stream.set_nodelay(true);
        Client::new(stream, dc_id, options)
    }
}

impl<S: ByteStream> Client<S> {
    /// A client with an in-memory key store, the system random source and
    /// the system clock.
    pub fn new(stream: S, dc_id: i32, options: ClientOptions) -> Result<Self, ClientError> {
        Self::with_parts(
            stream,
            dc_id,
            options,
            Box::new(MemoryKeyStore::default()),
            Box::new(SystemRng::new()),
            Box::new(system_now_ms),
        )
    }

    /// A client with explicit storage, randomness and clock.
    pub fn with_parts(
        stream: S,
        dc_id: i32,
        options: ClientOptions,
        store: Box<dyn AuthKeyStore + Send>,
        mut rng: Box<dyn Rng + Send>,
        clock: Box<dyn Fn() -> i64 + Send>,
    ) -> Result<Self, ClientError> {
        let mut conn = Connection::new(stream, options.transport)?;
        conn.set_timeout(Some(options.timeout))?;
        let mut engine = DcConnection::new(dc_id, rng.next_u64() as i64);
        if let Some(key) = store.load(dc_id) {
            engine.set_auth_key(key, None, None);
        }
        Ok(Client {
            conn,
            engine,
            exchange: None,
            options,
            store,
            rng,
            clock,
            initialized: false,
            tracked: BTreeMap::new(),
            updates: Vec::new(),
        })
    }

    pub fn dc_id(&self) -> i32 {
        self.engine.dc_id()
    }

    pub fn auth_key(&self) -> Option<&AuthKey> {
        self.engine.auth_key()
    }

    pub fn app(&self) -> &AppInfo {
        &self.options.app
    }

    pub fn engine(&self) -> &DcConnection {
        &self.engine
    }

    /// Whether a key exchange is in progress.
    pub fn is_handshaking(&self) -> bool {
        self.exchange.is_some()
    }

    /// The number of requests that wait for an answer.
    pub fn pending_requests(&self) -> usize {
        self.engine.pending()
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    fn rng(&mut self) -> &mut dyn Rng {
        self.rng.as_mut()
    }

    /// A random 64 bit value, for the `random_id` of messages and the like.
    pub fn random_i64(&mut self) -> i64 {
        self.rng.next_u64() as i64
    }

    pub fn set_timeout(&mut self, timeout: Duration) -> Result<(), ClientError> {
        self.options.timeout = timeout;
        self.conn.set_timeout(Some(timeout))
    }

    /// Updates that arrived while requests were waiting.
    pub fn take_updates(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.updates)
    }

    // -- key exchange ------------------------------------------------------

    /// Sends `req_pq_multi` if no auth key is known yet.
    pub fn begin_handshake(&mut self) -> Result<(), ClientError> {
        if self.engine.auth_key().is_some() {
            return Err(ClientError::State("an auth key is already known"));
        }
        if self.exchange.is_some() {
            return Err(ClientError::State("a key exchange is already in progress"));
        }
        let now = self.now();
        let dc_id = self.engine.dc_id();
        let mut exchange = match &self.options.rsa_keys {
            Some(keys) => {
                let inner_dc = if self.options.test_mode { 10_000 + dc_id } else { dc_id };
                KeyExchange::with_keys(inner_dc, HandshakeType::Perm, keys.clone())
            }
            None => KeyExchange::new(dc_id, HandshakeType::Perm, self.options.test_mode),
        };
        let request = exchange.start(now, self.rng());
        self.exchange = Some(exchange);
        self.conn.send(&request)
    }

    /// Processes one server message of the key exchange. Returns `true`
    /// once the auth key is known.
    pub fn handshake_step(&mut self) -> Result<bool, ClientError> {
        let packet = self.conn.receive()?;
        let now = self.now();
        let exchange = match self.exchange.as_mut() {
            Some(exchange) => exchange,
            None => return Err(ClientError::State("no key exchange in progress")),
        };
        let output = exchange.process(&packet, now, self.rng.as_mut())?;
        for message in output.send {
            self.conn.send(&message)?;
        }
        let result = match output.result {
            Some(result) => result,
            None => return Ok(false),
        };
        self.store.save(self.engine.dc_id(), &result.auth_key);
        self.engine.set_auth_key(result.auth_key, Some(result.salt), Some(result.time_difference));
        self.exchange = None;
        // A new key means a new connection as far as the API is concerned.
        self.initialized = false;
        Ok(true)
    }

    /// Returns the auth key, running the key exchange first if needed.
    pub fn ensure_auth_key(&mut self) -> Result<AuthKey, ClientError> {
        if let Some(key) = self.engine.auth_key() {
            return Ok(key.clone());
        }
        if self.exchange.is_none() {
            self.begin_handshake()?;
        }
        while !self.handshake_step()? {}
        self.engine.auth_key().cloned().ok_or(ClientError::NoAuthKey)
    }

    // -- requests ----------------------------------------------------------

    /// Sends a raw TL request and returns its id.
    pub fn start_request(&mut self, body: Vec<u8>) -> Result<RequestId, ClientError> {
        if self.engine.auth_key().is_none() {
            self.ensure_auth_key()?;
        }
        let now = self.now();
        let (msg_id, payload) = self.engine.send(body, now, self.rng.as_mut())?;
        self.conn.send(&payload)?;
        self.tracked.insert(msg_id, msg_id);
        Ok(RequestId(msg_id))
    }

    /// Sends a typed request. The first request of a connection is wrapped
    /// in `initConnection` and `invokeWithLayer`, as the server expects.
    pub fn start<R: Request + Clone>(&mut self, request: &R) -> Result<RequestId, ClientError> {
        let body = if self.initialized {
            to_bytes(request)
        } else {
            self.initialized = true;
            wrap_init_connection(&self.options.app, request)
        };
        self.start_request(body)
    }

    /// Processes one packet. Returns the raw answer of `id` if it arrived.
    pub fn poll_request(&mut self, id: RequestId) -> Result<Option<Vec<u8>>, ClientError> {
        let events = self.receive_step()?;
        let mut answer = None;
        for event in events {
            match event {
                Incoming::RpcResult { req_msg_id, result } => {
                    if let Some(original) = self.original_of(req_msg_id) {
                        self.tracked.remove(&original);
                        if original == id.0 {
                            answer = Some(result?);
                        }
                    }
                }
                Incoming::Resend { old_msg_id, new_msg_id, .. } => {
                    for current in self.tracked.values_mut() {
                        if *current == old_msg_id {
                            *current = new_msg_id;
                        }
                    }
                }
                Incoming::Lost { msg_id } | Incoming::Failed { msg_id, .. } => {
                    if let Some(original) = self.original_of(msg_id) {
                        self.tracked.remove(&original);
                        if original == id.0 {
                            return Err(ClientError::Protocol("the server dropped the request"));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(answer)
    }

    /// The request an answer belongs to, if it is one we wait for.
    fn original_of(&self, msg_id: i64) -> Option<i64> {
        self.tracked.iter().find(|(_, current)| **current == msg_id).map(|(original, _)| *original)
    }

    /// Waits for the answer of `id`.
    pub fn finish_request(&mut self, id: RequestId) -> Result<Vec<u8>, ClientError> {
        let deadline = self.now() + self.options.timeout.as_millis() as i64;
        loop {
            if let Some(answer) = self.poll_request(id)? {
                return Ok(answer);
            }
            if self.now() > deadline {
                self.tracked.remove(&id.0);
                return Err(ClientError::Timeout);
            }
        }
    }

    /// Sends a raw TL request and waits for its answer.
    pub fn invoke_raw(&mut self, body: Vec<u8>) -> Result<Vec<u8>, ClientError> {
        let id = self.start_request(body)?;
        self.finish_request(id)
    }

    /// Sends a typed request and waits for its answer.
    pub fn invoke<R: Request + Clone>(&mut self, request: &R) -> Result<R::Result, ClientError> {
        let id = self.start(request)?;
        let answer = self.finish_request(id)?;
        let mut reader = TlReader::new(&answer);
        R::Result::deserialize(&mut reader).map_err(ClientError::Tl)
    }

    /// Receives one packet, feeds it to the engine and answers the server
    /// with acknowledgements and resent requests.
    pub fn receive_step(&mut self) -> Result<Vec<Incoming>, ClientError> {
        let packet = match self.conn.receive() {
            Ok(packet) => packet,
            Err(ClientError::Timeout) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let now = self.now();
        let events = self.engine.receive(&packet, now)?;
        while let Some(payload) = self.engine.poll(now, self.rng.as_mut()) {
            self.conn.send(&payload)?;
        }
        for event in &events {
            if let Incoming::Update { body } = event {
                self.updates.push(body.clone());
            }
        }
        Ok(events)
    }

    /// Sends a ping and returns its id.
    pub fn ping(&mut self) -> Result<i64, ClientError> {
        let now = self.now();
        let ping_id = self.rng.next_u64() as i64;
        let payload =
            self.engine.ping(ping_id, now, self.rng.as_mut()).ok_or(ClientError::NoAuthKey)?;
        self.conn.send(&payload)?;
        Ok(ping_id)
    }
}
