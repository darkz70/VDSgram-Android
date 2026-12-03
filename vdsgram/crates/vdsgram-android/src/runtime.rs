//! The bridge between the interface and a backend.
//!
//! A [`Runtime`] owns a backend and the queue of the commands the interface
//! asked for. The state itself lives behind an [`Arc<Shared>`], so the host
//! can read the view tree while the runtime waits for the network: the lock
//! is only held while the state changes, never during a request.
//!
//! ```text
//! action ──▶ AppState::dispatch ──▶ commands ──▶ Backend ──▶ events
//!   ▲                                                              │
//!   └────────────────────── AppState::apply ◀──────────────────────┘
//! ```

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use vdsgram_client::updates::ParsedUpdates;
use vdsgram_client::{system_now_ms, ClientError, RpcErrorKind};
use vdsgram_ui::json::Json;
use vdsgram_ui::protocol::{action_from_json, event_to_json, node_to_json};
use vdsgram_ui::{view, Action, AppState, Chat, Command, ConnectionState, Event, PeerId};

use crate::backend::{Backend, CodeSent, SignIn};
use crate::convert::{self, Directory, Translated};

/// How many events are kept for a host that does not read them.
const OUTBOX_LIMIT: usize = 512;

/// The clock of a runtime: seconds since the Unix epoch.
pub fn system_now() -> i32 {
    (system_now_ms() / 1000) as i32
}

fn render(state: &AppState) -> String {
    node_to_json(&view(state)).to_string()
}

struct Inner {
    state: AppState,
    outbox: VecDeque<String>,
    revision: u64,
    seen: u64,
    /// The view tree as it was when it was last rendered.
    view: Option<String>,
}

impl Inner {
    fn touch(&mut self) {
        self.revision += 1;
        self.view = None;
    }
}

/// The state of a session, shared between the runtime and the host.
pub struct Shared {
    inner: Mutex<Inner>,
    changed: Condvar,
}

