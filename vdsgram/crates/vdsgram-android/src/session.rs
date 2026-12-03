//! A session: a runtime on a worker thread, and the handle the host holds.
//!
//! The worker owns the backend, so every request to a datacenter happens
//! off the caller's thread. The host posts actions, reads the view tree
//! and waits for changes; nothing ever calls back into the host, which is
//! what keeps the JNI layer free of thread attachments.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use vdsgram_ui::json::Json;
use vdsgram_ui::protocol::action_from_json;
use vdsgram_ui::{AppState, Theme};

use crate::backend::{Backend, ClientBackend};
use crate::config::Config;
use crate::runtime::{system_now, Runtime, Shared};

/// How long one read from the socket waits. It also bounds how long an
/// action waits while the worker is listening.
pub const POLL_TIMEOUT: Duration = Duration::from_millis(200);
/// How often the clock moves on while nothing is connected.
pub const IDLE_TIMEOUT: Duration = Duration::from_millis(1000);

/// Something for the worker to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    /// An action of the user, as JSON.
    Action(String),
    /// Stop the worker.
    Stop,
}

// Reserve each normalized session directory until its worker actually exits,
// including after nativeClose has returned. This prevents two JNI sessions
// in this process from sharing SQLite state and Telegram authorization keys.
static GRAMMERS_DIRS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
struct DirectoryReservation(PathBuf);
impl DirectoryReservation {
    fn acquire(directory: &std::path::Path) -> Result<Self, String> {
        std::fs::create_dir_all(directory).map_err(|e| format!("cannot create data directory: {e}"))?;
        let path = directory.canonicalize().map_err(|e| format!("cannot resolve data directory: {e}"))?;
        let mut active = GRAMMERS_DIRS.get_or_init(|| Mutex::new(HashSet::new())).lock().unwrap_or_else(|e| e.into_inner());
        if !active.insert(path.clone()) { return Err("grammers session is already open or still closing".into()); }
        Ok(Self(path))
    }
}
impl Drop for DirectoryReservation {
    fn drop(&mut self) {
        GRAMMERS_DIRS.get_or_init(|| Mutex::new(HashSet::new())).lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// A running session.
pub struct Session {
    shared: Arc<Shared>,
    jobs: Option<Sender<Job>>,
    _worker: Option<JoinHandle<()>>,
}

impl Session {
    /// Starts a session on a new thread.
    pub fn spawn<B: Backend + 'static>(backend: B, state: AppState) -> Result<Session, String> {
        Session::spawn_with(backend, state, Box::new(system_now))
    }

    /// Starts a session with a clock of its own.
    pub fn spawn_with<B: Backend + 'static>(
        backend: B,
        state: AppState,
        clock: Box<dyn Fn() -> i32 + Send>,
    ) -> Result<Session, String> {
        let runtime = Runtime::with_clock(backend, state, clock);
        let shared = runtime.shared();
        let (jobs, inbox) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("vdsgram".to_string())
            .spawn(move || run_worker(runtime, inbox))
            .map_err(|error| format!("cannot start the worker thread: {}", error))?;
        Ok(Session { shared, jobs: Some(jobs), _worker: Some(worker) })
    }

    /// Starts the experimental grammers worker. It uses a separate SQLite
    /// session and never falls back to the legacy transport.
    pub fn spawn_grammers(config: &Config, state: AppState) -> Result<Session, String> {
        if config.test_mode || config.dc_id != 0 {
            return Err("grammers backend does not support test mode or custom datacenters yet".into());
        }
        let directory = config.data_dir.as_ref().ok_or("grammers backend requires a data directory")?;
        let reservation = DirectoryReservation::acquire(directory)?;
        let shared = Shared::new(state);
        let worker_shared = shared.clone();
        let config = config.clone();
        let (jobs, inbox) = mpsc::channel();
        let worker = thread::Builder::new().name("vdsgram-grammers".into())
            .spawn(move || {
                let _reservation = reservation;
                crate::grammers_worker::run(config, worker_shared, inbox);
            })
            .map_err(|e| format!("cannot start grammers worker: {e}"))?;
        Ok(Session { shared, jobs: Some(jobs), _worker: Some(worker) })
    }

