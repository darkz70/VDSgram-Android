//! What the interface needs from a client, and the client that provides it.
//!
//! [`Backend`] is the seam between the runtime and the network: the runtime
//! turns the actions of the user into commands and the commands into calls
//! of the backend. [`ClientBackend`] is the backend that talks to a
//! datacenter; a test can put anything behind the same trait.

use std::collections::VecDeque;
use std::net::TcpStream;
use std::time::Duration;

use vdsgram_api::{functions, objects, types};
use vdsgram_client::updates::{normalize, parse_updates, ParsedUpdates, UpdateEvent};
use vdsgram_client::dc::find_dc;
use vdsgram_client::{
    builtin_dcs, dcs_from_config, system_now_ms, AppInfo, AuthKeyStore, Client, ClientError,
    ClientOptions, DcConfig, FileKeyStore, MemoryKeyStore, RpcErrorKind,
};
use vdsgram_crypto::SystemRng;
use vdsgram_ui::{Chat, Message, PeerId, PeerKind, User};

use crate::config::Config;
use crate::convert::{self, Directory};

/// The answer to `auth.sendCode`.
#[derive(Clone, Debug, PartialEq)]
pub enum CodeSent {
    /// A code was sent; the hash names it in the next call.
    Sent { phone_code_hash: String },
    /// The account was already signed in on this key.
    Authorized(User),
}

/// The answer to `auth.signIn`.
#[derive(Clone, Debug, PartialEq)]
pub enum SignIn {
    Authorized(User),
    /// The phone number has no account yet.
    SignUpRequired,
}

/// A page of messages.
#[derive(Clone, Debug, PartialEq)]
pub struct History {
    pub messages: Vec<Message>,
    /// Whether older messages exist.
    pub more: bool,
}

/// The message the server accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sent {
    pub id: i32,
    pub date: i32,
}

/// Everything the interface needs from a client.
pub trait Backend: Send {
    /// Whether a connection is open.
    fn is_connected(&self) -> bool;
    /// Opens a connection and makes sure an auth key exists.
    fn connect(&mut self) -> Result<(), ClientError>;
    /// Drops the connection; the auth key is kept.
    fn disconnect(&mut self);
    /// Drops the connection and the auth key: the session is over.
    fn forget(&mut self);
    /// Reads whatever arrived within `timeout`.
    fn poll(&mut self, timeout: Duration) -> Result<Vec<ParsedUpdates>, ClientError>;
    /// A random 64 bit value, the `random_id` of a message.
    fn random_id(&mut self) -> i64;
    fn send_code(&mut self, phone: &str) -> Result<CodeSent, ClientError>;
    fn sign_in(&mut self, phone: &str, phone_code_hash: &str, code: &str)
        -> Result<SignIn, ClientError>;
    fn sign_up(
        &mut self,
        phone: &str,
        phone_code_hash: &str,
        first_name: &str,
        last_name: &str,
    ) -> Result<User, ClientError>;
    fn log_out(&mut self) -> Result<(), ClientError>;
    fn dialogs(&mut self, limit: i32) -> Result<Vec<Chat>, ClientError>;
    fn history(&mut self, peer: PeerId, limit: i32, offset_id: i32)
        -> Result<History, ClientError>;
    fn send_message(&mut self, peer: PeerId, text: &str, random_id: i64)
        -> Result<Sent, ClientError>;
    fn read_history(&mut self, peer: PeerId, max_id: i32) -> Result<(), ClientError>;
    fn delete_messages(&mut self, peer: PeerId, ids: &[i32]) -> Result<(), ClientError>;
    /// The users and chats that came with the answers so far.
    fn directory(&self) -> &Directory;
}

fn migration_target(kind: &RpcErrorKind) -> Option<i32> {
    match kind {
        RpcErrorKind::PhoneMigrateTo(dc)
        | RpcErrorKind::NetworkMigrateTo(dc)
        | RpcErrorKind::UserMigrateTo(dc) => Some(*dc),
        _ => None,
    }
}

/// The backend that talks to a datacenter.
pub struct ClientBackend {
    options: ClientOptions,
    dcs: Vec<DcConfig>,
    dc_id: i32,
    /// 0 in the configuration: the nearest datacenter is looked up.
    auto_dc: bool,
    nearest_checked: bool,
    configured: bool,
    client: Option<Client<TcpStream>>,
    store: Option<Box<dyn AuthKeyStore + Send>>,
    directory: Directory,
    pending: VecDeque<ParsedUpdates>,
}

