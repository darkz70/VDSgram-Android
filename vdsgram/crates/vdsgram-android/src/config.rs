//! What the Android side tells the native library when it starts.
//!
//! The Java class passes one JSON object:
//!
//! ```json
//! {
//!   "api_id": 12345,
//!   "api_hash": "0123456789abcdef0123456789abcdef",
//!   "test_mode": false,
//!   "dc_id": 0,
//!   "data_dir": "/data/user/0/org.vdsgram/files/vdsgram",
//!   "device_model": "Pixel 8",
//!   "system_version": "Android 15",
//!   "app_version": "1.0",
//!   "lang_code": "en",
//!   "dark": true,
//!   "timeout_ms": 30000
//! }
//! ```
//!
//! `api_id` and `api_hash` are the credentials of the application from
//! <https://my.telegram.org> and are the only required fields.

use std::path::PathBuf;

use vdsgram_ui::json::Json;

/// The settings of one session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub api_id: i32,
    pub api_hash: String,
    /// Talk to the test servers.
    pub test_mode: bool,
    /// The datacenter to connect to; 0 picks the nearest one.
    pub dc_id: i32,
    /// Where the auth keys are kept. Without it they only live as long as
    /// the process.
    pub data_dir: Option<PathBuf>,
    pub device_model: String,
    pub system_version: String,
    pub app_version: String,
    pub lang_code: String,
    /// Start with the dark theme.
    pub dark: bool,
    /// How long a request waits for its answer.
    pub timeout_ms: u64,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            api_id: 0,
            api_hash: String::new(),
            test_mode: false,
            dc_id: 0,
            data_dir: None,
            device_model: "VDSgram".to_string(),
            system_version: "Android".to_string(),
            app_version: "0.1.0".to_string(),
            lang_code: "en".to_string(),
            dark: false,
            timeout_ms: 30_000,
        }
    }
}

impl Config {
    /// Reads the configuration from its JSON form.
    pub fn from_json(text: &str) -> Result<Config, String> {
        let json = Json::parse(text).map_err(|error| error.to_string())?;
        let mut config = Config::default();

        let api_id = json.get("api_id").and_then(|value| value.as_i64()).ok_or("api_id is missing")?;
        if api_id <= 0 || api_id > i32::MAX as i64 {
            return Err("api_id must be a positive 32 bit number".to_string());
        }
        config.api_id = api_id as i32;

        let api_hash = json.get("api_hash").and_then(|value| value.as_str()).ok_or("api_hash is missing")?;
        if api_hash.is_empty() {
            return Err("api_hash is empty".to_string());
        }
        config.api_hash = api_hash.to_string();

        if let Some(value) = json.get("test_mode").and_then(|value| value.as_bool()) {
            config.test_mode = value;
        }
        if let Some(value) = json.get("dc_id").and_then(|value| value.as_i64()) {
            config.dc_id = value.clamp(0, i32::MAX as i64) as i32;
        }
        if let Some(value) = json.get("data_dir").and_then(|value| value.as_str()) {
            if !value.is_empty() {
                config.data_dir = Some(PathBuf::from(value));
            }
        }
        if let Some(value) = json.get("device_model").and_then(|value| value.as_str()) {
            if !value.is_empty() {
                config.device_model = value.to_string();
            }
        }
        if let Some(value) = json.get("system_version").and_then(|value| value.as_str()) {
            if !value.is_empty() {
                config.system_version = value.to_string();
            }
        }
        if let Some(value) = json.get("app_version").and_then(|value| value.as_str()) {
            if !value.is_empty() {
                config.app_version = value.to_string();
            }
        }
        if let Some(value) = json.get("lang_code").and_then(|value| value.as_str()) {
            if !value.is_empty() {
                config.lang_code = value.to_string();
            }
        }
        if let Some(value) = json.get("dark").and_then(|value| value.as_bool()) {
            config.dark = value;
        }
        if let Some(value) = json.get("timeout_ms").and_then(|value| value.as_i64()) {
            config.timeout_ms = value.clamp(1_000, 120_000) as u64;
        }
        Ok(config)
    }

    /// The JSON form of the configuration.
    pub fn to_json(&self) -> String {
        let path = |value: &Option<PathBuf>| match value {
            Some(path) => Json::String(path.to_string_lossy().to_string()),
            None => Json::Null,
        };
        Json::Object(vec![
            ("api_id".to_string(), Json::Int(self.api_id as i64)),
            ("api_hash".to_string(), Json::String(self.api_hash.clone())),
            ("test_mode".to_string(), Json::Bool(self.test_mode)),
            ("dc_id".to_string(), Json::Int(self.dc_id as i64)),
            ("data_dir".to_string(), path(&self.data_dir)),
            ("device_model".to_string(), Json::String(self.device_model.clone())),
            ("system_version".to_string(), Json::String(self.system_version.clone())),
            ("app_version".to_string(), Json::String(self.app_version.clone())),
            ("lang_code".to_string(), Json::String(self.lang_code.clone())),
            ("dark".to_string(), Json::Bool(self.dark)),
            ("timeout_ms".to_string(), Json::Int(self.timeout_ms as i64)),
        ])
        .to_string()
    }
}