impl Shared {
    pub fn new(state: AppState) -> Arc<Shared> {
        Arc::new(Shared {
            inner: Mutex::new(Inner {
                state,
                outbox: VecDeque::new(),
                revision: 0,
                seen: 0,
                view: None,
            }),
            changed: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The view tree of the current state, as JSON.
    pub fn view_json(&self) -> String {
        let mut inner = self.lock();
        let json = render(&inner.state);
        inner.view = Some(json.clone());
        json
    }

    /// A number that grows every time the state changes.
    pub fn revision(&self) -> u64 {
        self.lock().revision
    }

    /// The events that were not read yet, as JSON.
    pub fn take_events(&self) -> Vec<String> {
        self.lock().outbox.drain(..).collect()
    }

    /// Looks at the state without changing it.
    pub fn with_state<R>(&self, f: impl FnOnce(&AppState) -> R) -> R {
        f(&self.lock().state)
    }

    /// Waits until the state changed or an event arrived, but no longer
    /// than `timeout`. Returns the revision and the events.
    pub fn wait(&self, timeout: Duration) -> (u64, Vec<String>) {
        let deadline = Instant::now() + timeout;
        let mut inner = self.lock();
        loop {
            if inner.revision != inner.seen || !inner.outbox.is_empty() {
                break;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let waited = self
                .changed
                .wait_timeout(inner, deadline - now)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            inner = waited.0;
            if waited.1.timed_out() {
                break;
            }
        }
        inner.seen = inner.revision;
        let events = inner.outbox.drain(..).collect();
        (inner.revision, events)
    }

    /// Applies something the user did.
    pub fn dispatch(&self, action: Action) -> Vec<Command> {
        let mut inner = self.lock();
        let commands = inner.state.dispatch(action);
        inner.touch();
        drop(inner);
        self.changed.notify_all();
        commands
    }

    /// Applies something that happened on the client side.
    pub fn apply(&self, event: Event) -> Vec<Command> {
        let mut inner = self.lock();
        let commands = inner.state.apply(event.clone());
        // The clock is not news.
        if !matches!(event, Event::Tick { .. }) {
            if inner.outbox.len() >= OUTBOX_LIMIT {
                inner.outbox.pop_front();
            }
            inner.outbox.push_back(event_to_json(&event).to_string());
        }
        inner.touch();
        drop(inner);
        self.changed.notify_all();
        commands
    }

    /// Moves the clock on. The revision only grows when the view tree
    /// really changed, so a host does not redraw once a second for nothing.
    pub fn tick(&self, now: i32) -> Vec<Command> {
        let mut inner = self.lock();
        if inner.state.now == now {
            return Vec::new();
        }
        let before = match inner.view.take() {
            Some(view) => view,
            None => render(&inner.state),
        };
        let commands = inner.state.apply(Event::Tick { now });
        let after = render(&inner.state);
        if before != after {
            inner.revision += 1;
        }
        inner.view = Some(after);
        drop(inner);
        self.changed.notify_all();
        commands
    }
}

/// The message of an error, for the person who sees it.
pub fn describe(error: &ClientError) -> String {
    match error {
        ClientError::Rpc(rpc) => match rpc.kind {
            RpcErrorKind::FloodWait(seconds) => {
                format!("Too many requests. Try again in {} seconds.", seconds)
            }
            RpcErrorKind::PhoneCodeInvalid => "The code is invalid.".to_string(),
            RpcErrorKind::PhoneCodeExpired => "The code has expired.".to_string(),
            RpcErrorKind::PhoneNumberInvalid => "The phone number is invalid.".to_string(),
            RpcErrorKind::PhoneNumberBanned => "This phone number is banned.".to_string(),
            RpcErrorKind::SessionPasswordNeeded => {
                "Two-step verification is not supported yet.".to_string()
            }
            RpcErrorKind::AuthKeyUnregistered => {
                "The session has expired. Please sign in again.".to_string()
            }
            RpcErrorKind::UserDeactivated => "This account has been deactivated.".to_string(),
            _ => format!("The server refused the request: {}", rpc.message),
        },
        ClientError::Timeout => "The server did not answer in time.".to_string(),
        ClientError::Closed => "The connection was closed.".to_string(),
        other => other.to_string(),
    }
}

fn peer_of(event: &Event) -> Option<PeerId> {
    match event {
        Event::NewMessage { message, .. } | Event::MessageEdited { message } => Some(message.peer),
        Event::MessagesDeleted { peer, .. } | Event::ReadHistory { peer, .. } => Some(*peer),
        Event::Typing { peer, .. } => Some(*peer),
        _ => None,
    }
}

/// The state of the interface and the backend that fills it.
pub struct Runtime<B: Backend> {
    backend: B,
    shared: Arc<Shared>,
    queue: VecDeque<Command>,
    clock: Box<dyn Fn() -> i32 + Send>,
}

impl<B: Backend> Runtime<B> {
    pub fn new(backend: B, state: AppState) -> Runtime<B> {
        Runtime::with_clock(backend, state, Box::new(system_now))
    }

    pub fn with_clock(
        backend: B,
        state: AppState,
        clock: Box<dyn Fn() -> i32 + Send>,
    ) -> Runtime<B> {
        let mut state = state;
        state.set_now(clock());
        Runtime { backend, shared: Shared::new(state), queue: VecDeque::new(), clock }
    }

    pub fn shared(&self) -> Arc<Shared> {
        self.shared.clone()
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }

    /// Applies an action and carries out whatever it asks for.
    pub fn dispatch(&mut self, action: Action) {
        let commands = self.shared.dispatch(action);
        self.queue.extend(commands);
        self.run();
    }

    /// Applies an action given as JSON. Returns whether it was understood.
    pub fn dispatch_text(&mut self, text: &str) -> bool {
        let parsed =
            Json::parse(text).map_err(|error| error.to_string()).and_then(|json| action_from_json(&json));
        match parsed {
            Ok(action) => {
                self.dispatch(action);
                true
            }
            Err(why) => {
                self.emit(Event::Error { message: format!("Invalid action: {}", why) });
                false
            }
        }
    }

    /// Carries out the commands that are waiting.
    pub fn run(&mut self) {
        let mut budget = 64;
        while let Some(command) = self.queue.pop_front() {
            if budget == 0 {
                break;
            }
            budget -= 1;
            self.execute(command);
        }
    }

    /// Reads what the server sent and moves the clock on.
    pub fn poll(&mut self, timeout: Duration) {
        if self.backend.is_connected() {
            match self.backend.poll(timeout) {
                Ok(updates) => {
                    for parsed in updates {
                        self.absorb(parsed);
                    }
                }
                Err(error) => self.lost(error),
            }
        }
        self.tick();
    }

    pub fn tick(&mut self) {
        let commands = self.shared.tick((self.clock)());
        self.queue.extend(commands);
    }

    fn emit(&mut self, event: Event) {
        let commands = self.shared.apply(event);
        self.queue.extend(commands);
    }

    fn connect(&mut self) -> Result<(), ClientError> {
        if self.backend.is_connected() {
            return Ok(());
        }
        self.emit(Event::Connection(ConnectionState::Connecting));
        match self.backend.connect() {
            Ok(()) => {
                self.emit(Event::Connection(ConnectionState::Ready));
                Ok(())
            }
            Err(error) => {
                self.emit(Event::Connection(ConnectionState::Disconnected));
                Err(error)
            }
        }
    }

    /// Reports an error to the user.
    fn fail(&mut self, error: ClientError) {
        match &error {
            // The key is no longer good for anything: sign in again.
            ClientError::Rpc(rpc)
                if matches!(
                    rpc.kind,
                    RpcErrorKind::AuthKeyUnregistered | RpcErrorKind::UserDeactivated
                ) =>
            {
                self.backend.forget();
                self.emit(Event::LoggedOut);
            }
            ClientError::Closed | ClientError::Io(_) | ClientError::Timeout => {
                self.backend.disconnect();
                self.emit(Event::Connection(ConnectionState::Disconnected));
                self.emit(Event::Error { message: describe(&error) });
            }
            _ => self.emit(Event::Error { message: describe(&error) }),
        }
    }

    /// An error that is not worth a message, such as a read receipt that
    /// could not be delivered.
    fn quiet(&mut self, error: ClientError) {
        match error {
            ClientError::Closed | ClientError::Io(_) | ClientError::Timeout => {
                self.backend.disconnect();
                self.emit(Event::Connection(ConnectionState::Disconnected));
            }
            other => self.fail(other),
        }
    }

    /// The connection went away while nothing was being sent.
    fn lost(&mut self, error: ClientError) {
        self.backend.disconnect();
        self.emit(Event::Connection(ConnectionState::Disconnected));
        if !matches!(error, ClientError::Closed | ClientError::Io(_) | ClientError::Timeout) {
            self.emit(Event::Error { message: describe(&error) });
        }
    }

    fn execute(&mut self, command: Command) {
        match command {
            Command::SendCode { phone } => {
                if let Err(error) = self.connect() {
                    self.emit(Event::Error { message: describe(&error) });
                    return;
                }
                match self.backend.send_code(&phone) {
                    Ok(CodeSent::Sent { phone_code_hash }) => {
                        self.emit(Event::CodeSent { phone_code_hash })
                    }
                    Ok(CodeSent::Authorized(user)) => self.emit(Event::SignedIn { user }),
                    Err(error) => self.fail(error),
                }
            }
            Command::SignIn { phone, phone_code_hash, code } => {
                if let Err(error) = self.connect() {
                    self.emit(Event::Error { message: describe(&error) });
                    return;
                }
                match self.backend.sign_in(&phone, &phone_code_hash, &code) {
                    Ok(SignIn::Authorized(user)) => self.emit(Event::SignedIn { user }),
                    Ok(SignIn::SignUpRequired) => {
                        self.emit(Event::SignUpRequired { phone_code_hash })
                    }
                    Err(error) => self.fail(error),
                }
            }
            Command::CheckPassword { .. } => {
                self.emit(Event::Error { message: "Two-step verification is not supported by the legacy backend".to_string() });
            }
            Command::SignUp { phone, phone_code_hash, first_name, last_name } => {
                if let Err(error) = self.connect() {
                    self.emit(Event::Error { message: describe(&error) });
                    return;
                }
                match self.backend.sign_up(&phone, &phone_code_hash, &first_name, &last_name) {
                    Ok(user) => self.emit(Event::SignedUp { user }),
                    Err(error) => self.fail(error),
                }
            }
            Command::LogOut => {
                // Whatever the server says, the user is signed out here.
                let _ = self.backend.log_out();
                self.emit(Event::LoggedOut);
            }
            Command::LoadDialogs { limit } => {
                if let Err(error) = self.connect() {
                    self.emit(Event::Error { message: describe(&error) });
                    return;
                }
                match self.backend.dialogs(limit) {
                    Ok(chats) => self.emit(Event::Dialogs { chats }),
                    Err(error) => self.fail(error),
                }
            }
            Command::LoadHistory { peer, limit, offset_id } => {
                if let Err(error) = self.connect() {
                    self.emit(Event::Error { message: describe(&error) });
                    return;
                }
                match self.backend.history(peer, limit, offset_id) {
                    Ok(history) => self.emit(Event::History {
                        peer,
                        messages: history.messages,
                        more: history.more,
                    }),
                    Err(error) => {
                        self.fail(error);
                        // Take the spinner away.
                        self.emit(Event::History { peer, messages: Vec::new(), more: false });
                    }
                }
            }
            Command::SendMessage { peer, text, local_id } => {
                let sent = match self.connect() {
                    Ok(()) => {
                        let random_id = self.backend.random_id();
                        self.backend.send_message(peer, &text, random_id)
                    }
                    Err(error) => Err(error),
                };
                match sent {
                    Ok(sent) => {
                        self.emit(Event::MessageSent { peer, local_id, id: sent.id, date: sent.date })
                    }
                    Err(error) => self.emit(Event::MessageFailed {
                        peer,
                        local_id,
                        error: describe(&error),
                    }),
                }
            }
            Command::ReadHistory { peer, max_id } => {
                if !self.backend.is_connected() {
                    return;
                }
                if let Err(error) = self.backend.read_history(peer, max_id) {
                    self.quiet(error);
                }
            }
            Command::DeleteMessages { peer, ids } => {
                if !self.backend.is_connected() {
                    return;
                }
                match self.backend.delete_messages(peer, &ids) {
                    Ok(()) => self.emit(Event::MessagesDeleted { peer, ids }),
                    Err(error) => self.fail(error),
                }
            }
        }
    }

    /// Turns what the server sent into events of the interface.
    ///
    /// The updates of one packet are applied in the order the server sent
    /// them, because what one of them means can depend on the ones before
    /// it: a deletion names no chat, so the chat is looked up among the
    /// messages that are loaded at that moment.
    fn absorb(&mut self, parsed: ParsedUpdates) {
        let directory = self.backend.directory();
        let mut translated = Vec::new();
        let mut fresh: Vec<Chat> = Vec::new();
        for update in &parsed.events {
            let Some(item) = convert::translate_update(update, directory) else { continue };
            if let Translated::Event(event) = &item {
                if let Some(peer) = peer_of(event) {
                    self.note_chat(peer, directory, &mut fresh);
                }
            }
            translated.push(item);
        }

        for item in translated {
            match item {
                Translated::Event(Event::NewMessage { message, chat }) => {
                    // A message of a chat that is not in the list brings
                    // it along.
                    let known = self.shared.with_state(|state| state.chat(message.peer).is_some());
                    let chat = if known {
                        chat
                    } else {
                        fresh.iter().find(|known| known.peer == message.peer).cloned().or(chat)
                    };
                    self.emit(Event::NewMessage { message, chat });
                }
                Translated::Event(event) => self.emit(event),
                Translated::Deleted { peer: Some(peer), ids } => {
                    self.emit(Event::MessagesDeleted { peer, ids })
                }
                Translated::Deleted { peer: None, ids } => {
                    let peers: Vec<PeerId> = self.shared.with_state(|state| {
                        state
                            .messages
                            .iter()
                            .filter(|(_, list)| {
                                list.iter().any(|message| ids.contains(&message.id))
                            })
                            .map(|(peer, _)| *peer)
                            .collect()
                    });
                    for peer in peers {
                        self.emit(Event::MessagesDeleted { peer, ids: ids.clone() });
                    }
                }
            }
        }

        if !fresh.is_empty() {
            let chats = self.shared.with_state(|state| {
                let mut chats = state.chats.clone();
                for chat in &fresh {
                    if !chats.iter().any(|known| known.peer == chat.peer) {
                        chats.push(chat.clone());
                    }
                }
                chats
            });
            self.emit(Event::Dialogs { chats });
        }
    }

    fn note_chat(&self, peer: PeerId, directory: &Directory, fresh: &mut Vec<Chat>) {
        if fresh.iter().any(|chat| chat.peer == peer) {
            return;
        }
        if self.shared.with_state(|state| state.chat(peer).is_some()) {
            return;
        }
        if let Some(chat) = directory.chat_for(peer) {
            fresh.push(chat);
        }
    }
}
