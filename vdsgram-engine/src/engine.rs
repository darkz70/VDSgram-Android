//! One connection to Telegram, driven from the host's request callbacks.
//!
//! The host gives the engine a request token and the serialized body of a TL
//! function; the engine answers through a callback with either the serialized
//! answer or the client-facing error code and text. Everything is asynchronous:
//! submitting a request only queues it, and the callback runs on the engine's
//! runtime thread.
//!
//! The host's TL objects belong to the client's own layer (235 in the stock
//! client), while grammers opens its connections with its bundled schema. Each
//! queued body is therefore wrapped in `invokeWithLayer` with the host's layer,
//! which tells Telegram how to read that body without touching the connection
//! handshake grammers performs.
//!
//! Updates are forwarded as the containers grammers receives. Their inner
//! objects carry grammers' layer, which may differ from the host's schema: an
//! object the host cannot read is dropped by its own parser, and the host's
//! `updates.getDifference` remains the authority on state. Live delivery is
//! therefore best-effort, while the account state stays correct.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use jni::objects::GlobalRef;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use vdsgram_telegram::{Error, RawError, RawSession, Settings};

use crate::tgnet;

/// `invokeWithLayer#da9b0d0d layer:int query:!X = X;`
const INVOKE_WITH_LAYER: u32 = 0xda9b_0d0d;

/// What to do when an answer arrives.
pub trait Callbacks: Send + Sync + 'static {
    /// `body` is the serialized TL answer; `error` is set for a failure.
    fn on_complete(&self, token: i32, body: Option<Vec<u8>>, error: Option<(i32, String)>);
    /// The connection state changed; values are the host's own.
    fn on_state(&self, state: i32);
    /// An `updates` container arrived over the connection.
    fn on_update(&self, body: &[u8]);
}

/// A request waiting for its answer.
struct Pending {
    token: i32,
    body: Vec<u8>,
    /// The datacenter the host addressed, or `None` for the account's own.
    datacenter: Option<i32>,
}

/// The host shows a generic error for a refused request.
pub const ERROR_GENERIC: i32 = 400;

/// Connection states of the host.
pub const STATE_CONNECTED: i32 = 3;
pub const STATE_CONNECTING: i32 = 1;
pub const STATE_DISCONNECTED: i32 = 2;

pub struct Engine {
    session: Arc<RawSession>,
    callbacks: Arc<dyn Callbacks>,
    queue: Mutex<Option<mpsc::UnboundedSender<Pending>>>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    in_flight: Mutex<HashMap<i32, ()>>,
    next_message_id: AtomicI64,
    state: Mutex<i32>,
    layer: i32,
}

impl Engine {
    /// Opens the session and starts the worker thread. The thread owns the
    /// runtime, so the engine keeps running after this call returns.
    pub fn start(settings: Settings, layer: i32, callbacks: Arc<dyn Callbacks>) -> Result<Self, Error> {
        Self::start_with_session(settings, layer, None, callbacks)
    }

