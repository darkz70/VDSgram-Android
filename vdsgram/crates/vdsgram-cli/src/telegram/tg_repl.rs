//! A small line-oriented CLI around the grammers session. Network updates
//! are consumed independently of stdin; reading a chat never marks it read.

use std::io::{self, BufRead, Write};
use std::time::Duration;
use tokio::sync::mpsc;
use vdsgram_telegram::{PeerId, PeerKind, StreamEvent, Telegram};
use vdsgram_ui::PeerId as UiPeerId;

use super::{display_peer, format_update, peer_id, request, safe};

const HELP: &str = "Commands: chats | history <peer> [before_id] | send <peer> <text> | read <peer> | help | quit";

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Chats,
    History { peer: UiPeerId, before: i32 },
    Send { peer: UiPeerId, text: String },
    Read { peer: UiPeerId },
    Help,
    Quit,
}

fn parse(line: &str) -> Result<Option<Action>, String> {
    let mut parts = line.split_whitespace();
    let Some(command) = parts.next() else { return Ok(None) };
    let peer = |text: Option<&str>| {
        text.and_then(UiPeerId::parse).ok_or_else(|| "expected a peer such as u123 or c123".to_string())
    };
    let action = match command {
        "help" | "?" if parts.clone().next().is_none() => Action::Help,
        "quit" | "exit" if parts.clone().next().is_none() => Action::Quit,
        "chats" | "ls" if parts.clone().next().is_none() => Action::Chats,
        "read" => {
            let peer = peer(parts.next())?;
            if parts.next().is_some() { return Err("usage: read <peer>".into()); }
            Action::Read { peer }
        }
        "history" => {
            let peer = peer(parts.next())?;
            let before = match parts.next() {
                Some(value) => value.parse::<i32>().map_err(|_| "before_id must be a positive number")?,
                None => 0,
            };
            if before < 0 || parts.next().is_some() { return Err("usage: history <peer> [before_id]".into()); }
            Action::History { peer, before }
        }
        "send" => {
            let peer = peer(parts.next())?;
            // Preserve spacing in the message after the peer argument.
            let remaining = line.trim_start().strip_prefix("send").unwrap_or("").trim_start();
            let text = remaining.split_once(char::is_whitespace).map(|(_, text)| text.trim_start()).unwrap_or("");
            if text.trim().is_empty() { return Err("usage: send <peer> <text>".into()); }
            Action::Send { peer, text: text.to_owned() }
        }
        _ => return Err(HELP.into()),
    };
    Ok(Some(action))
}

fn permitted_peer(peer: UiPeerId) -> Result<PeerId, String> {
    let id = peer_id(peer)?;
    if id.kind() == PeerKind::Channel {
        return Err("Channels and supergroups are not supported yet".into());
    }
    Ok(id)
}

async fn execute(telegram: &Telegram, action: Action, timeout: Duration) -> Result<bool, String> {
    match action {
        Action::Quit => return Ok(false),
        Action::Help => println!("{HELP}"),
        Action::Chats => {
            for dialog in request(timeout, telegram.dialogs(100)).await? {
                if dialog.peer_id().kind() != PeerKind::Channel {
                    println!("{}\t{}", display_peer(dialog.peer_id()), safe(dialog.peer.name().unwrap_or("Unknown")));
                }
            }
        }
        Action::History { peer, before } => {
            let id = permitted_peer(peer)?;
            let page = request(timeout, telegram.history(id, 40, before)).await?;
            for message in &page.messages {
                let sender = message.sender().and_then(|p| p.name()).unwrap_or(if message.outgoing() { "You" } else { "Unknown" });
                let text = if message.text().is_empty() && message.media().is_some() { "[media]" } else { message.text() };
                println!("{} {}: {}", message.id(), safe(sender), safe(text));
            }
            if page.more {
                if let Some(oldest) = page.messages.first() {
                    println!("[older messages: history {} {}]", display_peer(id), oldest.id());
                }
            }
        }
        Action::Send { peer, text } => {
            let sent = request(timeout, telegram.send_message(permitted_peer(peer)?, &text)).await?;
            println!("Sent message {}.", sent.id());
        }
        Action::Read { peer } => {
            let id = permitted_peer(peer)?;
            request(timeout, telegram.read_history(id, 0)).await?;
            println!("Marked {} as read.", display_peer(id));
        }
    }
    Ok(true)
}

fn prompt() -> Result<(), String> {
    print!("tg> ");
    io::stdout().flush().map_err(|e| e.to_string())
}

pub async fn run(telegram: &mut Telegram, timeout: Duration) -> Result<(), String> {
    // Cache peer information before consuming updates; the local view does not
    // claim to persist or replay a complete offline history.
    request(timeout, telegram.dialogs(100)).await?;
    request(timeout, telegram.start_updates()).await?;
    let (tx, mut rx) = mpsc::channel(16);
    std::thread::Builder::new().name("vdsgram-cli-input".into()).spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            if tx.blocking_send(line.map_err(|e| e.to_string())).is_err() { break; }
        }
    }).map_err(|e| format!("cannot start input reader: {e}"))?;

    println!("Experimental grammers CLI. {HELP}");
    prompt()?;
    loop {
        tokio::select! {
            input = rx.recv() => {
                let Some(input) = input else { return Ok(()); };
                match parse(&input?) {
                    Ok(Some(action)) => match execute(telegram, action, timeout).await {
                        Ok(true) => {},
                        Ok(false) => return Ok(()),
                        Err(error) => eprintln!("vdsgram: {}", safe(&error)),
                    },
                    Ok(None) => {},
                    Err(error) => eprintln!("vdsgram: {}", safe(&error)),
                }
                prompt()?;
            }
            event = telegram.next_update() => {
                match event.map_err(|e| e.to_string())? {
                    Some(StreamEvent::ResyncRequired) => eprintln!("View may be stale; reload chats and history."),
                    Some(StreamEvent::Update(update)) => {
                        if let Some(line) = format_update(update) { println!("\n{line}"); prompt()?; }
                    }
                    Some(StreamEvent::Disconnected(reason)) => return Err(format!("Update stream stopped: {}", safe(&reason))),
                    None => return Err("Update stream stopped".into()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_validate_arguments_and_keep_message_spacing() {
        assert_eq!(parse("").unwrap(), None);
        assert_eq!(parse("ls").unwrap(), Some(Action::Chats));
        assert_eq!(parse("history u7 12").unwrap(), Some(Action::History { peer: UiPeerId::user(7), before: 12 }));
        assert_eq!(parse("send c3 hello  world").unwrap(), Some(Action::Send { peer: UiPeerId::chat(3), text: "hello  world".into() }));
        assert_eq!(parse("read u9").unwrap(), Some(Action::Read { peer: UiPeerId::user(9) }));
        assert!(parse("send u1").is_err());
        assert!(parse("history u1 -1").is_err());
        assert!(parse("read u1 extra").is_err());
        assert!(parse("quit extra").is_err());
    }

    #[test]
    fn disallows_channels_and_invalid_ids() {
        assert!(permitted_peer(UiPeerId::channel(1)).is_err());
        assert!(permitted_peer(UiPeerId::user(0)).is_err());
        assert!(permitted_peer(UiPeerId::chat(1)).is_ok());
    }
}