    /// A session whose worker the host runs itself with [`run_worker`].
    pub fn attached(shared: Arc<Shared>, jobs: Sender<Job>) -> Session {
        Session { shared, jobs: Some(jobs), _worker: None }
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    /// Posts an action. The action is checked before it is queued, so a
    /// malformed one is refused right away.
    pub fn send(&self, action: &str) -> Result<(), String> {
        let json = Json::parse(action).map_err(|error| error.to_string())?;
        action_from_json(&json)?;
        self.post(Job::Action(action.to_string()))
    }

    /// Posts an action without checking it.
    pub fn post(&self, job: Job) -> Result<(), String> {
        let jobs = self.jobs.as_ref().ok_or("the session is not running")?;
        jobs.send(job).map_err(|_| "the session has stopped".to_string())
    }

    /// Asks the worker to stop. A request that is already on its way is
    /// not interrupted, so the caller is not kept waiting for it.
    pub fn close(&mut self) {
        if let Some(jobs) = self.jobs.take() {
            let _ = jobs.send(Job::Stop);
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.close();
    }
}

/// The loop of the worker: take the actions that are waiting, then either
/// listen to the server or sleep until something happens.
pub fn run_worker<B: Backend>(mut runtime: Runtime<B>, jobs: Receiver<Job>) {
    loop {
        let mut stop = false;
        loop {
            match jobs.try_recv() {
                Ok(Job::Action(text)) => {
                    runtime.dispatch_text(&text);
                }
                Ok(Job::Stop) | Err(TryRecvError::Disconnected) => {
                    stop = true;
                    break;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if stop {
            break;
        }
        if runtime.backend().is_connected() {
            runtime.poll(POLL_TIMEOUT);
        } else {
            match jobs.recv_timeout(IDLE_TIMEOUT) {
                Ok(Job::Action(text)) => {
                    runtime.dispatch_text(&text);
                }
                Ok(Job::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => runtime.tick(),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The sessions of the process
// ---------------------------------------------------------------------------

static SESSIONS: OnceLock<Mutex<HashMap<i64, Session>>> = OnceLock::new();
static NEXT_HANDLE: AtomicI64 = AtomicI64::new(1);

fn sessions() -> &'static Mutex<HashMap<i64, Session>> {
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Opens a session for the Android app and returns its handle.
pub fn open(config: &Config) -> Result<i64, String> {
    let mut state = AppState::new();
    state.theme = if config.dark { Theme::dark() } else { Theme::light() };
    let session = Session::spawn(ClientBackend::new(config), state)?;
    Ok(register(session))
}

/// Opens an explicitly opted-in grammers session.
pub fn open_grammers(config: &Config) -> Result<i64, String> {
    let mut state = AppState::new();
    state.theme = if config.dark { Theme::dark() } else { Theme::light() };
    Ok(register(Session::spawn_grammers(config, state)?))
}

/// Adds a session to the process and returns its handle.
pub fn register(session: Session) -> i64 {
    let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    sessions().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(handle, session);
    handle
}

/// The state of a session.
pub fn shared(handle: i64) -> Option<Arc<Shared>> {
    sessions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&handle)
        .map(|session| session.shared().clone())
}

/// The worker of a session.
pub fn sender(handle: i64) -> Option<Sender<Job>> {
    sessions()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&handle)
        .and_then(|session| session.jobs.clone())
}

/// Stops a session. Returns whether the handle was one.
pub fn close(handle: i64) -> bool {
    let session =
        sessions().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&handle);
    match session {
        Some(mut session) => {
            session.close();
            true
        }
        None => false,
    }
}

/// How many sessions are open.
pub fn open_count() -> usize {
    sessions().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).len()
}

#[cfg(test)]
mod reservation_tests {
    use super::*;
    #[test]
    fn same_directory_cannot_be_reserved_twice() {
        let dir = std::env::temp_dir().join(format!("vdsgram-reservation-{}", std::process::id()));
        let first = DirectoryReservation::acquire(&dir).unwrap();
        assert!(DirectoryReservation::acquire(&dir.join(".")).is_err());
        drop(first);
        assert!(DirectoryReservation::acquire(&dir).is_ok());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
