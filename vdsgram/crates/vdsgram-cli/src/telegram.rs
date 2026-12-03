//! Experimental grammers CLI. Its SQLite session is deliberately separate
//! from the legacy client's key files; the two must not be used interchangeably.

use std::future::Future;
use std::io::{self, IsTerminal, Write};
use std::time::Duration;

use vdsgram_android::Config;
use vdsgram_cli::options::Command;
use vdsgram_telegram::{Error, LoginResult, PeerId, PeerKind, Settings, StreamEvent, Telegram};
use grammers_client::{tl, update::Update};
use vdsgram_ui::{PeerId as UiPeerId, PeerKind as UiPeerKind};

mod tg_repl;

fn peer_id(peer: UiPeerId) -> Result<PeerId, String> {
    let id = match peer.kind {
        UiPeerKind::User => PeerId::user(peer.id),
        UiPeerKind::Chat => PeerId::chat(peer.id),
        UiPeerKind::Channel => PeerId::channel(peer.id),
    };
    id.ok_or_else(|| "peer ID is out of range".into())
}

fn display_peer(peer: PeerId) -> String {
    let prefix = match peer.kind() {
        PeerKind::User => "u",
        PeerKind::Chat => "c",
        PeerKind::Channel => "ch",
    };
    format!("{}{}", prefix, peer.bare_id().unwrap_or(0))
}

// Do not let terminal escape sequences received from a remote peer control
// the terminal. Preserve newlines and printable text.
fn safe(text: &str) -> String {
    text.chars().filter(|c| !c.is_control() || *c == '\n').collect()
}

async fn request<T>(timeout: Duration, future: impl Future<Output = Result<T, Error>>) -> Result<T, String> {
    tokio::time::timeout(timeout, future).await
        .map_err(|_| "Telegram request timed out; its result may be unknown".to_string())?
        .map_err(|e| e.to_string())
}


fn format_update(update: Update) -> Option<String> {
    match update {
        Update::NewMessage(message) => format_message("new", message.into_inner()),
        Update::MessageEdited(message) => format_message("edited", message.into_inner()),
        Update::MessageDeleted(deletion) if deletion.channel_id().is_none() => {
            Some(format!("deleted message IDs: {}", deletion.messages().iter().map(i32::to_string).collect::<Vec<_>>().join(", ")))
        }
        _ => None,
    }
}

fn format_message(kind: &str, message: grammers_client::message::Message) -> Option<String> {
    // Empty messages have no reliable peer. Avoid exposing channel posts until
    // channel support, including sponsored messages, is implemented.
    if matches!(&message.raw, tl::enums::Message::Empty(_)) { return None; }
    let peer = message.peer_id();
    if peer.kind() == PeerKind::Channel { return None; }
    let sender = message.sender().and_then(|p| p.name()).unwrap_or(if message.outgoing() { "You" } else { "Unknown" });
    let text = if message.text().is_empty() && message.media().is_some() { "[media]" } else { message.text() };
    Some(format!("{} {} #{} {}: {}", kind, display_peer(peer), message.id(), safe(sender), safe(text)))
}

fn prompt(label: &str) -> Result<String, String> {
    print!("{}", label);
    io::stdout().flush().map_err(|e| e.to_string())?;
    let mut value = String::new();
    if io::stdin().read_line(&mut value).map_err(|e| e.to_string())? == 0 {
        return Err("unexpected end of input".into());
    }
    Ok(value.trim().to_owned())
}

