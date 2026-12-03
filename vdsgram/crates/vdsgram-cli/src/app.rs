//! The commands of the terminal client.

use std::io::{BufRead, Write};
use std::time::Duration;

use vdsgram_android::{Backend, Runtime};
use vdsgram_ui::{render_text, view, Action, AppState, AuthStep, PeerId, Screen, TextOptions};

use crate::options::Command;

/// What to say when there is no session.
pub const NOT_SIGNED_IN: &str = "Not signed in. Run `vdsgram auth` first.";

/// How long a command waits for updates that are already on their way.
pub const SETTLE: Duration = Duration::from_millis(50);

/// How many times signing in may go wrong before the client gives up.
const MAX_FAILURES: usize = 3;

/// How many questions the sign in flow may ask.
const MAX_PASSES: usize = 16;

/// The state of the interface, the backend that fills it and how to draw it.
pub struct App<B: Backend> {
    pub runtime: Runtime<B>,
    pub width: usize,
    pub colors: bool,
}

impl<B: Backend> App<B> {
    pub fn new(backend: B, width: usize, colors: bool) -> App<B> {
        App::with_clock(backend, width, colors, Box::new(vdsgram_android::runtime::system_now))
    }

    pub fn with_clock(
        backend: B,
        width: usize,
        colors: bool,
        clock: Box<dyn Fn() -> i32 + Send>,
    ) -> App<B> {
        App { runtime: Runtime::with_clock(backend, AppState::new(), clock), width, colors }
    }

    /// The current screen as text.
    pub fn screen(&self) -> String {
        let node = self.runtime.shared().with_state(view);
        render_text(&node, &TextOptions { width: self.width, colors: self.colors })
    }

    /// The screen the state is on.
    pub fn screen_of(&self) -> Screen {
        self.runtime.shared().with_state(|state| state.screen.clone())
    }

    /// The peer of the open chat.
    pub fn open_peer(&self) -> Option<PeerId> {
        self.runtime
            .shared()
            .with_state(|state| match state.screen {
                Screen::Chat { peer } => Some(peer),
                _ => None,
            })
    }

    /// The message of the last error.
    pub fn error(&self) -> Option<String> {
        self.runtime
            .shared()
            .with_state(|state| state.toast.clone())
            .filter(|toast| toast.error)
            .map(|toast| toast.message)
    }

    /// Why there is nothing to show: no session, and whatever went wrong
    /// on the way to finding that out.
    fn not_signed_in(&self) -> String {
        match self.error() {
            Some(why) => format!("{}\n{}", NOT_SIGNED_IN, why),
            None => NOT_SIGNED_IN.to_string(),
        }
    }

    /// What to show after a command: the screen, or the reason there is
    /// none.
    pub fn outcome(&self) -> Result<String, String> {
        if self.screen_of() == Screen::Auth {
            return Err(self.not_signed_in());
        }
        match self.error() {
            Some(why) => Err(why),
            None => Ok(self.screen()),
        }
    }

    /// Loads the chat list. Without a session there is nothing to go on
    /// with, so the caller stops here.
    pub fn refresh(&mut self) -> Result<(), String> {
        self.runtime.dispatch(Action::DismissToast);
        self.runtime.dispatch(Action::Refresh);
        if self.screen_of() == Screen::Auth {
            return Err(self.not_signed_in());
        }
        Ok(())
    }

    /// Opens a chat and loads its history.
    pub fn open(&mut self, peer: PeerId) -> Result<(), String> {
        self.runtime.dispatch(Action::OpenChat { peer });
        if self.screen_of() == Screen::Auth {
            return Err(self.not_signed_in());
        }
        Ok(())
    }

    /// Sends a message to the open chat.
    pub fn send(&mut self, peer: PeerId, text: &str) {
        self.runtime
            .dispatch(Action::InputChanged { id: "composer".to_string(), value: text.to_string() });
        self.runtime.dispatch(Action::SendMessage { peer });
    }
}

