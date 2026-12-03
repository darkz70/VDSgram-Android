//! The `vdsgram` command.

use std::env;
use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;

use vdsgram_android::ClientBackend;
use vdsgram_cli::app::{self, App};
use vdsgram_cli::options::{Command, Options, USAGE};
use vdsgram_cli::repl;

mod check;
mod telegram;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let options =
        match Options::parse(&args, &|name| env::var(name).ok(), io::stdout().is_terminal()) {
            Ok(options) => options,
            Err(why) => {
                eprintln!("vdsgram: {}\n\n{}", why, USAGE);
                return ExitCode::from(2);
            }
        };
    match run(options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("vdsgram: {}", why);
            ExitCode::FAILURE
        }
    }
}

fn run(options: Options) -> Result<(), String> {
    match options.command {
        Command::Help => {
            print!("{}", USAGE);
            return Ok(());
        }
        Command::Check => return check::run(&options.config),
        Command::TgAuth | Command::TgChats | Command::TgWatch | Command::TgRepl | Command::TgLogOut | Command::TgRead { .. } | Command::TgHistory { .. } | Command::TgSend { .. } => {
            return telegram::run(&options.config, &options.command);
        }
        Command::Version => {
            println!("vdsgram {}", vdsgram_cli::VERSION);
            return Ok(());
        }
        _ => {}
    }

    let mut app = App::new(ClientBackend::new(&options.config), options.width, options.colors);
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let mut output = io::stdout().lock();
    let text = match &options.command {
        Command::Auth => app::auth(&mut app, &mut input, &mut output)?,
        Command::Repl => return repl::run(&mut app, &mut input, &mut output),
        other => app::run(&mut app, other)?,
    };
    print!("{}", text);
    let _ = io::stdout().flush();
    Ok(())
}
