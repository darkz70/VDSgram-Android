//! Telegram session and interactive authorization built on grammers.
//!
//! A session file contains an authorization key and must remain private.
//! Never open the same file concurrently with two Telegram clients. A
//! `Telegram` must be created and used on a running Tokio runtime, which must
//! remain alive while its sender pool is running.

#![forbid(unsafe_code)]

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use grammers_client::client::{LoginToken, PasswordToken};
use grammers_client::{Client, SenderPool, SignInError, InvocationError};
use grammers_client::sender::SenderPoolHandle;
use grammers_session::storages::SqliteSession;
pub use grammers_session::types::{PeerId, PeerKind, PeerRef};
pub use grammers_client::{message::Message, peer::{Dialog, Peer}};
use tokio::task::JoinHandle;

pub mod ui;
mod messages;
mod sponsored;
mod updates;
pub use updates::StreamEvent;
pub use messages::History;

/// Connection settings. The session file must not be shared with another
/// running client. Credentials are never printed by this type.
pub struct Settings {
    pub api_id: i32,
    pub api_hash: String,
    pub session_path: PathBuf,
}

/// An account returned after successful authorization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub id: i64,
    pub first_name: String,
    pub last_name: String,
    pub username: Option<String>,
}

fn account(user: &grammers_client::peer::User) -> Result<Account, Error> {
    Ok(Account {
        id: user.id().bare_id().ok_or_else(|| Error::State("account has no identifier".into()))?,
        first_name: user.first_name().unwrap_or_default().to_owned(),
        last_name: user.last_name().unwrap_or_default().to_owned(),
        username: user.username().map(str::to_owned),
    })
}

#[derive(Debug)]
pub enum Error {
    Configuration(String),
    Session(String),
    Network(String),
    State(String),
    InvalidCode,
    InvalidPassword,
    SignUpRequired,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Configuration(s) | Self::Session(s) | Self::Network(s) | Self::State(s) => f.write_str(s),
            Self::InvalidCode => f.write_str("invalid or expired login code"),
            Self::InvalidPassword => f.write_str("incorrect two-step verification password"),
            Self::SignUpRequired => f.write_str("register this phone number with an official Telegram app first"),
        }
    }
}
impl std::error::Error for Error {}

/// The result of submitting a login code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoginResult {
    Authorized(Account),
    PasswordRequired { hint: Option<String> },
}

enum Challenge {
    Code(LoginToken),
    Password(PasswordToken),
}

/// A raw MTProto connection used by another Telegram client implementation.
///
/// grammers performs the transport encryption, the authorization-key
/// negotiation and the MTProto framing; the caller sends the serialized bodies
/// of its own TL layer and parses the answers itself. A session that is used by
/// a [`RawSession`] must not be opened by [`Telegram`] at the same time.
pub struct RawSession {
    handle: SenderPoolHandle,
    session: Arc<SqliteSession>,
    updates: std::sync::Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<grammers_session::updates::UpdatesLike>>>,
    runner: JoinHandle<()>,
}

impl RawSession {
    /// Opens a durable session for raw traffic. The Tokio runtime must be
    /// entered before calling this function.
    pub async fn open(settings: Settings) -> Result<Self, Error> {
        if settings.api_id <= 0 {
            return Err(Error::Configuration("Telegram API ID is required".into()));
        }
        if settings.session_path.as_os_str().is_empty() {
            return Err(Error::Configuration("session path is empty".into()));
        }
        if let Some(parent) = settings.session_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| Error::Session(e.to_string()))?;
        }
        protect_session_file(&settings.session_path)?;
        let session = Arc::new(SqliteSession::open(&settings.session_path).await
            .map_err(|e| Error::Session(e.to_string()))?);
        let SenderPool { runner, handle, updates } = SenderPool::new(session.clone(), settings.api_id);
        let runner = tokio::spawn(runner.run());
        Ok(Self { handle: handle.thin, session, updates: std::sync::Mutex::new(Some(updates)), runner })
    }

    /// The datacenter that holds the current authorization key.
    pub fn home_dc(&self) -> Result<i32, Error> {
        use grammers_session::Session as _;
        self.session.home_dc_id().map_err(|e| Error::Session(e.to_string()))
    }

    /// True when a permanent authorization key is stored for the home DC.
    pub fn has_auth_key(&self) -> bool {
        use grammers_session::Session as _;
        self.home_dc().ok().and_then(|dc| self.session.dc_option(dc).ok().flatten())
            .map(|option| option.auth_key.is_some()).unwrap_or(false)
    }

    /// Sends one serialized TL function and returns the raw serialized answer.
    pub async fn invoke(&self, dc: i32, body: &[u8]) -> Result<Vec<u8>, RawError> {
        self.handle
            .invoke_in_dc(dc, body.to_vec())
            .await
            .map_err(RawError::from)
    }

    /// Takes over the account of another client: the key of the signed-in user
    /// and the datacenter that holds it. An existing key is never replaced.
    pub async fn import_auth_key(&self, dc_id: i32, auth_key: [u8; 256]) -> Result<(), Error> {
        use grammers_session::Session as _;
        if self.has_auth_key() {
            return Ok(());
        }
        let mut option = match self.session.dc_option(dc_id) {
            Ok(Some(option)) => option,
            _ => return Err(Error::State(format!("unknown datacenter {dc_id}"))),
        };
        option.auth_key = Some(auth_key);
        let _ = self.session.set_dc_option(&option).await;
        let _ = self.session.set_home_dc_id(dc_id).await;
        Ok(())
    }

    /// Takes the update stream once; later calls return `None`.
    pub fn take_updates(
        &self,
    ) -> Option<tokio::sync::mpsc::UnboundedReceiver<grammers_session::updates::UpdatesLike>> {
        self.updates.lock().ok().and_then(|mut slot| slot.take())
    }

    /// The next container the server pushes over this connection, serialized
    /// with grammers' own layer. A reconnection means a gap that the host
    /// resolves with its own `updates.getDifference`, so the stream goes on.
    pub async fn next_update(
        &self,
        stream: &mut tokio::sync::mpsc::UnboundedReceiver<grammers_session::updates::UpdatesLike>,
    ) -> Option<Vec<u8>> {
        use grammers_client::tl::Serializable as _;
        loop {
            match stream.recv().await? {
                grammers_session::updates::UpdatesLike::Updates(updates) => {
                    return Some(updates.to_bytes())
                }
                _ => continue,
            }
        }
    }

    /// Stops the connection pool; the session file remains usable.
    pub fn shutdown(self) {
        self.handle.quit();
        self.runner.abort();
    }
}

