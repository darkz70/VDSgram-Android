//! Experimental grammers worker for the existing JNI session API.
//!
//! It runs all networking on the session's worker thread and is selected
//! only by `"backend":"grammers"` in the native configuration. Broadcast
//! channels are withheld until sponsored-message support is available. The old backend remains the default during migration.

use std::collections::VecDeque;
use std::sync::{mpsc::{Receiver, TryRecvError}, Arc};
use std::time::Duration;

use vdsgram_telegram::{self as tg, Account, LoginResult, PeerKind, Settings, StreamEvent, Telegram};
use vdsgram_ui::{ChatKind, Command, ConnectionState, Event, PeerId, User};

use crate::{config::Config, runtime::{system_now, Shared}, session::Job};

const IDLE: Duration = Duration::from_millis(100);

fn ui_account(account: Account) -> User {
    User { id: account.id, first_name: account.first_name, last_name: account.last_name,
        username: account.username, phone: None, bot: false, online: None }
}


struct Worker {
    shared: Arc<Shared>,
    pending: VecDeque<Command>,
    telegram: Telegram,
    timeout: Duration,
    updates_started: bool,
    signed_out: bool,
}

impl Worker {
    fn peer(&self, peer: PeerId) -> Result<tg::PeerId, String> {
        let id = tg::ui::telegram_peer_id(peer).ok_or("invalid peer ID")?;
        if id.kind() == PeerKind::Channel {
            let is_group = self.shared.with_state(|state| state.chats.iter().any(|chat| chat.peer == peer && chat.kind == ChatKind::Group));
            if !is_group { return Err("Broadcast channels are not supported until sponsored messages are implemented".into()); }
        }
        Ok(id)
    }

    fn emit(&mut self, event: Event) {
        self.pending.extend(self.shared.apply(event));
    }

    async fn start_updates(&mut self) {
        if !self.updates_started {
            match tokio::time::timeout(self.timeout, self.telegram.start_updates()).await {
                Ok(Ok(())) => self.updates_started = true,
                Ok(Err(error)) => self.emit(Event::Error { message: format!("Cannot start updates: {error}") }),
                Err(_) => self.emit(Event::Error { message: "Starting updates timed out; reopen the session".into() }),
            }
        }
    }

    async fn signed_in(&mut self, account: Account) {
        self.emit(Event::SignedIn { user: ui_account(account) });
        self.start_updates().await;
    }

