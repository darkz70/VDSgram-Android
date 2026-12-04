//! The account of the stock client, read from its own database file.
//!
//! The stock engine stores everything in `<files>/tgnet.dat`: the current
//! datacenter and, for each datacenter, the permanent authorization key that
//! keeps the user signed in. The format is a versioned little-endian stream of
//! the C++ engine (`ConnectionsManager::saveConfigInternal` and
//! `Datacenter::serializeToStream`).
//!
//! The engine must not need a second login, so the key of the signed-in user is
//! read here and handed to the grammers session. The file itself is never
//! written: the stock client stays the owner of its database.

/// The account of the stock client that the engine can drive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    /// The datacenter that holds the user's authorization key.
    pub dc_id: i32,
    /// The 256-byte permanent authorization key, exactly as the server issued it.
    pub auth_key: [u8; 256],
}

/// The highest file version this reader understands, matching the stock engine.
const MAX_VERSION: u32 = 5;
/// The version of a datacenter record in the stock engine.
const DATACENTER_MAX_VERSION: u32 = 13;

/// Reads the account of the stock client from the file's bytes.
///
/// Returns `None` when the file is not a configuration of the signed-in stock
/// client, when its version is newer than this reader, or when its key is
/// missing. A malformed file is never an error: the caller falls back to its
/// own storage.
pub fn read(data: &[u8]) -> Option<Account> {
    let mut cursor = Cursor::new(data);
    let version = cursor.int32()? as u32;
    if version > MAX_VERSION {
        return None;
    }
    cursor.boolean()?; // test backend
    if version >= 3 {
        cursor.boolean()?; // client blocked
    }
    if version >= 4 {
        cursor.string()?; // last initiated language code
    }
    if !cursor.boolean()? {
        // The client holds no account yet.
        return None;
    }
    let current_dc = cursor.int32()? as u32;
    cursor.int32()?; // time difference
    cursor.int32()?; // last datacenter update
    cursor.int64()?; // push session identifier
    if version >= 2 {
        cursor.boolean()?; // registered for internal push
    }
    if version >= 5 {
        cursor.int32()?; // last server time
    }
    let sessions = cursor.int32()? as usize;
    for _ in 0..sessions {
        cursor.int64()?;
    }
    let count = cursor.int32()? as usize;
    let mut account = None;
    for _ in 0..count {
        let (dc_id, key) = read_datacenter(&mut cursor)?;
        if dc_id == current_dc {
            account = Some((dc_id, key));
        }
    }
    let (dc_id, Some(auth_key)) = account? else {
        // The signed-in datacenter carries no key: the account is unusable.
        return None;
    };
    Some(Account { dc_id: dc_id as i32, auth_key })
}

/// One datacenter record; returns its identifier and its permanent key, which
/// only datacenters the user signed in on have.
fn read_datacenter(cursor: &mut Cursor) -> Option<(u32, Option<[u8; 256]>)> {
    let version = cursor.int32()? as u32;
    if version < 2 || version > DATACENTER_MAX_VERSION {
        return None;
    }
    let dc_id = cursor.int32()? as u32;
    if version >= 3 {
        cursor.int32()?; // layer of the last init connection
    }
    if version >= 10 {
        cursor.int32()?; // layer of the last media init connection
    }
    let arrays = if version >= 5 { 4 } else { 1 };
    for _ in 0..arrays {
        let addresses = cursor.int32()? as usize;
        for _ in 0..addresses {
            cursor.string()?;
            cursor.int32()?; // port
            if version >= 7 {
                cursor.int32()?; // flags
            }
            if version >= 11 {
                cursor.string()?; // proxy secret
            } else if version >= 9 {
                cursor.string()?; // proxy secret, older encoding
            }
        }
    }
    if version >= 6 {
        cursor.boolean()?; // CDN datacenter
    }
    // The key is a raw int32 length followed by the raw bytes, not a TL
    // byte array: `Datacenter::serializeToStream` writes it that way.
    let key = read_key(cursor, version)?;
    // The record continues; the next one starts after it.
    cursor.int64()?; // identifier of the permanent key
    if version >= 8 {
        read_key(cursor, version)?; // temporary key
        cursor.int64()?; // its identifier
    }
    if version >= 12 {
        read_key(cursor, version)?; // temporary media key
        cursor.int64()?; // its identifier
    }
    cursor.int32()?; // the datacenter is authorized
    skip_salts(cursor)?;
    if version >= 13 {
        skip_salts(cursor)?; // media salts
    }
    Some((dc_id, key))
}

/// A raw length-prefixed key, or `None` when the datacenter has none.
fn read_key(cursor: &mut Cursor, _version: u32) -> Option<Option<[u8; 256]>> {
    match cursor.int32()? {
        0 => Some(None),
        256 => {
            let mut key = [0u8; 256];
            key.copy_from_slice(cursor.take(256)?);
            Some(Some(key))
        }
        // A truncated or damaged key makes the rest of the file unreadable.
        _ => None,
    }
}

/// A list of server salts: `valid_since`, `valid_until` and the salt itself.
fn skip_salts(cursor: &mut Cursor) -> Option<()> {
    let count = cursor.int32()? as usize;
    for _ in 0..count {
        cursor.int32()?;
        cursor.int32()?;
        cursor.int64()?;
    }
    Some(())
}
}

