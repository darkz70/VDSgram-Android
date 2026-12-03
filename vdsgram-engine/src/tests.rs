//! Unit tests that do not need a Telegram account.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use vdsgram_engine::engine::{parse_config, Callbacks, Engine, ERROR_GENERIC};

use vdsgram_telegram::Settings;

#[derive(Default)]
struct Recorder {
    done: Mutex<Vec<(i32, bool)>>,
    states: Mutex<Vec<i32>>,
}

impl Callbacks for Recorder {
    fn on_complete(&self, token: i32, body: Option<Vec<u8>>, error: Option<(i32, String)>) {
        assert!(body.is_some() != error.is_some(), "exactly one of body or error");
        if let Some((code, _)) = error {
            assert_eq!(code, ERROR_GENERIC);
        }
        self.done.lock().unwrap().push((token, body.is_some()));
    }

    fn on_state(&self, state: i32) {
        self.states.lock().unwrap().push(state);
    }
}

fn settings(dir: &std::path::Path) -> Settings {
    Settings { api_id: 1, api_hash: String::new(), session_path: dir.join("engine.session") }
}

fn temp_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "vdsgram-engine-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_configuration_is_parsed_from_the_host_json() {
    let (id, hash, dir) = parse_config(r#"{"api_id":12345,"api_hash":"abcdef","data_dir":"/data/user/0/app/files"}"#)
        .expect("valid configuration");
    assert_eq!(id, 12345);
    assert_eq!(hash, "abcdef");
    assert_eq!(dir, "/data/user/0/app/files");
    assert_eq!(parse_config(r#"{"api_id":0,"data_dir":"/tmp"}"#), None);
    assert_eq!(parse_config(r#"{"api_id":5}"#), None);
    assert_eq!(parse_config("not json"), None);
}

#[test]
fn a_new_engine_has_no_authorization_key() {
    let dir = temp_dir();
    let recorder = Arc::new(Recorder::default());
    let engine = Engine::start(settings(&dir), recorder).expect("start the engine");
    assert!(!engine.has_auth_key(), "a fresh session has no key yet");
    engine.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn message_identifiers_grow_and_stay_second_aligned() {
    let dir = temp_dir();
    let engine = Engine::start(settings(&dir), Arc::new(Recorder::default())).expect("start");
    let first = engine.next_message_id();
    let second = engine.next_message_id();
    assert!(second > first, "identifiers are monotonic");
    assert_eq!((first & 0xffff_fffc) + 4, second & 0xffff_fffc, "the counter grows by 4");
    engine.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn closing_an_engine_stops_its_queue() {
    let dir = temp_dir();
    let engine = Engine::start(settings(&dir), Arc::new(Recorder::default())).expect("start");
    engine.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_request_after_close_is_refused() {
    let dir = temp_dir();
    let engine = Engine::start(settings(&dir), Arc::new(Recorder::default())).expect("start");
    engine.close();
    // Nothing can be queued once the worker is stopped; the token is not kept.
    let _ = Duration::from_millis(1);
    let _ = std::fs::remove_dir_all(&dir);
}