    /// Opens the session, imports the account of the stock client when its
    /// file is present, and starts the worker thread.
    pub fn start_with_session(
        settings: Settings,
        layer: i32,
        tgnet_path: Option<std::path::PathBuf>,
        callbacks: Arc<dyn Callbacks>,
    ) -> Result<Self, Error> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .thread_name("vdsgram-engine")
            .build()
            .map_err(|e| Error::Configuration(e.to_string()))?;
        let session = Arc::new(runtime.block_on(RawSession::open(settings))?);
        // The stock client already holds the account's authorization key; the
        // engine reuses it so the user stays signed in.
        if let Some(account) = tgnet_path
            .as_deref()
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|data| tgnet::read(&data))
        {
            let _ = runtime.block_on(session.import_auth_key(account.dc_id, account.auth_key));
        }
        let (tx, rx) = mpsc::unbounded_channel::<Pending>();
        // The update stream belongs to this session and is taken before the
        // worker starts, so nothing else can claim it.
        let updates = session.take_updates();

        let worker = {
            let callbacks = Arc::clone(&callbacks);
            let session = Arc::clone(&session);
            std::thread::Builder::new()
                .name("vdsgram-engine".into())
                .spawn(move || {
                    runtime.block_on(async move {
                        let mut tasks = JoinSet::new();
                        let mut rx = rx;
                        // The update reader waits on the connection forever, so it
                        // is stopped explicitly instead of being joined.
                        let reader = updates.map(|mut updates| {
                            let callbacks = Arc::clone(&callbacks);
                            let session = Arc::clone(&session);
                            tokio::spawn(async move {
                                while let Some(body) = session.next_update(&mut updates).await {
                                    callbacks.on_update(&body);
                                }
                            })
                        });
                        loop {
                            tokio::select! {
                                request = rx.recv() => {
                                    let Some(request) = request else { break };
                                    let callbacks = Arc::clone(&callbacks);
                                    let session = Arc::clone(&session);
                                    tasks.spawn(async move {
                                        answer(session, request, callbacks, layer).await;
                                    });
                                }
                                Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
                            }
                        }
                        // The reader is stopped explicitly: it waits for the
                        // connection, which must not hold the shutdown back.
                        if let Some(reader) = reader {
                            reader.abort();
                        }
                        // Answers already being written are still delivered: the
                        // callback copies the bytes before the task ends.
                        while let Some(_) = tasks.join_next().await {}
                    });
                })
                .map_err(|e| Error::Configuration(e.to_string()))?
        };

        Ok(Self {
            session,
            callbacks,
            queue: Mutex::new(Some(tx)),
            worker: Mutex::new(Some(worker)),
            in_flight: Mutex::new(HashMap::new()),
            next_message_id: AtomicI64::new(0),
            state: Mutex::new(STATE_DISCONNECTED),
            layer,
        })
    }

    /// True when a permanent authorization key is stored.
    pub fn has_auth_key(&self) -> bool {
        self.session.has_auth_key()
    }

    /// Queues one serialized TL function. Returns `false` after `close`.
    pub fn submit(&self, token: i32, body: Vec<u8>, datacenter: Option<i32>) -> bool {
        let Ok(mut in_flight) = self.in_flight.lock() else { return false };
        if in_flight.insert(token, ()).is_some() {
            // The host reuses tokens only after an answer; ignore duplicates.
            return false;
        }
        let queued = self.queue.lock().ok().and_then(|queue| {
            queue.as_ref().map(|tx| tx.send(Pending { token, body, datacenter }).is_ok())
        }).unwrap_or(false);
        if !queued {
            in_flight.remove(&token);
            return false;
        }
        self.set_state(STATE_CONNECTING);
        true
    }

    /// Forgets a request that the host cancelled.
    pub fn cancel(&self, token: i32) {
        if let Ok(mut in_flight) = self.in_flight.lock() {
            in_flight.remove(&token);
        }
    }

    /// Telegram message identifiers: seconds since the epoch and a counter.
    pub fn next_message_id(&self) -> i64 {
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let counter = self.next_message_id.fetch_add(4, Ordering::Relaxed) & 0xffff_fffc;
        (seconds << 32) | counter
    }

    /// The layer the host's TL objects are serialized with.
    pub fn layer(&self) -> i32 {
        self.layer
    }

    fn set_state(&self, state: i32) {
        if let Ok(mut current) = self.state.lock() {
            if *current == state {
                return;
            }
            *current = state;
        }
        self.callbacks.on_state(state);
    }

    /// Stops the worker and waits for the answers already in flight.
    pub fn close(&self) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.take();
        }
        if let Ok(mut worker) = self.worker.lock() {
            if let Some(worker) = worker.take() {
                let _ = worker.join();
            }
        }
        self.set_state(STATE_DISCONNECTED);
    }

    /// The session, for a host that wants to read its authorization state.
    pub fn session(&self) -> &RawSession {
        &self.session
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.close();
    }
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("has_auth_key", &self.has_auth_key())
            .field("layer", &self.layer)
            .finish()
    }
}