impl fmt::Debug for RawSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RawSession")
    }
}

/// A failure of a raw request, in the terms the host's client already uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RawError {
    /// The server refused the request with its own code and error name, such
    /// as `420 FLOOD_WAIT_31` or `303 PHONE_MIGRATE_2`.
    Rpc { code: i32, text: String },
    /// The request never reached the server or the answer was unreadable.
    Network(String),
}

impl RawError {
    /// The server's code, or the generic code the host shows for a transport
    /// failure.
    pub fn code(&self) -> i32 {
        match self {
            Self::Rpc { code, .. } => *code,
            Self::Network(_) => 0,
        }
    }
}

impl fmt::Display for RawError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rpc { code, text } => write!(f, "{code} {text}"),
            Self::Network(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for RawError {}

impl From<grammers_client::InvocationError> for RawError {
    fn from(error: grammers_client::InvocationError) -> Self {
        match error {
            InvocationError::Rpc(rpc) => {
                // The client expects one string, as Telegram's own clients send
                // it: the error name with the numeric suffix appended.
                let text = match rpc.value {
                    Some(value) => format!("{}_{}", rpc.name, value),
                    None => rpc.name,
                };
                Self::Rpc { code: rpc.code, text }
            }
            other => Self::Network(other.to_string()),
        }
    }
}

/// Owns the Telegram connection and its in-progress login challenge.
pub struct Telegram {
    client: Client,
    session: Arc<SqliteSession>,
    api_hash: String,
    challenge: Option<Challenge>,
    runner: JoinHandle<()>,
    raw_updates: Option<tokio::sync::mpsc::UnboundedReceiver<grammers_session::updates::UpdatesLike>>,
    updates: Option<Arc<updates::EventBuffer<grammers_client::update::Update>>>,
    updates_task: Option<JoinHandle<()>>,
}

impl Telegram {
    /// Opens a durable production session, without logging in or connecting.
    /// The Tokio runtime must be entered before calling this function.
    pub async fn open(settings: Settings) -> Result<Self, Error> {
        if settings.api_id <= 0 || settings.api_hash.trim().is_empty() {
            return Err(Error::Configuration("Telegram API credentials are required".into()));
        }
        if settings.session_path.as_os_str().is_empty() {
            return Err(Error::Configuration("session path is empty".into()));
        }
        if let Some(parent) = settings.session_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent).map_err(|e| Error::Session(e.to_string()))?;
        }
        protect_session_file(&settings.session_path)?;
        let session = Arc::new(SqliteSession::open(&settings.session_path).await
            .map_err(|e| Error::Session(e.to_string()))?);
        let SenderPool { runner, handle, updates } = SenderPool::new(session.clone(), settings.api_id);
        let client = Client::new(handle);
        Ok(Self {
            client,
            session,
            api_hash: settings.api_hash,
            challenge: None,
            runner: tokio::spawn(runner.run()),
            raw_updates: Some(updates),
            updates: None,
            updates_task: None,
        })
    }

    /// True if the stored session is currently authorized by Telegram.
    pub async fn is_authorized(&self) -> Result<bool, Error> {
        self.client.is_authorized().await.map_err(|e| Error::Network(e.to_string()))
    }

    /// Read the currently authorized account.
    pub async fn me(&self) -> Result<Account, Error> {
        let user = self.client.get_me().await.map_err(|e| Error::Network(e.to_string()))?;
        account(&user)
    }

    /// Revoke this session at Telegram. The caller must disconnect the
    /// client; the caller must drop it and remove its local session file only after the
    /// runtime has shut down. A network error or timeout leaves the result
    /// uncertain, so callers must not assume that the account was signed out.
    pub async fn log_out(&self) -> Result<(), Error> {
        self.client.sign_out().await.map_err(|e| Error::Network(e.to_string()))?;
        Ok(())
    }

    /// Request a login code. This is an explicit account operation, not a
    /// connectivity check. Starting another request invalidates the old one.
    pub async fn request_code(&mut self, phone: &str) -> Result<(), Error> {
        self.challenge = None;
        let phone = phone.trim();
        if phone.is_empty() {
            return Err(Error::Configuration("phone number is empty".into()));
        }
        let token = self.client.request_login_code(phone, &self.api_hash).await
            .map_err(|e| Error::Network(e.to_string()))?;
        self.challenge = Some(Challenge::Code(token));
        Ok(())
    }

    pub async fn submit_code(&mut self, code: &str) -> Result<LoginResult, Error> {
        let token = match &self.challenge {
            Some(Challenge::Code(token)) => token,
            _ => return Err(Error::State("request a login code first".into())),
        };
        match self.client.sign_in(token, code.trim()).await {
            Ok(user) => {
                self.challenge = None;
                Ok(LoginResult::Authorized(account(&user)?))
            }
            Err(SignInError::PasswordRequired(token)) => {
                let hint = token.hint().map(str::to_owned);
                self.challenge = Some(Challenge::Password(token));
                Ok(LoginResult::PasswordRequired { hint })
            }
            Err(SignInError::InvalidCode) => Err(Error::InvalidCode),
            Err(SignInError::SignUpRequired) => {
                self.challenge = None;
                Err(Error::SignUpRequired)
            }
            Err(e) => Err(Error::Network(e.to_string())),
        }
    }

    pub async fn submit_password(&mut self, password: &str) -> Result<Account, Error> {
        let token = match self.challenge.take() {
            Some(Challenge::Password(token)) => token,
            other => {
                self.challenge = other;
                return Err(Error::State("no two-step verification challenge is pending".into()));
            }
        };
        match self.client.check_password(token, password.as_bytes()).await {
            Ok(user) => account(&user),
            Err(SignInError::InvalidPassword(token)) => {
                self.challenge = Some(Challenge::Password(token));
                Err(Error::InvalidPassword)
            }
            // The upstream API consumes the token even on a network error.
            // Ask the caller to restart rather than pretend it can be reused.
            Err(e) => Err(Error::Network(format!("{e}; restart login to retry"))),
        }
    }
}

