//! Auth key storage.
//!
//! An auth key is the long lived credential of a datacenter, so it has to
//! outlive the process. [`FileKeyStore`] keeps one file per datacenter;
//! [`MemoryKeyStore`] is for tests and for clients that persist elsewhere.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use vdsgram_mtproto::AuthKey;
use vdsgram_mtproto::AUTH_KEY_LEN;

/// Where the auth keys of the datacenters are kept.
pub trait AuthKeyStore {
    fn load(&self, dc_id: i32) -> Option<AuthKey>;
    fn save(&mut self, dc_id: i32, key: &AuthKey);
    fn remove(&mut self, dc_id: i32);
    /// The datacenters that have a key, in ascending order.
    fn ids(&self) -> Vec<i32> {
        Vec::new()
    }
}

/// Keys that only live as long as the process.
#[derive(Clone, Debug, Default)]
pub struct MemoryKeyStore {
    keys: BTreeMap<i32, AuthKey>,
}

impl AuthKeyStore for MemoryKeyStore {
    fn load(&self, dc_id: i32) -> Option<AuthKey> {
        self.keys.get(&dc_id).cloned()
    }

    fn save(&mut self, dc_id: i32, key: &AuthKey) {
        self.keys.insert(dc_id, key.clone());
    }

    fn remove(&mut self, dc_id: i32) {
        self.keys.remove(&dc_id);
    }

    fn ids(&self) -> Vec<i32> {
        self.keys.keys().copied().collect()
    }
}

/// The textual form of a key: 512 hexadecimal digits.
pub fn encode_key(key: &AuthKey) -> String {
    let mut out = String::with_capacity(AUTH_KEY_LEN * 2);
    for byte in key.key() {
        out.push_str(&format!("{:02x}", byte));
    }
    out
}

/// Parses the textual form of a key.
pub fn decode_key(text: &str) -> Option<AuthKey> {
    let text = text.trim();
    if text.len() != AUTH_KEY_LEN * 2 {
        return None;
    }
    let mut key = [0u8; AUTH_KEY_LEN];
    for (i, byte) in key.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(AuthKey::new(key))
}

/// One file per datacenter inside a directory.
#[derive(Clone, Debug)]
pub struct FileKeyStore {
    dir: PathBuf,
}

impl FileKeyStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        FileKeyStore { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, dc_id: i32) -> PathBuf {
        self.dir.join(format!("authkey{}.key", dc_id))
    }
}

impl AuthKeyStore for FileKeyStore {
    fn load(&self, dc_id: i32) -> Option<AuthKey> {
        decode_key(&fs::read_to_string(self.path(dc_id)).ok()?)
    }

    fn save(&mut self, dc_id: i32, key: &AuthKey) {
        // The directory is created lazily: a store may be built before the
        // first key exists.
        if fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        // Write to a temporary file and rename, so a crash never leaves a
        // half written key behind.
        let path = self.path(dc_id);
        let tmp = path.with_extension("tmp");
        if fs::write(&tmp, encode_key(key)).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }

    fn remove(&mut self, dc_id: i32) {
        let _ = fs::remove_file(self.path(dc_id));
    }

    fn ids(&self) -> Vec<i32> {
        let mut ids = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.dir) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let name = match name.to_str() {
                    Some(name) => name,
                    None => continue,
                };
                if let Some(id) = name.strip_prefix("authkey").and_then(|n| n.strip_suffix(".key")) {
                    if let Ok(id) = id.parse::<i32>() {
                        ids.push(id);
                    }
                }
            }
        }
        ids.sort_unstable();
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(seed: u8) -> AuthKey {
        let mut bytes = [0u8; AUTH_KEY_LEN];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = (i as u8).wrapping_mul(7).wrapping_add(seed);
        }
        AuthKey::new(bytes)
    }

    #[test]
    fn keys_round_trip_through_text() {
        let original = key(3);
        let text = encode_key(&original);
        assert_eq!(text.len(), AUTH_KEY_LEN * 2);
        assert_eq!(decode_key(&text), Some(original));
        // Surrounding whitespace and a trailing newline are fine.
        assert_eq!(decode_key(&format!("{}\n", text)), Some(key(3)));
        assert_eq!(decode_key(""), None);
        assert_eq!(decode_key(&text[..510]), None);
        assert_eq!(decode_key(&format!("{}zz", &text[..510])), None);
    }

    #[test]
    fn memory_store_keeps_keys_per_datacenter() {
        let mut store = MemoryKeyStore::default();
        assert_eq!(store.load(2), None);
        assert!(store.ids().is_empty());
        store.save(2, &key(1));
        store.save(5, &key(2));
        assert_eq!(store.load(2), Some(key(1)));
        assert_eq!(store.load(5), Some(key(2)));
        assert_eq!(store.ids(), vec![2, 5]);
        store.remove(2);
        assert_eq!(store.load(2), None);
        assert_eq!(store.ids(), vec![5]);
    }

    #[test]
    fn file_store_persists_keys() {
        // The sandbox test runner only exposes one directory, so the test
        // uses it when it is told to. WASI has no temporary directory at
        // all, so the test is skipped there unless the variable is set.
        let dir = match std::env::var("VDSGRAM_TEST_DIR") {
            Ok(dir) => PathBuf::from(dir).join("vdsgram-file-store"),
            Err(_) => {
                if cfg!(target_os = "wasi") {
                    eprintln!("skipping: VDSGRAM_TEST_DIR is not set");
                    return;
                }
                std::env::temp_dir().join("vdsgram-file-store")
            }
        };
        if fs::create_dir_all(&dir).is_err() {
            eprintln!("skipping: {} is not writable", dir.display());
            return;
        }
        let _ = fs::remove_dir_all(&dir);
        let mut store = FileKeyStore::new(&dir);
        assert_eq!(store.load(2), None);
        store.save(2, &key(1));
        store.save(4, &key(9));
        // A second store over the same directory sees the same keys.
        let other = FileKeyStore::new(&dir);
        assert_eq!(other.load(2), Some(key(1)));
        assert_eq!(other.load(4), Some(key(9)));
        assert_eq!(other.ids(), vec![2, 4]);
        store.remove(2);
        assert_eq!(other.load(2), None);
        assert_eq!(other.ids(), vec![4]);
        let _ = fs::remove_dir_all(&dir);
    }
}