/// A little-endian reader of the stock engine's stream.
struct Cursor<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.position.checked_add(count)?;
        let bytes = self.data.get(self.position..end)?;
        self.position = end;
        Some(bytes)
    }

    fn int32(&mut self) -> Option<i32> {
        let bytes = self.take(4)?;
        Some(i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn int64(&mut self) -> Option<i64> {
        let bytes = self.take(8)?;
        Some(i64::from_le_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    /// The engine writes a boolean as one of the two TL identifiers.
    fn boolean(&mut self) -> Option<bool> {
        match self.int32()? as u32 {
            0x9972_75b5 => Some(true),
            0xbc79_9737 => Some(false),
            _ => None,
        }
    }

    fn string(&mut self) -> Option<String> {
        let bytes = self.byte_array()?.unwrap_or_default();
        String::from_utf8(bytes).ok()
    }

    /// A length-prefixed byte array with 4-byte padding; `None` is an empty one.
    fn byte_array(&mut self) -> Option<Option<Vec<u8>>> {
        let first = *self.take(1)?.first()?;
        let (length, prefix) = if first < 254 {
            (first as usize, 1)
        } else {
            let bytes = self.take(3)?;
            ((bytes[0] as usize) | ((bytes[1] as usize) << 8) | ((bytes[2] as usize) << 16), 4)
        };
        let bytes = self.take(length)?.to_vec();
        let padding = (4 - (length + prefix) % 4) % 4;
        self.take(padding)?;
        Some(if bytes.is_empty() { None } else { Some(bytes) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writer() -> Vec<u8> {
        Vec::new()
    }

    fn write_int32(out: &mut Vec<u8>, value: i32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn write_int64(out: &mut Vec<u8>, value: i64) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn write_bool(out: &mut Vec<u8>, value: bool) {
        write_int32(out, if value { 0x9972_75b5u32 as i32 } else { 0xbc79_9737u32 as i32 });
    }

    fn write_string(out: &mut Vec<u8>, value: &str) {
        write_byte_array(out, value.as_bytes());
    }

    fn write_byte_array(out: &mut Vec<u8>, bytes: &[u8]) {
        let prefix = if bytes.len() < 254 {
            out.push(bytes.len() as u8);
            1
        } else {
            out.push(254);
            out.push((bytes.len() & 0xff) as u8);
            out.push(((bytes.len() >> 8) & 0xff) as u8);
            out.push(((bytes.len() >> 16) & 0xff) as u8);
            4
        };
        out.extend_from_slice(bytes);
        let padding = (4 - (bytes.len() + prefix) % 4) % 4;
        out.extend(std::iter::repeat(0u8).take(padding));
    }

    /// Builds a file with the given datacenters and a key on the first one.
    fn configuration(current_dc: u32, datacenters: &[(u32, Option<[u8; 256]>)]) -> Vec<u8> {
        let mut out = writer();
        write_int32(&mut out, 5);
        write_bool(&mut out, false);
        write_bool(&mut out, false);
        write_string(&mut out, "en");
        write_bool(&mut out, true);
        write_int32(&mut out, current_dc as i32);
        write_int32(&mut out, 42);
        write_int32(&mut out, 0);
        write_int64(&mut out, 7);
        write_bool(&mut out, false);
        write_int32(&mut out, 1_700_000_000);
        write_int32(&mut out, 0);
        write_int32(&mut out, datacenters.len() as i32);
        for (id, key) in datacenters {
            write_int32(&mut out, 13);
            write_int32(&mut out, *id as i32);
            write_int32(&mut out, 235);
            write_int32(&mut out, 0);
            for _ in 0..4 {
                write_int32(&mut out, 0);
            }
            write_bool(&mut out, false);
            match key {
                Some(key) => {
                    write_int32(&mut out, key.len() as i32);
                    out.extend_from_slice(key);
                }
                None => write_int32(&mut out, 0),
            }
            write_int64(&mut out, 0);
            write_int32(&mut out, 0);
            write_int64(&mut out, 0);
            write_int32(&mut out, 0);
            write_int64(&mut out, 0);
            write_int32(&mut out, 1);
            write_int32(&mut out, 0);
            write_int32(&mut out, 0);
        }
        out
    }

    #[test]
    fn the_signed_in_account_is_read() {
        let key = [7u8; 256];
        let data = configuration(2, &[(2, Some(key)), (4, None)]);
        let account = read(&data).expect("the account is found");
        assert_eq!(account.dc_id, 2);
        assert_eq!(account.auth_key, key);
    }

    #[test]
    fn a_client_without_an_account_is_not_used() {
        let mut data = configuration(2, &[(2, Some([1u8; 256]))]);
        // The "has an account" flag sits after the version, the blocked flag and
        // the language: the string "en" takes a length byte, two bytes and one
        // padding byte, so the flag starts at 16.
        let flag = 16;
        data[flag..flag + 4].copy_from_slice(&(0xbc79_9737u32 as i32).to_le_bytes());
        assert_eq!(read(&data), None, "no signed-in user");
    }

    #[test]
    fn a_missing_key_or_a_foreign_file_is_ignored() {
        assert_eq!(read(&configuration(2, &[(2, None)])), None, "no key on the home dc");
        assert_eq!(read(&configuration(9, &[(2, Some([1u8; 256]))])), None, "unknown home dc");
        assert_eq!(read(b"not a configuration"), None);
        assert_eq!(read(&[]), None);
    }
}