impl Drop for Telegram {
    fn drop(&mut self) {
        if let Some(task) = self.updates_task.take() { task.abort(); }
        self.client.disconnect();
        self.runner.abort();
    }
}

#[cfg(unix)]
fn protect_session_file(path: &Path) -> Result<(), Error> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let file = std::fs::OpenOptions::new().write(true).create(true).mode(0o600)
        .open(path).map_err(|e| Error::Session(e.to_string()))?;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
        .map_err(|e| Error::Session(e.to_string()))
}

#[cfg(not(unix))]
fn protect_session_file(_path: &Path) -> Result<(), Error> { Ok(()) }

#[cfg(test)]
mod raw_tests {
    use super::*;

    #[tokio::test]
    async fn a_raw_session_opens_at_the_default_datacenter() {
        let dir = std::env::temp_dir().join(format!("vdsgram-raw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let settings = Settings {
            api_id: 1,
            api_hash: String::new(),
            session_path: dir.join("raw.session"),
        };
        let session = RawSession::open(settings).await.expect("open a raw session");
        let dc = session.home_dc().expect("a home datacenter");
        assert!((1..=5).contains(&dc));
        assert!(!session.has_auth_key(), "a new session has no authorization key");
        assert!(session.take_updates().is_some(), "the update stream is available once");
        assert!(session.take_updates().is_none(), "and only once");
        session.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        std::env::temp_dir().join(format!("vdsgram-test-{}-{}", std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()))
    }

    #[tokio::test]
    async fn credentials_are_checked_before_creating_a_session() {
        let path = temp_dir().join("session.sqlite");
        let result = Telegram::open(Settings { api_id: 0, api_hash: String::new(), session_path: path.clone() }).await;
        assert!(matches!(result, Err(Error::Configuration(_))));
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn session_is_persisted_and_wrong_challenges_do_not_connect() {
        let dir = temp_dir();
        let path = dir.join("session.sqlite");
        let mut tg = Telegram::open(Settings { api_id: 123, api_hash: "fake".into(), session_path: path.clone() }).await.unwrap();
        assert!(path.exists());
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(matches!(tg.next_update().await, Err(Error::State(_))));
        assert!(matches!(tg.submit_code("123").await, Err(Error::State(_))));
        assert!(matches!(tg.submit_password("test").await, Err(Error::State(_))));
        assert!(matches!(tg.request_code(" ").await, Err(Error::Configuration(_))));
        drop(tg);
        let _ = std::fs::remove_dir_all(dir);
    }
}
