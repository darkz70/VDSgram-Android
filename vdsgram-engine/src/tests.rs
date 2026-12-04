//! Unit tests that do not need a Telegram account.

use std::sync::{Arc, Mutex};

use vdsgram_engine::engine::{describe, parse_config, wrap_in_layer, Callbacks, Engine, ERROR_GENERIC};

use vdsgram_telegram::{RawError, Settings};

#[derive(Default)]
struct Recorder {
    done: Mutex<Vec<(i32, bool)>>,
    states: Mutex<Vec<i32>>,
}

impl Callbacks for Recorder {
    fn on_complete(&self, token: i32, body: Option<Vec<u8>>, error: Option<(i32, String)>) {
        assert!(body.is_some() != error.is_some(), "exactly one of body or error");
        self.done.lock().unwrap().push((token, body.is_some()));
    }

    fn on_state(&self, state: i32) {
        self.states.lock().unwrap().push(state);
    }
}

fn settings(dir: &std::path::Path) -> Settings {
    Settings { api_id: 1, api_hash: String::new(), session_path: dir.join("engine.session") }
}

/// The client's own layer; the tests only need a plausible value.
const LAYER: i32 = 235;

fn start(dir: &std::path::Path, callbacks: Arc<Recorder>) -> Engine {
    Engine::start(settings(dir), LAYER, callbacks).expect("start the engine")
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
fn the_host_body_is_wrapped_in_its_own_layer() {
    let body = [0x18, 0xd2, 0x76, 0x0e];
    let wrapped = wrap_in_layer(&body, LAYER);
    assert_eq!(wrapped.len(), body.len() + 8);
    assert_eq!(&wrapped[..4], &0xda9b0d0du32.to_le_bytes(), "invokeWithLayer");
    assert_eq!(&wrapped[4..8], &LAYER.to_le_bytes(), "the layer of the host");
    assert_eq!(&wrapped[8..], &body, "the host body stays untouched");
}

#[test]
fn server_errors_keep_their_code_and_name() {
    let rpc = RawError::Rpc { code: 420, text: "FLOOD_WAIT_31".into() };
    assert_eq!(describe(&rpc), (420, "FLOOD_WAIT_31".into()));
    let network = RawError::Network("connection reset".into());
    assert_eq!(describe(&network), (ERROR_GENERIC, "connection reset".into()));
}

#[test]
fn a_new_engine_has_no_authorization_key() {
    let dir = temp_dir();
    let recorder = Arc::new(Recorder::default());
    let engine = start(&dir, recorder);
    assert!(!engine.has_auth_key(), "a fresh session has no key yet");
    engine.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn message_identifiers_grow_and_stay_second_aligned() {
    let dir = temp_dir();
    let engine = start(&dir, Arc::new(Recorder::default()));
    let first = engine.next_message_id();
    let second = engine.next_message_id();
    assert_eq!(engine.layer(), LAYER, "the engine reports the host's layer");
    assert!(second > first, "identifiers are monotonic");
    assert_eq!((first & 0xffff_fffc) + 4, second & 0xffff_fffc, "the counter grows by 4");
    engine.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn closing_an_engine_stops_its_queue() {
    let dir = temp_dir();
    let engine = start(&dir, Arc::new(Recorder::default()));
    engine.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_request_after_close_is_refused() {
    let dir = temp_dir();
    let engine = start(&dir, Arc::new(Recorder::default()));
    engine.close();
    // Nothing can be queued once the worker is stopped; the token is not kept.
    assert!(!engine.submit(1, vec![0, 0, 0, 0]), "a closed engine refuses requests");
    engine.close();
    let _ = std::fs::remove_dir_all(&dir);
}
