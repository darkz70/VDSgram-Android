//! One connection to Telegram, driven from the host's request callbacks.
//!
//! The host gives the engine a request token and the serialized body of a TL
//! function; the engine answers through a callback with either the serialized
//! answer or the client-facing error code and text. Everything is asynchronous:
//! submitting a request only queues it, and the callback runs on the engine's
//! runtime thread.
//!
//! Update delivery is deliberately not implemented here. The stock client
//! already diffs its state after a connection; the next step is to feed it the
//! `updates` containers that grammers receives, which needs the client's own
//! layer to match the container layer. Until then the engine refuses to pretend
//! that it delivers updates.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use jni::objects::GlobalRef;
use tokio::runtime::{Handle, Runtime};
use tokio::sync::mpsc;
use vdsgram_telegram::{Error, RawSession, Settings};


/// What to do when an answer arrives.
pub trait Callbacks: Send + Sync + 'static {
    /// `body` is the serialized TL answer; `error` is set for a failure.
    fn on_complete(&self, token: i32, body: Option<Vec<u8>>, error: Option<(i32, String)>);
    /// The connection state changed; values are the host's own.
    fn on_state(&self, state: i32);
}

/// A request waiting for its answer.
struct Pending {
    token: i32,
    body: Vec<u8>,
}

/// The host shows a generic error for a refused request.
pub const ERROR_GENERIC: i32 = 400;

pub struct Engine {
    runtime: Runtime,
    _handle: Handle,
    session: Arc<RawSession>,
    callbacks: Arc<dyn Callbacks>,
    queue: Mutex<Option<mpsc::UnboundedSender<Pending>>>,
    in_flight: Mutex<HashMap<i32, ()>>,
    next_message_id: AtomicI64,
    closed: Mutex<bool>,
}

impl Engine {
    /// Opens the session and starts the worker thread.
    pub fn start(settings: Settings, callbacks: Arc<dyn Callbacks>) -> Result<Self, Error> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .thread_name("vdsgram-engine")
            .build()
            .map_err(|e| Error::Configuration(e.to_string()))?;
        let handle = runtime.handle().clone();
        let session = Arc::new(runtime.block_on(RawSession::open(settings))?);
        let (tx, mut rx) = mpsc::unbounded_channel::<Pending>();
        {
            let callbacks = Arc::clone(&callbacks);
            let session = Arc::clone(&session);
            handle.spawn(async move {
                while let Some(request) = rx.recv().await {
                    let callbacks = Arc::clone(&callbacks);
                    let session = Arc::clone(&session);
                    tokio::spawn(async move {
                        match session.home_dc() {
                            Ok(dc) => match session.invoke(dc, &request.body).await {
                                Ok(body) => callbacks.on_complete(request.token, Some(body), None),
                                Err(error) => callbacks.on_complete(
                                    request.token,
                                    None,
                                    Some((ERROR_GENERIC, error)),
                                ),
                            },
                            Err(error) => callbacks.on_complete(
                                request.token,
                                None,
                                Some((ERROR_GENERIC, error.to_string())),
                            ),
                        }
                    });
                }
            });
        }
        Ok(Self {
            runtime,
            _handle: handle,
            session,
            callbacks,
            queue: Mutex::new(Some(tx)),
            in_flight: Mutex::new(HashMap::new()),
            next_message_id: AtomicI64::new(0),
            closed: Mutex::new(false),
        })
    }

    /// True when a permanent authorization key is stored, so the host may skip
    /// its own key exchange for this session.
    pub fn has_auth_key(&self) -> bool {
        self.session.has_auth_key()
    }

    /// Queues one serialized TL function. Returns `false` after `close`.
    pub fn submit(&self, token: i32, body: Vec<u8>) -> bool {
        let Ok(mut in_flight) = self.in_flight.lock() else { return false };
        if in_flight.insert(token, ()).is_some() {
            // The host reuses tokens only after an answer; ignore duplicates.
            return false;
        }
        let queued = self.queue.lock().ok().and_then(|queue| {
            queue.as_ref().map(|tx| tx.send(Pending { token, body }).is_ok())
        }).unwrap_or(false);
        if !queued {
            in_flight.remove(&token);
            return false;
        }
        self.callbacks.on_state(STATE_CONNECTING);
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

    /// Stops the worker and waits for the runtime to finish.
    pub fn close(self) {
        if let Ok(mut closed) = self.closed.lock() {
            *closed = true;
        }
        if let Ok(mut queue) = self.queue.lock() {
            queue.take();
        }
        self.runtime.shutdown_timeout(std::time::Duration::from_secs(2));
        self.callbacks.on_state(STATE_DISCONNECTED);
    }

    /// The runtime, for hosts that need to enter it before calling the engine.
    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    /// The session, for a host that wants to read its authorization state.
    pub fn session(&self) -> &RawSession {
        &self.session
    }
}

/// Connection states of the host.
pub const STATE_CONNECTED: i32 = 3;
pub const STATE_CONNECTING: i32 = 1;
pub const STATE_DISCONNECTED: i32 = 2;

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine").field("has_auth_key", &self.has_auth_key()).finish()
    }
}

/// A callback that forwards to Java objects. Kept here so the JNI layer only
/// deals with the trait object.
pub struct JavaCallbacks {
    pub vm: jni::JavaVM,
    pub complete: GlobalRef,
    pub state: GlobalRef,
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
            Ok(string) => {
                let raw = string.into_raw();
                raw
            }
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
}

/// Parses the small JSON object the host passes to `nativeOpen`.
pub fn parse_config(text: &str) -> Option<(i32, String, String)> {
    let field = |name: &str| -> Option<String> {
        let start = text.find(&format!("\"{name}\""))? + name.len() + 2;
        let rest = text[start..].trim_start().strip_prefix(':')?.trim_start();
        if let Some(rest) = rest.strip_prefix('"') {
            Some(rest[..rest.find('"')?].to_string())
        } else {
            let end = rest.find([',', '}']).unwrap_or(rest.len());
            Some(rest[..end].trim().to_string())
        }
    };
    let api_id = field("api_id")?.parse().ok()?;
    let api_hash = field("api_hash").unwrap_or_default();
    let data_dir = field("data_dir")?;
    if api_id <= 0 || data_dir.is_empty() {
        return None;
    }
    Some((api_id, api_hash, data_dir))
}
