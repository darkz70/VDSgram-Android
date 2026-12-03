//! The command line and the environment.

use std::path::PathBuf;

use vdsgram_android::Config;
use vdsgram_ui::PeerId;

use crate::VERSION;

pub const USAGE: &str = "\
usage: vdsgram [options] <command>

commands:
  check                check Telegram connectivity without logging in
  tg auth              sign in using the new grammers session
  tg chats             list private and basic group chats using grammers
  tg watch             watch new and changed messages using grammers
  tg repl              interactive grammers session with live updates
  tg read <peer>       mark a private/basic group chat as read
  tg logout            revoke the grammers session (requires confirmation)
  tg history <peer>    show recent messages using grammers
  tg send <peer> <text>  send text using grammers
  auth                 sign in: phone number, code, and a name for a new account
  chats                list the chats
  history <peer>       show the messages of a chat
  send <peer> <text>   send a message
  read <peer>          mark a chat as read
  logout               sign out
  repl                 an interactive session (the default)
  help                 show this text
  version              show the version

peers are written as u123 (a user), c123 (a basic group) or ch123 (a channel)

options:
  --api-id <id>        the api_id from https://my.telegram.org
  --api-hash <hash>    the api_hash from https://my.telegram.org
  --test               talk to the test servers
  --dc <id>            the datacenter to use; 0 picks the nearest one (default)
  --data-dir <dir>     where the auth keys are kept (default: ~/.vdsgram)
  --timeout <ms>       how long a request waits for its answer (default: 30000)
  --width <columns>    the width of the screen (default: $COLUMNS or 80)
  --color              always colour the output
  --no-color           never colour the output

the environment:
  VDSGRAM_API_ID, VDSGRAM_API_HASH, VDSGRAM_DATA_DIR, VDSGRAM_TEST, COLUMNS
";

/// What the client was asked to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    Auth,
    Check,
    TgAuth,
    TgChats,
    TgWatch,
    TgRepl,
    TgRead { peer: PeerId },
    TgLogOut,
    TgHistory { peer: PeerId },
    TgSend { peer: PeerId, text: String },
    Chats,
    History { peer: PeerId },
    Send { peer: PeerId, text: String },
    Read { peer: PeerId },
    LogOut,
    Repl,
}

impl Command {
    /// Whether the command talks to a datacenter.
    pub fn needs_network(&self) -> bool {
        !matches!(self, Command::Help | Command::Version)
    }
}

/// Everything the client needs to start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub config: Config,
    pub width: usize,
    pub colors: bool,
    pub command: Command,
}

fn number<T: std::str::FromStr>(text: &str, name: &str) -> Result<T, String> {
    text.parse().map_err(|_| format!("'{}' is not a valid {}", text, name))
}

fn peer(text: &str) -> Result<PeerId, String> {
    PeerId::parse(text).ok_or_else(|| format!("'{}' is not a peer: write u123, c123 or ch123", text))
}