impl ClientBackend {
    pub fn new(config: &Config) -> ClientBackend {
        let app = AppInfo {
            api_id: config.api_id,
            api_hash: config.api_hash.clone(),
            device_model: config.device_model.clone(),
            system_version: config.system_version.clone(),
            app_version: config.app_version.clone(),
            system_lang_code: config.lang_code.clone(),
            lang_pack: String::new(),
            lang_code: config.lang_code.clone(),
        };
        let options = ClientOptions {
            test_mode: config.test_mode,
            app,
            timeout: Duration::from_millis(config.timeout_ms),
            ..ClientOptions::default()
        };
        let store: Box<dyn AuthKeyStore + Send> = match &config.data_dir {
            Some(dir) => Box::new(FileKeyStore::new(dir)),
            None => Box::new(MemoryKeyStore::default()),
        };
        ClientBackend {
            options,
            dcs: builtin_dcs(config.test_mode),
            dc_id: if config.dc_id > 0 { config.dc_id } else { 2 },
            auto_dc: config.dc_id <= 0,
            nearest_checked: false,
            configured: false,
            client: None,
            store: Some(store),
            directory: Directory::default(),
            pending: VecDeque::new(),
        }
    }

    /// The datacenter the backend talks to.
    pub fn dc_id(&self) -> i32 {
        self.dc_id
    }

    fn client(&mut self) -> Result<&mut Client<TcpStream>, ClientError> {
        if self.client.is_none() {
            let address = find_dc(&self.dcs, self.dc_id)
                .and_then(|dc| dc.primary())
                .cloned()
                .ok_or(ClientError::State("the datacenter is unknown"))?;
            let stream = TcpStream::connect((address.ip.as_str(), address.port))?;
            let _ = stream.set_nodelay(true);
            let store = self.store.take().unwrap_or_else(|| Box::new(MemoryKeyStore::default()));
            let client = Client::with_parts(
                stream,
                self.dc_id,
                self.options.clone(),
                store,
                Box::new(SystemRng::new()),
                Box::new(system_now_ms),
            )?;
            self.client = Some(client);
        }
        Ok(self.client.as_mut().expect("the client was just created"))
    }

    /// The updates that arrived while a request was waiting.
    fn drain(&mut self) -> Vec<ParsedUpdates> {
        let bodies = match self.client.as_mut() {
            Some(client) => client.take_updates(),
            None => Vec::new(),
        };
        let mut out = Vec::new();
        for body in bodies {
            if let Ok(parsed) = parse_updates(&body) {
                self.absorb(&parsed);
                out.push(parsed);
            }
        }
        out
    }

    fn absorb(&mut self, parsed: &ParsedUpdates) {
        self.directory.add_users(&parsed.users);
        self.directory.add_chats(&parsed.chats);
    }

    /// Sends one request. An account that lives in another datacenter is
    /// followed there, the way the server asks for.
    fn call<T>(
        &mut self,
        mut request: impl FnMut(&mut Client<TcpStream>) -> Result<T, ClientError>,
    ) -> Result<T, ClientError> {
        let mut attempts = 0;
        loop {
            let result = {
                let client = self.client()?;
                request(client)
            };
            let updates = self.drain();
            self.pending.extend(updates);
            match result {
                Err(ClientError::Rpc(rpc))
                    if attempts < 3 && migration_target(&rpc.kind).is_some() =>
                {
                    let target = migration_target(&rpc.kind).unwrap_or_default();
                    if target == self.dc_id {
                        return Err(ClientError::Rpc(rpc));
                    }
                    self.dc_id = target;
                    self.client = None;
                    attempts += 1;
                }
                other => return other,
            }
        }
    }

    /// `help.getConfig` replaces the compiled-in datacenters, and
    /// `help.getNearestDc` picks the closest one. Neither is essential, so
    /// a failure is not one.
    fn learn(&mut self) {
        let Some(client) = self.client.as_mut() else { return };
        if !self.configured {
            if let Ok(config) = client.get_config() {
                let dcs = dcs_from_config(&config);
                if !dcs.is_empty() {
                    self.dcs = dcs;
                }
                self.configured = true;
            }
        }
        if self.auto_dc && !self.nearest_checked {
            if let Ok(types::NearestDc::NearestDc(nearest)) = client.get_nearest_dc() {
                self.nearest_checked = true;
                if nearest.nearest_dc > 0
                    && nearest.nearest_dc != self.dc_id
                    && find_dc(&self.dcs, nearest.nearest_dc).is_some()
                {
                    self.dc_id = nearest.nearest_dc;
                    // The key of the old datacenter stays in the store.
                    self.client = None;
                }
            }
        }
    }