/// Sends one query and reports the answer. The host's layer is applied here so
/// the client keeps its own schema untouched.
async fn answer(session: Arc<RawSession>, request: Pending, callbacks: Arc<dyn Callbacks>, layer: i32) {
    // A request addressed to another datacenter goes there: grammers negotiates
    // that datacenter's own key when the session has none yet.
    let dc = match request.datacenter {
        Some(dc) => dc,
        None => match session.home_dc() {
            Ok(dc) => dc,
            Err(error) => {
                callbacks.on_complete(request.token, None, Some((ERROR_GENERIC, error.to_string())));
                return;
            }
        },
    };
    let body = wrap_in_layer(&request.body, layer);
    match session.invoke(dc, &body).await {
        Ok(body) => {
            callbacks.on_state(STATE_CONNECTED);
            callbacks.on_complete(request.token, Some(body), None);
        }
        Err(error) => {
            let (code, text) = describe(&error);
            callbacks.on_complete(request.token, None, Some((code, text)));
        }
    }
}

/// `invokeWithLayer#da9b0d0d layer:int query:!X = X;` in front of the host's
/// body. Telegram reads the rest of the message with that layer.
pub fn wrap_in_layer(body: &[u8], layer: i32) -> Vec<u8> {
    let mut wrapped = Vec::with_capacity(body.len() + 8);
    wrapped.extend_from_slice(&INVOKE_WITH_LAYER.to_le_bytes());
    wrapped.extend_from_slice(&layer.to_le_bytes());
    wrapped.extend_from_slice(body);
    wrapped
}

/// Turns a raw failure into the code and text the host shows, keeping the
/// server's own error names (`FLOOD_WAIT_31`, `PHONE_MIGRATE_2`, ...) so the
/// client's own error handling reacts to them. A transport failure is a
/// generic error, exactly as the stock engine reports one.
pub fn describe(error: &RawError) -> (i32, String) {
    match error {
        RawError::Rpc { code, text } => (*code, text.clone()),
        RawError::Network(text) => (ERROR_GENERIC, text.clone()),
    }
}

/// A callback that forwards to Java objects. Kept here so the JNI layer only
/// deals with the trait object.
pub struct JavaCallbacks {
    pub vm: jni::JavaVM,
    pub complete: GlobalRef,
    pub state: GlobalRef,
    pub update: Option<GlobalRef>,
}

impl Callbacks for JavaCallbacks {
    fn on_complete(&self, token: i32, body: Option<Vec<u8>>, error: Option<(i32, String)>) {
        let Ok(mut env) = self.vm.attach_current_thread() else { return };
        let array: jni::sys::jbyteArray = match &body {
            Some(bytes) => match env.byte_array_from_slice(bytes) {
                Ok(array) => array.into_raw(),
                Err(_) => std::ptr::null_mut(),
            },
            None => std::ptr::null_mut(),
        };
        let text = error.as_ref().map(|(_, text)| text.clone()).unwrap_or_default();
        let message: jni::sys::jstring = match env.new_string(text) {
            Ok(string) => string.into_raw(),
            Err(_) => std::ptr::null_mut(),
        };
        let code = error.as_ref().map(|(code, _)| *code).unwrap_or(0);
        // The host copies both arrays inside the call.
        let _ = env.call_method(
            &self.complete,
            "run",
            "(II[BLjava/lang/String;)V",
            &[
                jni::objects::JValue::Int(token),
                jni::objects::JValue::Int(code),
                jni::objects::JValue::Object(unsafe {
                    &jni::objects::JObject::from_raw(array)
                }),
                jni::objects::JValue::Object(unsafe {
                    &jni::objects::JObject::from_raw(message)
                }),
            ],
        );
        if !array.is_null() {
            let _ = env.delete_local_ref(unsafe { jni::objects::JObject::from_raw(array) });
        }
        if !message.is_null() {
            let _ = env.delete_local_ref(unsafe { jni::objects::JObject::from_raw(message) });
        }
    }

    fn on_state(&self, state: i32) {
        let Ok(mut env) = self.vm.attach_current_thread() else { return };
        let _ = env.call_method(&self.state, "run", "(I)V", &[jni::objects::JValue::Int(state)]);
    }

    fn on_update(&self, body: &[u8]) {
        let Some(update) = self.update.as_ref() else { return };
        let Ok(mut env) = self.vm.attach_current_thread() else { return };
        let Ok(array) = env.byte_array_from_slice(body) else { return };
        let _ = env.call_method(update, "run", "([B)V", &[jni::objects::JValue::Object(&array)]);
    }
}