impl Options {
    /// Reads the options from the arguments and the environment.
    ///
    /// `env` looks a variable up; `is_terminal` says whether the output is
    /// a terminal, which is when colours are used by default.
    pub fn parse(
        args: &[String],
        env: &dyn Fn(&str) -> Option<String>,
        is_terminal: bool,
    ) -> Result<Options, String> {
        let mut api_id: Option<i32> = None;
        let mut api_hash: Option<String> = None;
        let mut test_mode = false;
        let mut dc_id = 0;
        let mut data_dir: Option<PathBuf> = None;
        let mut timeout_ms = 30_000u64;
        let mut width: Option<usize> = None;
        let mut colors: Option<bool> = None;
        let mut positional: Vec<String> = Vec::new();

        let mut index = 0;
        while index < args.len() {
            let arg = args[index].as_str();
            let value = |name: &str, index: &mut usize| -> Result<String, String> {
                *index += 1;
                args.get(*index).cloned().ok_or_else(|| format!("{} needs a value", name))
            };
            match arg {
                "--api-id" => api_id = Some(number(&value("--api-id", &mut index)?, "api_id")?),
                "--api-hash" => api_hash = Some(value("--api-hash", &mut index)?),
                "--test" => test_mode = true,
                "--dc" => dc_id = number(&value("--dc", &mut index)?, "datacenter")?,
                "--data-dir" => data_dir = Some(PathBuf::from(value("--data-dir", &mut index)?)),
                "--timeout" => timeout_ms = number(&value("--timeout", &mut index)?, "timeout")?,
                "--width" => width = Some(number(&value("--width", &mut index)?, "width")?),
                "--color" => colors = Some(true),
                "--no-color" => colors = Some(false),
                "-h" | "--help" => positional.push("help".to_string()),
                "-V" | "--version" => positional.push("version".to_string()),
                other if other.starts_with('-') => return Err(format!("unknown option '{}'", other)),
                other => positional.push(other.to_string()),
            }
            index += 1;
        }

        let command = match positional.first().map(String::as_str) {
            None | Some("repl") => Command::Repl,
            Some("help") => Command::Help,
            Some("version") => Command::Version,
            Some("auth") => Command::Auth,
            Some("check") => Command::Check,
            Some("tg") => match positional.get(1).map(String::as_str) {
                Some("auth") if positional.len() == 2 => Command::TgAuth,
                Some("chats") if positional.len() == 2 => Command::TgChats,
                Some("watch") if positional.len() == 2 => Command::TgWatch,
                Some("repl") if positional.len() == 2 => Command::TgRepl,
                Some("logout") if positional.len() == 2 => Command::TgLogOut,
                Some("read") if positional.len() == 3 => Command::TgRead { peer: peer(&positional[2])? },
                Some("history") if positional.len() == 3 => Command::TgHistory { peer: peer(&positional[2])? },
                Some("send") if positional.len() >= 4 => {
                    let peer = peer(&positional[2])?;
                    let text = positional[3..].join(" ");
                    if text.trim().is_empty() { return Err("tg send needs a text".into()); }
                    Command::TgSend { peer, text }
                }
                _ => return Err("usage: tg auth | tg chats | tg watch | tg repl | tg history <peer> | tg send <peer> <text> | tg read <peer> | tg logout".into()),
            },
            Some("chats") => Command::Chats,
            Some("logout") => Command::LogOut,
            Some("history") | Some("read") => {
                let name = positional[0].clone();
                let peer = peer(positional.get(1).ok_or(format!("{} needs a peer", name))?)?;
                if positional.len() > 2 {
                    return Err(format!("{} takes one peer", name));
                }
                if name == "read" {
                    Command::Read { peer }
                } else {
                    Command::History { peer }
                }
            }
            Some("send") => {
                let peer = peer(positional.get(1).ok_or("send needs a peer and a text")?)?;
                let text = positional[2..].join(" ");
                if text.trim().is_empty() {
                    return Err("send needs a text".to_string());
                }
                Command::Send { peer, text }
            }
            Some(other) => return Err(format!("unknown command '{}'", other)),
        };

        let api_id = api_id.or_else(|| env("VDSGRAM_API_ID").and_then(|text| text.parse().ok()));
        let api_hash = api_hash.or_else(|| env("VDSGRAM_API_HASH"));
        if command.needs_network() {
            if api_id.unwrap_or(0) <= 0 || api_hash.as_deref().unwrap_or("").is_empty() {
                return Err(
                    "api_id and api_hash are required: pass --api-id and --api-hash, or set \
                     VDSGRAM_API_ID and VDSGRAM_API_HASH"
                        .to_string(),
                );
            }
        }

        let data_dir = data_dir
            .or_else(|| env("VDSGRAM_DATA_DIR").map(PathBuf::from))
            .or_else(|| env("HOME").map(|home| PathBuf::from(home).join(".vdsgram")));
        if command.needs_network() && data_dir.is_none() {
            return Err("no place for the auth keys: pass --data-dir or set HOME".to_string());
        }

        if let Some(value) = env("VDSGRAM_TEST") {
            test_mode |= value == "1" || value.eq_ignore_ascii_case("true");
        }
        let width = width
            .or_else(|| env("COLUMNS").and_then(|text| text.parse().ok()))
            .unwrap_or(80)
            .clamp(20, 400);

        let config = Config {
            api_id: api_id.unwrap_or(0),
            api_hash: api_hash.unwrap_or_default(),
            test_mode,
            dc_id: dc_id.max(0),
            data_dir,
            device_model: "VDSgram CLI".to_string(),
            system_version: std::env::consts::OS.to_string(),
            app_version: VERSION.to_string(),
            lang_code: "en".to_string(),
            dark: false,
            timeout_ms: timeout_ms.clamp(1_000, 120_000),
        };
        Ok(Options { config, width, colors: colors.unwrap_or(is_terminal), command })
    }
}
