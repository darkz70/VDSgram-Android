//! The preview binary: prints the page, prints the text rendering or
//! serves the page over HTTP.

use std::env;
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitCode;

use vdsgram_preview::demo::{self, Screen};
use vdsgram_preview::{html, server};
use vdsgram_ui::{render_text, view, TextOptions};

const USAGE: &str = "usage:
  vdsgram-preview html  [--screen auth|chats|chat|settings] [--dark] [--actions FILE]
  vdsgram-preview text  [--screen ...] [--dark] [--width 80] [--actions FILE]
  vdsgram-preview serve [--port 8080] [--actions FILE]";

fn value(args: &[String], index: &mut usize, name: &str) -> Option<String> {
    *index += 1;
    match args.get(*index) {
        Some(value) => Some(value.clone()),
        None => {
            eprintln!("{} needs a value", name);
            None
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or("html");
    let mut screen = Screen::Chats;
    let mut dark = false;
    let mut log: Option<PathBuf> = None;
    let mut port: u16 = 8080;
    let mut width: usize = 80;

    let mut index = 1;
    while index < args.len() {
        let option = args[index].clone();
        match option.as_str() {
            "--screen" => match value(&args, &mut index, "--screen") {
                Some(name) => match Screen::parse(&name) {
                    Some(parsed) => screen = parsed,
                    None => {
                        eprintln!("unknown screen '{}'", name);
                        return ExitCode::from(2);
                    }
                },
                None => return ExitCode::from(2),
            },
            "--dark" => dark = true,
            "--actions" => match value(&args, &mut index, "--actions") {
                Some(path) => log = Some(PathBuf::from(path)),
                None => return ExitCode::from(2),
            },
            "--port" => match value(&args, &mut index, "--port") {
                Some(text) => match text.parse() {
                    Ok(parsed) => port = parsed,
                    Err(_) => {
                        eprintln!("'{}' is not a port", text);
                        return ExitCode::from(2);
                    }
                },
                None => return ExitCode::from(2),
            },
            "--width" => match value(&args, &mut index, "--width") {
                Some(text) => match text.parse() {
                    Ok(parsed) => width = parsed,
                    Err(_) => {
                        eprintln!("'{}' is not a width", text);
                        return ExitCode::from(2);
                    }
                },
                None => return ExitCode::from(2),
            },
            other => {
                eprintln!("unknown option '{}'\n{}", other, USAGE);
                return ExitCode::from(2);
            }
        }
        index += 1;
    }

    match command {
        "html" | "text" => {
            let mut state = demo::demo_state(screen, dark);
            if let Some(path) = &log {
                let text = match std::fs::read_to_string(path) {
                    Ok(text) => text,
                    Err(why) => {
                        eprintln!("{}: {}", path.display(), why);
                        return ExitCode::FAILURE;
                    }
                };
                if let Err(why) = demo::replay(&mut state, &text) {
                    eprintln!("{}: {}", path.display(), why);
                    return ExitCode::FAILURE;
                }
            }
            if command == "html" {
                print!("{}", html::render_page(&state));
            } else {
                print!("{}", render_text(&view(&state), &TextOptions { width, colors: false }));
            }
            let _ = std::io::stdout().flush();
            ExitCode::SUCCESS
        }
        "serve" => {
            let log = log.unwrap_or_else(|| PathBuf::from("preview-actions.log"));
            match server::serve(&log, port) {
                Ok(()) => ExitCode::SUCCESS,
                Err(why) => {
                    eprintln!("cannot serve on port {}: {}", port, why);
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!("{}", USAGE);
            ExitCode::from(2)
        }
    }
}