    fn input_peer(&self, peer: PeerId) -> Result<types::InputPeer, ClientError> {
        Ok(match peer.kind {
            PeerKind::User => {
                if self.directory.self_id() == Some(peer.id) {
                    types::InputPeer::InputPeerSelf(objects::InputPeerSelf {})
                } else {
                    let hash = self
                        .directory
                        .access_hash(peer)
                        .ok_or(ClientError::State("the user is not known yet"))?;
                    types::InputPeer::InputPeerUser(objects::InputPeerUser {
                        user_id: peer.id,
                        access_hash: hash,
                    })
                }
            }
            PeerKind::Chat => {
                types::InputPeer::InputPeerChat(objects::InputPeerChat { chat_id: peer.id })
            }
            PeerKind::Channel => {
                let hash = self
                    .directory
                    .access_hash(peer)
                    .ok_or(ClientError::State("the channel is not known yet"))?;
                types::InputPeer::InputPeerChannel(objects::InputPeerChannel {
                    channel_id: peer.id,
                    access_hash: hash,
                })
            }
        })
    }

    fn input_channel(&self, peer: PeerId) -> Result<types::InputChannel, ClientError> {
        let hash = self
            .directory
            .access_hash(peer)
            .ok_or(ClientError::State("the channel is not known yet"))?;
        Ok(types::InputChannel::InputChannel(objects::InputChannel {
            channel_id: peer.id,
            access_hash: hash,
        }))
    }

    fn authorization(user: types::User) -> Result<User, ClientError> {
        convert::user_from_tl(&user)
            .ok_or(ClientError::Protocol("the authorization names no user"))
    }
}

impl Backend for ClientBackend {
    fn is_connected(&self) -> bool {
        self.client.is_some()
    }

    fn connect(&mut self) -> Result<(), ClientError> {
        let client = self.client()?;
        client.ensure_auth_key()?;
        self.learn();
        // `learn` may have moved the session to a closer datacenter.
        if self.client.is_none() {
            let client = self.client()?;
            client.ensure_auth_key()?;
        }
        Ok(())
    }

    fn disconnect(&mut self) {
        self.client = None;
    }

    fn forget(&mut self) {
        self.client = None;
        if let Some(store) = self.store.as_mut() {
            store.remove(self.dc_id);
        }
    }

    fn poll(&mut self, timeout: Duration) -> Result<Vec<ParsedUpdates>, ClientError> {
        let Some(client) = self.client.as_mut() else { return Ok(Vec::new()) };
        client.set_timeout(timeout)?;
        if let Err(error) = client.receive_step() {
            self.client = None;
            return Err(error);
        }
        let mut out: Vec<ParsedUpdates> = std::mem::take(&mut self.pending).into();
        out.extend(self.drain());
        Ok(out)
    }

    fn random_id(&mut self) -> i64 {
        if let Some(client) = self.client.as_mut() {
            return client.random_i64();
        }
        // Without a connection there is no random source at hand; the
        // clock is good enough for a value that only has to be unique.
        let mut x = (system_now_ms() as u64) ^ 0x9e37_79b9_7f4a_7c15;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x as i64
    }

    fn send_code(&mut self, phone: &str) -> Result<CodeSent, ClientError> {
        let phone = phone.to_string();
        let sent = self.call(|client| client.send_code(&phone))?;
        match sent {
            types::auth::SentCode::SentCode(sent) => {
                Ok(CodeSent::Sent { phone_code_hash: sent.phone_code_hash })
            }
            types::auth::SentCode::SentCodeSuccess(success) => match success.authorization {
                types::auth::Authorization::Authorization(authorization) => {
                    Ok(CodeSent::Authorized(Self::authorization(authorization.user)?))
                }
                types::auth::Authorization::AuthorizationSignUpRequired(_) => {
                    Err(ClientError::State("the account has to be created first"))
                }
            },
            types::auth::SentCode::SentCodePaymentRequired(_) => {
                Err(ClientError::State("a payment is required to sign in"))
            }
        }
    }