    async fn execute(&mut self, command: Command) {
        let timeout = self.timeout;
        let result: Result<Option<Event>, String> = match command {
            Command::SendCode { phone } => match tokio::time::timeout(timeout, self.telegram.request_code(&phone)).await {
                Ok(Ok(())) => Ok(Some(Event::CodeSent { phone_code_hash: "active".into() })),
                Ok(Err(e)) => Err(e.to_string()),
                Err(_) => Err("Code request timed out; please request a new code".into()),
            },
            Command::SignIn { code, .. } => match tokio::time::timeout(timeout, self.telegram.submit_code(&code)).await {
                Ok(Ok(LoginResult::Authorized(account))) => { self.signed_in(account).await; Ok(None) },
                Ok(Ok(LoginResult::PasswordRequired { hint })) => Ok(Some(Event::PasswordRequired { hint })),
                Ok(Err(e)) => Err(e.to_string()),
                Err(_) => Err("Sign-in timed out; restart login".into()),
            },
            Command::CheckPassword { password } => match tokio::time::timeout(timeout, self.telegram.submit_password(&password)).await {
                Ok(Ok(account)) => { self.signed_in(account).await; Ok(None) },
                Ok(Err(e)) => Err(e.to_string()),
                Err(_) => Err("Password request timed out; restart login".into()),
            },
            Command::SignUp { .. } => Err("Create an account using an official Telegram app first".into()),
            Command::LogOut => match tokio::time::timeout(timeout, self.telegram.log_out()).await {
                Ok(Ok(())) => {
                    self.signed_out = true;
                    Ok(Some(Event::LoggedOut))
                }
                Ok(Err(e)) => Err(format!("Logout failed; session may still be active: {e}")),
                Err(_) => Err("Logout timed out; the server result is unknown. Reopen the app and check active sessions".into()),
            },
            Command::LoadDialogs { limit } => match tokio::time::timeout(timeout, self.telegram.dialogs(limit.clamp(1, 100) as usize)).await {
                Ok(Ok(dialogs)) => {
                    let now = system_now();
                    let chats = dialogs.iter().filter(|dialog| !matches!(dialog.peer, tg::Peer::Channel(_)))
                        .filter_map(|dialog| tg::ui::dialog(dialog, now)).collect();
                    Ok(Some(Event::Dialogs { chats }))
                }
                Ok(Err(e)) => Err(e.to_string()),
                Err(_) => Err("Loading dialogs timed out".into()),
            },
            Command::LoadHistory { peer: ui_peer, limit, offset_id } => {
                let result = match self.peer(ui_peer) {
                    Ok(id) => match tokio::time::timeout(timeout, self.telegram.history(id, limit.clamp(1, 100) as usize, offset_id)).await {
                        Ok(Ok(history)) => Ok(Some(Event::History { peer: ui_peer, messages: history.messages.iter().filter_map(|m| tg::ui::message(m, 0)).collect(), more: history.more })),
                        Ok(Err(e)) => Err(e.to_string()),
                        Err(_) => Err("Loading history timed out".into()),
                    },
                    Err(e) => Err(e),
                };
                if result.is_err() { self.emit(Event::History { peer: ui_peer, messages: Vec::new(), more: true }); }
                result
            }
            Command::SendMessage { peer: ui_peer, text, local_id } => {
                let result = match self.peer(ui_peer) {
                    Ok(id) => match tokio::time::timeout(timeout, self.telegram.send_message(id, &text)).await {
                        Ok(Ok(message)) => Ok(Some(Event::MessageSent { peer: ui_peer, local_id, id: message.id(), date: message.date().timestamp() as i32 })),
                        Ok(Err(e)) => Err(e.to_string()),
                        Err(_) => Err("Send timed out; it may have been delivered. Check the chat before retrying".into()),
                    },
                    Err(e) => Err(e),
                };
                match result {
                    Ok(event) => Ok(event),
                    Err(error) => Ok(Some(Event::MessageFailed { peer: ui_peer, local_id, error })),
                }
            }
            Command::ReadHistory { peer: ui_peer, max_id } => match self.peer(ui_peer) {
                Ok(id) => match tokio::time::timeout(timeout, self.telegram.read_history(id, max_id)).await {
                    Ok(Ok(())) => Ok(None), Ok(Err(e)) => Err(e.to_string()), Err(_) => Err("Read receipt timed out".into()),
                },
                Err(e) => Err(e),
            },
            Command::DeleteMessages { peer: ui_peer, ids } => match self.peer(ui_peer) {
                Ok(id) => match tokio::time::timeout(timeout, self.telegram.delete_messages(id, &ids)).await {
                    Ok(Ok(())) => Ok(Some(Event::MessagesDeleted { peer: ui_peer, ids })),
                    Ok(Err(e)) => Err(e.to_string()),
                    Err(_) => Err("Delete timed out; its result is unknown. Reload the chat".into()),
                },
                Err(e) => Err(e),
            },
        };
        match result {
            Ok(Some(event)) => self.emit(event),
            Ok(None) => {},
            Err(message) => self.emit(Event::Error { message }),
        }
    }

    fn update(&mut self, event: StreamEvent) {
        match event {
            StreamEvent::ResyncRequired => {
                self.pending.push_back(Command::LoadDialogs { limit: 40 });
                // Existing UI state merges history rather than replacing it, so
                // do not claim that a refresh recovers deleted messages.
                self.emit(Event::Error { message: "Updates may have been missed; reopen chats to refresh".into() });
            }
            StreamEvent::Disconnected(message) => {
                self.updates_started = false;
                self.emit(Event::Connection(ConnectionState::Disconnected));
                self.emit(Event::Error { message: format!("Updates stopped: {message}") });
            }
            StreamEvent::Update(update) => self.update_message(update),
        }
    }

    fn update_message(&mut self, update: grammers_client::update::Update) {
        use grammers_client::update::Update;
        match update {
            Update::NewMessage(raw) => {
                let raw = raw.into_inner();
                if let Some(message) = tg::ui::message(&raw, 0) {
                    let chat = raw.peer().and_then(tg::ui::chat);
                    if message.peer.kind != vdsgram_ui::PeerKind::Channel || chat.as_ref().is_some_and(|chat| chat.kind == ChatKind::Group) {
                        self.emit(Event::NewMessage { message, chat });
                    }
                }
            }
            Update::MessageEdited(raw) => {
                let raw = raw.into_inner();
                if let Some(message) = tg::ui::message(&raw, 0) {
                    let allowed = message.peer.kind != vdsgram_ui::PeerKind::Channel || raw.peer().and_then(tg::ui::chat).is_some_and(|chat| chat.kind == ChatKind::Group);
                    if allowed { self.emit(Event::MessageEdited { message }); }
                }
            }
            Update::MessageDeleted(raw) => {
                let ids = raw.messages().to_vec();
                let channel = raw.channel_id();
                let peers = self.shared.with_state(|state| state.messages.iter()
                    .filter(|(peer, messages)| match channel {
                        Some(id) => peer.kind == vdsgram_ui::PeerKind::Channel && peer.id == id,
                        None => peer.kind != vdsgram_ui::PeerKind::Channel && messages.iter().any(|message| ids.contains(&message.id)),
                    })
                    .map(|(peer, _)| *peer).collect::<Vec<_>>());
                for peer in peers { self.emit(Event::MessagesDeleted { peer, ids: ids.clone() }); }
            }
            _ => {}
        }
    }
}