pub fn run(config: &Config, command: &Command) -> Result<(), String> {
    if config.test_mode || config.dc_id != 0 {
        return Err("tg commands do not support --test or --dc yet".into());
    }
    if matches!(command, Command::TgAuth) && !io::stdin().is_terminal() {
        return Err("tg auth requires an interactive terminal".into());
    }
    let directory = config.data_dir.as_ref().ok_or("no session directory configured")?;
    let session_path = directory.join("grammers.session");
    if !matches!(command, Command::TgAuth) && !session_path.is_file() {
        return Err("No grammers session. Run `vdsgram tg auth` first.".into());
    }
    if matches!(command, Command::TgLogOut) {
        if !io::stdin().is_terminal() {
            return Err("tg logout requires an interactive terminal".into());
        }
        if prompt("Revoke this Telegram session and delete its local data? Type yes to confirm: ")? != "yes" {
            return Err("Logout cancelled; session was not changed.".into());
        }
    }
    let settings = Settings {
        api_id: config.api_id,
        api_hash: config.api_hash.clone(),
        session_path: session_path.clone(),
    };
    let timeout = Duration::from_millis(config.timeout_ms);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    let result = runtime.block_on(async {
        let mut telegram = Telegram::open(settings).await.map_err(|e| e.to_string())?;
        let authorized = request(timeout, telegram.is_authorized()).await?;
        if matches!(command, Command::TgAuth) {
            if authorized {
                println!("Already signed in.");
                return Ok(());
            }
            eprintln!("Login creates a Telegram session. Use a separate test number; new app credentials can trigger account restrictions.");
            let phone = prompt("Phone number (international format): ")?;
            request(timeout, telegram.request_code(&phone)).await?;
            for _ in 0..3 {
                let code = rpassword::prompt_password("Login code: ").map_err(|e| e.to_string())?;
                match tokio::time::timeout(timeout, telegram.submit_code(&code)).await {
                    Err(_) => return Err("Login request timed out; restart login".into()),
                    Ok(Err(Error::InvalidCode)) => { eprintln!("Invalid or expired code."); continue; }
                    Ok(Err(error)) => return Err(error.to_string()),
                    Ok(Ok(LoginResult::Authorized(user))) => {
                        println!("Signed in as {}.", safe(&user.first_name));
                        return Ok(());
                    }
                    Ok(Ok(LoginResult::PasswordRequired { hint })) => {
                        if let Some(hint) = hint { eprintln!("Password hint: {}", safe(&hint)); }
                        for _ in 0..3 {
                            let password = rpassword::prompt_password("Two-step verification password: ").map_err(|e| e.to_string())?;
                            match tokio::time::timeout(timeout, telegram.submit_password(&password)).await {
                                Err(_) => return Err("Password request timed out; restart login".into()),
                                Ok(Err(Error::InvalidPassword)) => eprintln!("Incorrect password."),
                                Ok(Err(error)) => return Err(error.to_string()),
                                Ok(Ok(user)) => {
                                    println!("Signed in as {}.", safe(&user.first_name));
                                    return Ok(());
                                }
                            }
                        }
                        return Err("Too many incorrect passwords; restart login".into());
                    }
                }
            }
            return Err("Too many incorrect codes; restart login".into());
        }
        if !authorized { return Err("Not signed in. Run `vdsgram tg auth` first.".into()); }
        match command {
            Command::TgLogOut => {
                request(timeout, telegram.log_out()).await?;
            }
            Command::TgRead { peer } => {
                let id = peer_id(*peer)?;
                if id.kind() == PeerKind::Channel { return Err("Channels and supergroups are not supported yet".into()); }
                request(timeout, telegram.read_history(id, 0)).await?;
                println!("Marked {} as read.", display_peer(id));
            }
            Command::TgChats => {
                let dialogs = request(timeout, telegram.dialogs(100)).await?;
                // Both broadcast channels and channel-backed supergroups are
                // hidden until the CLI supports their histories.
                for dialog in dialogs {
                    if dialog.peer_id().kind() == PeerKind::Channel { continue; }
                    println!("{}\t{}", display_peer(dialog.peer_id()), safe(dialog.peer.name().unwrap_or("Unknown")));
                }
            }
            Command::TgRepl => {
                return tg_repl::run(&mut telegram, timeout).await;
            }
            Command::TgWatch => {
                // Load peers first so grammers can resolve update gaps. This
                // is not a durable history or a complete offline catch-up.
                request(timeout, telegram.dialogs(100)).await?;
                request(timeout, telegram.start_updates()).await?;
                eprintln!("Watching live messages (private chats and basic groups); press Ctrl-C to stop.");
                loop {
                    match telegram.next_update().await.map_err(|e| e.to_string())? {
                        Some(StreamEvent::ResyncRequired) => {
                            eprintln!("View may be stale. Reload chats and history; missed messages are not replayed here.");
                        }
                        Some(StreamEvent::Disconnected(error)) => return Err(format!("Update stream stopped: {}", safe(&error))),
                        None => return Err("Update stream stopped".into()),
                        Some(StreamEvent::Update(update)) => {
                            if let Some(line) = format_update(update) {
                                println!("{}", line);
                                io::stdout().flush().map_err(|e| e.to_string())?;
                            }
                        }
                    }
                }
            }
            Command::TgHistory { peer } => {
                let id = peer_id(*peer)?;
                if id.kind() == PeerKind::Channel { return Err("Channel and supergroup history is not available yet".into()); }
                let history = request(timeout, telegram.history(id, 40, 0)).await?;
                for message in history.messages {
                    let sender = message.sender().and_then(|p| p.name()).unwrap_or(if message.outgoing() { "You" } else { "Unknown" });
                    let text = if message.text().is_empty() && message.media().is_some() { "[media]" } else { message.text() };
                    println!("{} {}: {}", message.id(), safe(sender), safe(text));
                }
                if history.more { println!("[older messages available]"); }
            }
            Command::TgSend { peer, text } => {
                let id = peer_id(*peer)?;
                if id.kind() == PeerKind::Channel { return Err("Sending to channels and supergroups is not available yet".into()); }
                let message = request(timeout, telegram.send_message(id, text)).await?;
                println!("Sent message {}.", message.id());
            }
            _ => return Err("unsupported grammers command".into()),
        }
        Ok(())
    });
    // SQLite and the pool must be closed before removing the local database.
    drop(runtime);
    result?;
    if matches!(command, Command::TgLogOut) {
        remove_session_files(&session_path)?;
        println!("Signed out and removed the local grammers session.");
    }
    Ok(())
}