/// Carries out one command and returns the screen it ends on.
pub fn run<B: Backend>(app: &mut App<B>, command: &Command) -> Result<String, String> {
    match command {
        Command::Chats => app.refresh()?,
        Command::History { peer } => {
            app.refresh()?;
            app.open(*peer)?;
        }
        Command::Read { peer } => {
            app.refresh()?;
            app.open(*peer)?;
            // Opening a chat whose messages are loaded marks it as read.
            app.open(*peer)?;
        }
        Command::Send { peer, text } => {
            app.refresh()?;
            app.open(*peer)?;
            app.send(*peer, text);
        }
        Command::LogOut => {
            app.runtime.dispatch(Action::LogOut);
            return Ok("Signed out.".to_string());
        }
        Command::Auth | Command::Check | Command::TgAuth | Command::TgChats | Command::TgWatch | Command::TgRepl | Command::TgLogOut | Command::TgRead { .. } | Command::TgHistory { .. } | Command::TgSend { .. } | Command::Repl | Command::Help | Command::Version => {
            return Err("this command has a session of its own".to_string());
        }
    }
    app.runtime.poll(SETTLE);
    app.outcome()
}

/// Asks one question and reads the answer.
pub fn ask(
    input: &mut impl BufRead,
    output: &mut impl Write,
    question: &str,
) -> Result<String, String> {
    write!(output, "{}", question).map_err(|error| error.to_string())?;
    output.flush().map_err(|error| error.to_string())?;
    let mut line = String::new();
    let read = input.read_line(&mut line).map_err(|error| error.to_string())?;
    if read == 0 {
        return Err("unexpected end of input".to_string());
    }
    Ok(line.trim().to_string())
}

/// Signs in, asking for whatever is still missing, and returns the screen
/// the session ends on.
///
/// A wrong answer is reported and asked again; after [`MAX_FAILURES`]
/// failures the flow stops with the last message.
pub fn auth<B: Backend>(
    app: &mut App<B>,
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<String, String> {
    app.runtime.dispatch(Action::DismissToast);
    let mut failures = 0;
    for _ in 0..MAX_PASSES {
        let (screen, step) = app
            .runtime
            .shared()
            .with_state(|state| (state.screen.clone(), state.auth.clone()));
        if screen != Screen::Auth || step == AuthStep::Ready {
            break;
        }
        if let Some(why) = app.error() {
            failures += 1;
            if failures >= MAX_FAILURES {
                return Err(why);
            }
            writeln!(output, "{}", why).map_err(|error| error.to_string())?;
            app.runtime.dispatch(Action::DismissToast);
        }
        match step {
            AuthStep::Phone => {
                let phone = ask(input, output, "Phone number (with country code): ")?;
                app.runtime.dispatch(Action::InputChanged { id: "phone".to_string(), value: phone });
                app.runtime.dispatch(Action::SubmitPhone);
            }
            AuthStep::Code { .. } => {
                let code = ask(input, output, "Code: ")?;
                app.runtime.dispatch(Action::InputChanged { id: "code".to_string(), value: code });
                app.runtime.dispatch(Action::SubmitCode);
            }
            AuthStep::Password { .. } => return Err("Two-step verification is not supported by the legacy backend; use `vdsgram tg auth`".into()),
            AuthStep::SignUp { .. } => {
                let first = ask(input, output, "First name: ")?;
                let last = ask(input, output, "Last name (optional): ")?;
                app.runtime.dispatch(Action::InputChanged {
                    id: "first_name".to_string(),
                    value: first,
                });
                app.runtime
                    .dispatch(Action::InputChanged { id: "last_name".to_string(), value: last });
                app.runtime.dispatch(Action::SubmitName);
            }
            AuthStep::Ready => break,
        }
    }
    app.runtime.poll(SETTLE);
    if let Some(why) = app.error() {
        return Err(why);
    }
    if app.screen_of() == Screen::Auth {
        return Err(app.not_signed_in());
    }
    Ok(app.screen())
}
