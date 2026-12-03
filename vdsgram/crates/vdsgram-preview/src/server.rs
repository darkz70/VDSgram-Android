//! A tiny HTTP server for the preview: one page and one action endpoint.
//!
//! The state of a session is the log of the actions that were posted, so
//! the server keeps nothing in memory and can be restarted at any time.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;

use crate::demo::{self, Screen};
use crate::html;

/// What a client asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub body: String,
}

/// What the server answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub location: Option<String>,
    pub body: String,
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        303 => "See Other",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Internal Server Error",
    }
}

impl Response {
    /// The bytes to send.
    pub fn to_wire(&self) -> Vec<u8> {
        let mut out = format!("HTTP/1.1 {} {}\r\n", self.status, reason(self.status));
        out.push_str(&format!("Content-Type: {}\r\n", self.content_type));
        out.push_str(&format!("Content-Length: {}\r\n", self.body.len()));
        if let Some(location) = &self.location {
            out.push_str(&format!("Location: {}\r\n", location));
        }
        out.push_str("Connection: close\r\n\r\n");
        out.push_str(&self.body);
        out.into_bytes()
    }
}

/// Reads the request line of a head.
pub fn parse_request(head: &str, body: &str) -> Option<Request> {
    let line = head.lines().next()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_string();
    let path = parts.next()?.to_string();
    Some(Request { method, path, body: body.to_string() })
}

/// The page for the state that `log` describes.
pub fn page(log: &Path, screen: Screen) -> String {
    let mut state = demo::demo_state(screen, false);
    if let Ok(text) = fs::read_to_string(log) {
        // A damaged log still shows the page it can produce.
        let _ = demo::replay(&mut state, &text);
    }
    html::render_page(&state)
}

fn append(log: &Path, line: &str) -> io::Result<()> {
    if let Some(parent) = log.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let mut file = OpenOptions::new().create(true).append(true).open(log)?;
    file.write_all(format!("{}\n", line).as_bytes())
}

/// Answers one request.
pub fn route(log: &Path, request: &Request) -> Response {
    let text = |status: u16, body: &str| Response {
        status,
        content_type: "text/plain; charset=utf-8",
        location: None,
        body: body.to_string(),
    };
    match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => Response {
            status: 200,
            content_type: "text/html; charset=utf-8",
            location: None,
            body: page(log, Screen::Chats),
        },
        ("POST", "/action") => {
            let line = request.body.trim();
            if line.is_empty() || line.contains('\n') {
                return text(400, "expected one line of JSON");
            }
            if let Err(why) = demo::parse_action(line) {
                return text(400, &why);
            }
            match append(log, line) {
                Ok(()) => Response {
                    status: 303,
                    content_type: "text/plain; charset=utf-8",
                    location: Some("/".to_string()),
                    body: String::new(),
                },
                Err(why) => text(500, &why.to_string()),
            }
        }
        ("GET", "/favicon.ico") => Response {
            status: 204,
            content_type: "text/plain; charset=utf-8",
            location: None,
            body: String::new(),
        },
        _ => text(404, "not found"),
    }
}

fn content_length(head: &str) -> usize {
    head.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            if name.eq_ignore_ascii_case("content-length") {
                value.trim().parse().ok()
            } else {
                None
            }
        })
        .unwrap_or(0)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

fn handle(stream: &mut TcpStream, log: &Path) -> io::Result<()> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(at) = find(&buffer, b"\r\n\r\n") {
            break at + 4;
        }
        if buffer.len() > 64 * 1024 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "the head is too large"));
        }
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            return Ok(());
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).to_string();
    let length = content_length(&head).min(1024 * 1024);
    while buffer.len() < head_end + length {
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let available = buffer.len().min(head_end + length);
    let body = String::from_utf8_lossy(&buffer[head_end..available]).to_string();
    let request = parse_request(&head, &body)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not a request"))?;
    stream.write_all(&route(log, &request).to_wire())?;
    stream.flush()
}

/// Serves the preview on `port` until the process is stopped.
pub fn serve(log: &Path, port: u16) -> io::Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", port))?;
    eprintln!("VDSgram preview on http://0.0.0.0:{}", port);
    for stream in listener.incoming() {
        let mut stream = match stream {
            Ok(stream) => stream,
            Err(why) => {
                eprintln!("connection failed: {}", why);
                continue;
            }
        };
        if let Err(why) = handle(&mut stream, log) {
            eprintln!("request failed: {}", why);
        }
    }
    Ok(())
}