fn remove_session_files(session_path: &std::path::Path) -> Result<(), String> {
    // SQLite sidecars can contain account data. Only remove the files in this
    // session's exact namespace; the legacy backend has a separate store.
    let mut paths = Vec::new();
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut path = session_path.as_os_str().to_os_string();
        path.push(suffix);
        paths.push(std::path::PathBuf::from(path));
    }
    paths.push(session_path.to_path_buf());
    for path in paths {
        match std::fs::remove_file(&path) {
            Ok(()) => {},
            Err(e) if e.kind() == io::ErrorKind::NotFound => {},
            Err(e) => return Err(format!("Signed out, but could not remove local session data: {e}")),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_terminal_controls() {
        assert_eq!(safe("hello\u{1b}[2J\nworld\r"), "hello[2J\nworld");
    }

    #[test]
    fn cleanup_removes_only_the_grammers_session() {
        let dir = std::env::temp_dir().join(format!("vdsgram-cleanup-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let session = dir.join("grammers.session");
        for name in ["grammers.session", "grammers.session-wal", "grammers.session-shm", "grammers.session-journal", "legacy.key"] {
            std::fs::write(dir.join(name), b"test").unwrap();
        }
        remove_session_files(&session).unwrap();
        assert!(!session.exists());
        assert!(!dir.join("grammers.session-wal").exists());
        assert!(!dir.join("grammers.session-shm").exists());
        assert!(!dir.join("grammers.session-journal").exists());
        assert!(dir.join("legacy.key").exists());
        // Cleanup is safe to retry.
        remove_session_files(&session).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_invalid_peer_ids() {
        assert!(peer_id(UiPeerId::user(0)).is_err());
        assert_eq!(display_peer(peer_id(UiPeerId::chat(42)).unwrap()), "c42");
    }
}
