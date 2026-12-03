//! The interactive session: one line in, one screen out.

use std::io::{BufRead, Write};

use vdsgram_android::Backend;
use vdsgram_ui::{Action, PeerId};

use crate::app::{self, App};
use crate::options::Command;

pub const HELP: &str = "\
commands:
  chats                 the chat list
  open <peer>           open a chat
  send <text>           send a message to the open chat
  sendto <peer> <text>  send a message to a chat
  read                  mark the open chat as read
  back                  go back to the chat list
  auth                  sign in
  logout                sign out
  quit                  leave
";

/// Writes the result of a command: the screen, or why there is none.
pub fn show(output: &mut impl Write, result: Result<String, String>) -> Result<(), String> {
    match result {
        Ok(text) => {
            write!(output, "{}", text).map_err(|error| error.to_string())?;
            if !text.ends_with('\n') {
                writeln!(output).map_err(|error| error.to_string())?;
            }
        }
        Err(why) => writeln!(output, "{}", why).map_err(|error| error.to_string())?,
    }
    output.flush().map_err(|error| error.to_string())
}

fn say(output: &mut impl Write, text: &str) -> Result<(), String> {
    show(output, Err(text.to_string()))
}

/// Splits a line into its first word and the rest.
fn split(line: &str) -> (&str, &str) {
    match line.find(char::is_whitespace) {
        Some(at) => (&line[..at], line[at..].trim()),
        None => (line, ""),
    }
}

/// Runs the session until the input ends or the user leaves.
pub fn run<B: Backend>(
    app: &mut App<B>,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<(), String> {
    writeln!(output, "VDSgram {}. Type `help` for the commands, `quit` to leave.", crate::VERSION)
        .map_err(|error| error.to_string())?;
    show(output, app::run(app, &Command::Chats))?;

    loop {
        write!(output, "> ").map_err(|error| error.to_string())?;
        output.flush().map_err(|error| error.to_string())?;
        let mut line = String::new();
        let read = input.read_line(&mut line).map_err(|error| error.to_string())?;
        if read == 0 {
            break;
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (word, rest) = split(line);
        match word {
            "quit" | "exit" => break,
            "help" | "?" => {
                writeln!(output, "{}", HELP).map_err(|error| error.to_string())?;
            }
            "chats" | "ls" => show(output, app::run(app, &Command::Chats))?,
            "auth" | "login" => {
                let result = app::auth(app, input, output);
                show(output, result)?;
            }
            "open" | "history" => match PeerId::parse(rest) {
                Some(peer) => show(output, app::run(app, &Command::History { peer }))?,
                None => say(output, "write a peer as u123, c123 or ch123")?,
            },
            "send" => match app.open_peer() {
                Some(peer) if !rest.is_empty() => {
                    app.runtime.dispatch(Action::DismissToast);
                    app.send(peer, rest);
                    app.runtime.poll(app::SETTLE);
                    show(output, app.outcome())?;
                }
                Some(_) => say(output, "the message is empty")?,
                None => {
                    say(output, "no chat is open: use `open <peer>` or `sendto <peer> <text>`")?
                }
            },
            "sendto" => {
                let (peer, text) = split(rest);
                match (PeerId::parse(peer), text.is_empty()) {
                    (Some(peer), false) => {
                        show(output, app::run(app, &Command::Send { peer, text: text.to_string() }))?
                    }
                    (None, _) => say(output, "write a peer as u123, c123 or ch123")?,
                    (Some(_), true) => say(output, "the message is empty")?,
                }
            }
            "read" => match app.open_peer() {
                Some(peer) => show(output, app::run(app, &Command::Read { peer }))?,
                None => say(output, "no chat is open")?,
            },
            "back" => {
                app.runtime.dispatch(Action::DismissToast);
                app.runtime.dispatch(Action::Back);
                app.runtime.poll(app::SETTLE);
                show(output, app.outcome())?;
            }
            "logout" => show(output, app::run(app, &Command::LogOut))?,
            other => say(output, &format!("unknown command `{}`; type `help`", other))?,
        }
    }
    Ok(())
}