/// Runs until the host closes the session. Network requests have a bounded
/// timeout and the JNI caller never waits for them on its own thread.
pub fn run(config: Config, shared: Arc<Shared>, jobs: Receiver<Job>) {
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => { shared.apply(Event::Error { message: format!("Cannot start network runtime: {error}") }); return; }
    };
    let path = match &config.data_dir { Some(dir) => dir.join("grammers.session"), None => return };
    let timeout = Duration::from_millis(config.timeout_ms);
    let settings = Settings { api_id: config.api_id, api_hash: config.api_hash, session_path: path.clone() };
    let report = shared.clone();
    let signed_out = runtime.block_on(async move {
        shared.apply(Event::Connection(ConnectionState::Connecting));
        let telegram = match Telegram::open(settings).await {
            Ok(telegram) => telegram,
            Err(error) => { shared.apply(Event::Connection(ConnectionState::Disconnected)); shared.apply(Event::Error { message: error.to_string() }); return false; }
        };
        let mut worker = Worker { shared, pending: VecDeque::new(), telegram, timeout, updates_started: false, signed_out: false };
        match tokio::time::timeout(timeout, worker.telegram.is_authorized()).await {
            Ok(Ok(authorized)) => {
                worker.emit(Event::Connection(ConnectionState::Ready));
                if authorized {
                    match tokio::time::timeout(timeout, worker.telegram.me()).await {
                        Ok(Ok(account)) => worker.signed_in(account).await,
                        Ok(Err(e)) => worker.emit(Event::Error { message: e.to_string() }),
                        Err(_) => worker.emit(Event::Error { message: "Loading account timed out".into() }),
                    }
                }
            }
            Ok(Err(e)) => { worker.emit(Event::Connection(ConnectionState::Disconnected)); worker.emit(Event::Error { message: e.to_string() }); }
            Err(_) => { worker.emit(Event::Connection(ConnectionState::Disconnected)); worker.emit(Event::Error { message: "Connecting to Telegram timed out".into() }); }
        }
        'worker: loop {
            for _ in 0..64 {
                match jobs.try_recv() {
                    Ok(Job::Action(text)) => match vdsgram_ui::Json::parse(&text).map_err(|e| e.to_string()).and_then(|json| vdsgram_ui::action_from_json(&json)) {
                        Ok(action) => worker.pending.extend(worker.shared.dispatch(action)),
                        Err(error) => worker.emit(Event::Error { message: format!("Invalid action: {error}") }),
                    },
                    Ok(Job::Stop) | Err(TryRecvError::Disconnected) => break 'worker,
                    Err(TryRecvError::Empty) => break,
                }
            }
            for _ in 0..64 {
                match worker.pending.pop_front() {
                    Some(command) => {
                        worker.execute(command).await;
                        if worker.signed_out {
                            worker.emit(Event::Connection(ConnectionState::Disconnected));
                            worker.emit(Event::Error { message: "Signed out. Close and reopen this session to sign in again.".into() });
                            break 'worker;
                        }
                    },
                    None => break,
                }
            }
            worker.pending.extend(worker.shared.tick(system_now()));
            if worker.updates_started {
                match tokio::time::timeout(IDLE, worker.telegram.next_update()).await {
                    Ok(Ok(Some(event))) => worker.update(event),
                    Ok(Ok(None)) | Ok(Err(_)) => { worker.updates_started = false; worker.emit(Event::Connection(ConnectionState::Disconnected)); }
                    Err(_) => {}
                }
            } else {
                tokio::time::sleep(IDLE).await;
            }
        }
        worker.signed_out
    });
    // SQLite handles and update tasks must be shut down before deleting files.
    drop(runtime);
    if signed_out {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut name = path.as_os_str().to_os_string();
            name.push(suffix);
            if let Err(error) = std::fs::remove_file(std::path::PathBuf::from(name)) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    report.apply(Event::Error { message: format!("Signed out, but could not remove local session data: {error}") });
                }
            }
        }
    }
}