    fn sign_in(
        &mut self,
        phone: &str,
        phone_code_hash: &str,
        code: &str,
    ) -> Result<SignIn, ClientError> {
        let (phone, phone_code_hash, code) =
            (phone.to_string(), phone_code_hash.to_string(), code.to_string());
        let authorization = self.call(|client| client.sign_in(&phone, &phone_code_hash, &code))?;
        match authorization {
            types::auth::Authorization::Authorization(authorization) => {
                Ok(SignIn::Authorized(Self::authorization(authorization.user)?))
            }
            types::auth::Authorization::AuthorizationSignUpRequired(_) => Ok(SignIn::SignUpRequired),
        }
    }

    fn sign_up(
        &mut self,
        phone: &str,
        phone_code_hash: &str,
        first_name: &str,
        last_name: &str,
    ) -> Result<User, ClientError> {
        let (phone, phone_code_hash) = (phone.to_string(), phone_code_hash.to_string());
        let (first_name, last_name) = (first_name.to_string(), last_name.to_string());
        let authorization = self.call(|client| {
            client.sign_up(&phone, &phone_code_hash, &first_name, &last_name)
        })?;
        match authorization {
            types::auth::Authorization::Authorization(authorization) => {
                Self::authorization(authorization.user)
            }
            types::auth::Authorization::AuthorizationSignUpRequired(_) => {
                Err(ClientError::State("the account still has to be created"))
            }
        }
    }

    fn log_out(&mut self) -> Result<(), ClientError> {
        self.call(|client| client.log_out())?;
        Ok(())
    }

    fn dialogs(&mut self, limit: i32) -> Result<Vec<Chat>, ClientError> {
        let dialogs = self.call(|client| client.get_dialogs(limit))?;
        Ok(convert::dialogs_from_tl(&dialogs, &mut self.directory))
    }

    fn history(&mut self, peer: PeerId, limit: i32, offset_id: i32) -> Result<History, ClientError> {
        let request = functions::messages::GetHistory {
            peer: self.input_peer(peer)?,
            offset_id,
            offset_date: 0,
            add_offset: 0,
            limit,
            max_id: 0,
            min_id: 0,
            hash: 0,
        };
        let messages = self.call(|client| client.invoke(&request))?;
        let (messages, more) = convert::history_from_tl(&messages, peer, &mut self.directory);
        Ok(History { messages, more })
    }

    fn send_message(&mut self, peer: PeerId, text: &str, random_id: i64) -> Result<Sent, ClientError> {
        let input = self.input_peer(peer)?;
        let text = text.to_string();
        let updates = self.call(|client| client.send_message(input.clone(), &text, random_id))?;
        let parsed = normalize(updates);
        self.absorb(&parsed);
        for event in &parsed.events {
            match event {
                UpdateEvent::MessageSent { id, date, .. } => {
                    return Ok(Sent { id: *id, date: *date })
                }
                UpdateEvent::NewMessage { message } => {
                    if let Some(message) = convert::message_from_tl(message, &self.directory) {
                        if message.out {
                            return Ok(Sent { id: message.id, date: message.date });
                        }
                    }
                }
                UpdateEvent::ShortMessage { id, out, date, .. } if *out => {
                    return Ok(Sent { id: *id, date: *date })
                }
                _ => {}
            }
        }
        Err(ClientError::Protocol("the server did not confirm the message"))
    }

    fn read_history(&mut self, peer: PeerId, max_id: i32) -> Result<(), ClientError> {
        match peer.kind {
            PeerKind::Channel => {
                let request = functions::channels::ReadHistory {
                    channel: self.input_channel(peer)?,
                    max_id,
                };
                // `channels.readHistory` answers with a flag.
                let _: bool = self.call(|client| client.invoke(&request))?;
            }
            _ => {
                let input = self.input_peer(peer)?;
                self.call(|client| client.read_history(input.clone(), max_id))?;
            }
        }
        Ok(())
    }

    fn delete_messages(&mut self, peer: PeerId, ids: &[i32]) -> Result<(), ClientError> {
        let ids = ids.to_vec();
        match peer.kind {
            PeerKind::Channel => {
                let request = functions::channels::DeleteMessages {
                    channel: self.input_channel(peer)?,
                    id: ids,
                };
                let _: types::messages::AffectedMessages = self.call(|client| client.invoke(&request))?;
            }
            _ => {
                self.call(|client| client.delete_messages(true, ids.clone()))?;
            }
        }
        Ok(())
    }

    fn directory(&self) -> &Directory {
        &self.directory
    }
}
