//! Message level of MTProto: auth keys, `msg_key` derivation, encryption and
//! decryption, containers and the unencrypted envelope.
//!
//! An encrypted message is `auth_key_id || msg_key || ciphertext`. The
//! ciphertext is AES-256-IGE over
//! `salt || session_id || msg_id || seq_no || length || body || padding`.
//! MTProto 2.0 derives `msg_key` with SHA-256 and adds 32 to 255 bytes of
//! padding; MTProto 1.0 (still used for the temporary-key binding message)
//! derives it with SHA-1 and pads only to a multiple of 16 bytes.

use vdsgram_crypto::{decrypt_ige, encrypt_ige, sha1, sha256_parts, Rng};
use vdsgram_tl::{TlReader, TlWriter};

use crate::dh::{auth_key_id, AUTH_KEY_LEN};
use crate::error::MtprotoError;
use crate::tl::{constructor_id, GZIP_PACKED, MSG_CONTAINER};

/// A 2048 bit auth key and its identifier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthKey {
    key: [u8; AUTH_KEY_LEN],
    id: i64,
}

impl AuthKey {
    pub fn new(key: [u8; AUTH_KEY_LEN]) -> Self {
        let id = auth_key_id(&key);
        AuthKey { key, id }
    }

    /// `SHA1(auth_key)[12..20]` as a little endian 64 bit integer.
    pub fn id(&self) -> i64 {
        self.id
    }

    pub fn key(&self) -> &[u8; AUTH_KEY_LEN] {
        &self.key
    }
}

/// Direction of a message.
///
/// The key derivation depends on the direction of the message relative to
/// the client, not on who computes it: both peers use the same offset for
/// the same message, `x = 0` for client to server and `x = 8` for server to
/// client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Sent by the client, received by the server.
    ClientToServer,
    /// Sent by the server, received by the client.
    ServerToClient,
}

impl Direction {
    fn x(self) -> usize {
        match self {
            Direction::ClientToServer => 0,
            Direction::ServerToClient => 8,
        }
    }
}

/// The plaintext of an encrypted message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlainMessage {
    pub salt: i64,
    pub session_id: i64,
    pub msg_id: i64,
    pub seqno: i32,
    pub body: Vec<u8>,
}

/// A message that is about to be encrypted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutgoingMessage {
    pub msg_id: i64,
    pub seqno: i32,
    pub body: Vec<u8>,
}

/// A message that was received, either alone or inside a container.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingMessage {
    pub msg_id: i64,
    pub seqno: i32,
    /// The TL object. When the message came from a container the slice may
    /// end with up to three padding bytes, which TL parsers ignore.
    pub body: Vec<u8>,
}

// ---------------------------------------------------------------------------
// Key derivation
// ---------------------------------------------------------------------------

/// `msg_key` of MTProto 2.0: `SHA256(auth_key[88 + x..120 + x] || plaintext)[8..24]`.
pub fn msg_key_v2(
    auth_key: &[u8; AUTH_KEY_LEN],
    plaintext: &[u8],
    direction: Direction,
) -> [u8; 16] {
    let x = direction.x();
    let digest = sha256_parts(&[&auth_key[88 + x..120 + x], plaintext]);
    let mut key = [0u8; 16];
    key.copy_from_slice(&digest[8..24]);
    key
}

/// AES key and IV of MTProto 2.0 for a given `msg_key`.
pub fn key_iv_v2(
    auth_key: &[u8; AUTH_KEY_LEN],
    msg_key: &[u8; 16],
    direction: Direction,
) -> ([u8; 32], [u8; 32]) {
    let x = direction.x();
    let a = sha256_parts(&[msg_key, &auth_key[x..x + 36]]);
    let b = sha256_parts(&[&auth_key[40 + x..76 + x], msg_key]);

    let mut key = [0u8; 32];
    key[..8].copy_from_slice(&a[..8]);
    key[8..24].copy_from_slice(&b[8..24]);
    key[24..].copy_from_slice(&a[24..32]);

    let mut iv = [0u8; 32];
    iv[..8].copy_from_slice(&b[..8]);
    iv[8..24].copy_from_slice(&a[8..24]);
    iv[24..].copy_from_slice(&b[24..32]);

    (key, iv)
}

/// `msg_key` of MTProto 1.0: `SHA1(plaintext without padding)[4..20]`.
pub fn msg_key_v1(plaintext: &[u8]) -> [u8; 16] {
    let digest = sha1(plaintext);
    let mut key = [0u8; 16];
    key.copy_from_slice(&digest[4..20]);
    key
}

/// AES key and IV of MTProto 1.0 for a given `msg_key`.
pub fn key_iv_v1(
    auth_key: &[u8; AUTH_KEY_LEN],
    msg_key: &[u8; 16],
    direction: Direction,
) -> ([u8; 32], [u8; 32]) {
    let x = direction.x();
    let a = sha1(&[msg_key.as_slice(), &auth_key[x..x + 32]].concat());
    let b = sha1(&[&auth_key[32 + x..48 + x], msg_key, &auth_key[48 + x..64 + x]].concat());
    let c = sha1(&[&auth_key[64 + x..96 + x], msg_key].concat());
    let d = sha1(&[msg_key.as_slice(), &auth_key[96 + x..128 + x]].concat());

    let mut key = [0u8; 32];
    key[..8].copy_from_slice(&a[..8]);
    key[8..20].copy_from_slice(&b[8..20]);
    key[20..].copy_from_slice(&c[4..16]);

    let mut iv = [0u8; 32];
    iv[..12].copy_from_slice(&a[8..20]);
    iv[12..20].copy_from_slice(&b[..8]);
    iv[20..24].copy_from_slice(&c[16..20]);
    iv[24..].copy_from_slice(&d[..8]);

    (key, iv)
}

// ---------------------------------------------------------------------------
// Encrypted messages
// ---------------------------------------------------------------------------

/// Builds the plaintext of a message and returns it with the chosen padding.
fn build_plaintext(
    salt: i64,
    session_id: i64,
    msg_id: i64,
    seqno: i32,
    body: &[u8],
    padding: usize,
    rng: &mut dyn Rng,
) -> Vec<u8> {
    let mut plain = Vec::with_capacity(32 + body.len() + padding);
    plain.extend_from_slice(&salt.to_le_bytes());
    plain.extend_from_slice(&session_id.to_le_bytes());
    plain.extend_from_slice(&msg_id.to_le_bytes());
    plain.extend_from_slice(&seqno.to_le_bytes());
    plain.extend_from_slice(&(body.len() as u32).to_le_bytes());
    plain.extend_from_slice(body);
    let start = plain.len();
    plain.resize(start + padding, 0);
    rng.fill_bytes(&mut plain[start..]);
    plain
}

fn assemble(auth_key: &AuthKey, msg_key: &[u8; 16], mut ciphertext: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::with_capacity(24 + ciphertext.len());
    out.extend_from_slice(&auth_key.id().to_le_bytes());
    out.extend_from_slice(msg_key);
    out.append(&mut ciphertext);
    out
}

fn split_envelope<'a>(
    auth_key: &AuthKey,
    data: &'a [u8],
) -> Result<([u8; 16], &'a [u8]), MtprotoError> {
    if data.len() < 24 + 32 {
        return Err(MtprotoError::DecryptionFailed("message is too short"));
    }
    if data[..8] != auth_key.id().to_le_bytes() {
        return Err(MtprotoError::DecryptionFailed("auth key id mismatch"));
    }
    if (data.len() - 24) % 16 != 0 {
        return Err(MtprotoError::DecryptionFailed("ciphertext is not a multiple of 16 bytes"));
    }
    let mut msg_key = [0u8; 16];
    msg_key.copy_from_slice(&data[8..24]);
    Ok((msg_key, &data[24..]))
}

fn parse_plain(plain: &[u8]) -> Result<PlainMessage, MtprotoError> {
    if plain.len() < 32 {
        return Err(MtprotoError::DecryptionFailed("plaintext is too short"));
    }
    let message_length = u32::from_le_bytes([plain[28], plain[29], plain[30], plain[31]]) as usize;
    if message_length > plain.len() - 32 {
        return Err(MtprotoError::DecryptionFailed("declared length exceeds the message"));
    }
    let mut salt = [0u8; 8];
    salt.copy_from_slice(&plain[..8]);
    let mut session_id = [0u8; 8];
    session_id.copy_from_slice(&plain[8..16]);
    let mut msg_id = [0u8; 8];
    msg_id.copy_from_slice(&plain[16..24]);
    let seqno = i32::from_le_bytes([plain[24], plain[25], plain[26], plain[27]]);
    Ok(PlainMessage {
        salt: i64::from_le_bytes(salt),
        session_id: i64::from_le_bytes(session_id),
        msg_id: i64::from_le_bytes(msg_id),
        seqno,
        body: plain[32..32 + message_length].to_vec(),
    })
}

/// Encrypts one message with MTProto 2.0.
///
/// The padding is 32 to 255 bytes: 0 to 15 bytes to reach a multiple of 16
/// and then two to fifteen extra blocks, so the length of the ciphertext does
/// not leak the length of the body.
pub fn encrypt_v2(
    auth_key: &AuthKey,
    direction: Direction,
    salt: i64,
    session_id: i64,
    msg_id: i64,
    seqno: i32,
    body: &[u8],
    rng: &mut dyn Rng,
) -> Vec<u8> {
    let base = 32 + body.len();
    let mut padding = (16 - base % 16) % 16;
    padding += (2 + (rng.next_u32() % 14)) as usize * 16;

    let mut plain = build_plaintext(salt, session_id, msg_id, seqno, body, padding, rng);
    let msg_key = msg_key_v2(auth_key.key(), &plain, direction);
    let (key, iv) = key_iv_v2(auth_key.key(), &msg_key, direction);
    encrypt_ige(&key, &iv, &mut plain);
    assemble(auth_key, &msg_key, plain)
}

/// Decrypts one MTProto 2.0 message and verifies its `msg_key` and padding.
pub fn decrypt_v2(
    auth_key: &AuthKey,
    direction: Direction,
    data: &[u8],
) -> Result<PlainMessage, MtprotoError> {
    let (msg_key, ciphertext) = split_envelope(auth_key, data)?;
    let mut plain = ciphertext.to_vec();
    let (key, iv) = key_iv_v2(auth_key.key(), &msg_key, direction);
    decrypt_ige(&key, &iv, &mut plain);

    let message = parse_plain(&plain)?;
    let padding = plain.len() - 32 - message.body.len();
    if !(12..=1024).contains(&padding) {
        return Err(MtprotoError::DecryptionFailed("invalid padding length"));
    }
    if msg_key_v2(auth_key.key(), &plain, direction) != msg_key {
        return Err(MtprotoError::DecryptionFailed("msg_key mismatch"));
    }
    Ok(message)
}

/// Encrypts one message with MTProto 1.0, the format of the temporary key
/// binding message. The first sixteen plaintext bytes are random; the
/// `msg_key` covers the header and the body but not the padding.
pub fn encrypt_v1(
    auth_key: &AuthKey,
    direction: Direction,
    msg_id: i64,
    seqno: i32,
    body: &[u8],
    rng: &mut dyn Rng,
) -> Vec<u8> {
    let base = 32 + body.len();
    let padding = (16 - base % 16) % 16;

    let mut random_prefix = [0u8; 16];
    rng.fill_bytes(&mut random_prefix);
    let mut plain = Vec::with_capacity(base + padding);
    plain.extend_from_slice(&random_prefix);
    plain.extend_from_slice(&msg_id.to_le_bytes());
    plain.extend_from_slice(&seqno.to_le_bytes());
    plain.extend_from_slice(&(body.len() as u32).to_le_bytes());
    plain.extend_from_slice(body);
    let start = plain.len();
    plain.resize(start + padding, 0);
    rng.fill_bytes(&mut plain[start..]);

    let msg_key = msg_key_v1(&plain[..base]);
    let (key, iv) = key_iv_v1(auth_key.key(), &msg_key, direction);
    encrypt_ige(&key, &iv, &mut plain);
    assemble(auth_key, &msg_key, plain)
}

/// Decrypts one MTProto 1.0 message.
pub fn decrypt_v1(
    auth_key: &AuthKey,
    direction: Direction,
    data: &[u8],
) -> Result<PlainMessage, MtprotoError> {
    let (msg_key, ciphertext) = split_envelope(auth_key, data)?;
    let mut plain = ciphertext.to_vec();
    let (key, iv) = key_iv_v1(auth_key.key(), &msg_key, direction);
    decrypt_ige(&key, &iv, &mut plain);

    let message = parse_plain(&plain)?;
    if msg_key_v1(&plain[..32 + message.body.len()]) != msg_key {
        return Err(MtprotoError::DecryptionFailed("msg_key mismatch"));
    }
    Ok(message)
}

/// Encrypts a message the client sends (MTProto 2.0).
pub fn encrypt_message_v2(
    auth_key: &AuthKey,
    salt: i64,
    session_id: i64,
    msg_id: i64,
    seqno: i32,
    body: &[u8],
    rng: &mut dyn Rng,
) -> Vec<u8> {
    encrypt_v2(
        auth_key,
        Direction::ClientToServer,
        salt,
        session_id,
        msg_id,
        seqno,
        body,
        rng,
    )
}

/// Decrypts a message the server sent (MTProto 2.0).
pub fn decrypt_message_v2(auth_key: &AuthKey, data: &[u8]) -> Result<PlainMessage, MtprotoError> {
    decrypt_v2(auth_key, Direction::ServerToClient, data)
}

/// Encrypts the temporary key binding message the client sends (MTProto 1.0).
pub fn encrypt_message_v1(
    auth_key: &AuthKey,
    msg_id: i64,
    seqno: i32,
    body: &[u8],
    rng: &mut dyn Rng,
) -> Vec<u8> {
    encrypt_v1(auth_key, Direction::ClientToServer, msg_id, seqno, body, rng)
}

/// Decrypts a binding message the server received (MTProto 1.0).
pub fn decrypt_message_v1(auth_key: &AuthKey, data: &[u8]) -> Result<PlainMessage, MtprotoError> {
    decrypt_v1(auth_key, Direction::ClientToServer, data)
}

// ---------------------------------------------------------------------------
// Unencrypted messages (key exchange)
// ---------------------------------------------------------------------------

/// Wraps a body into `auth_key_id = 0 || msg_id || length || body`.
pub fn encode_unencrypted(msg_id: i64, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(20 + body.len());
    out.extend_from_slice(&0i64.to_le_bytes());
    out.extend_from_slice(&msg_id.to_le_bytes());
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    out
}

/// Splits an unencrypted message into its id and body.
pub fn decode_unencrypted(data: &[u8]) -> Result<(i64, Vec<u8>), MtprotoError> {
    if data.len() < 20 {
        return Err(MtprotoError::InvalidMessage("unencrypted message is too short"));
    }
    if data[..8] != [0u8; 8] {
        return Err(MtprotoError::InvalidMessage("unencrypted message has a non-zero auth key id"));
    }
    let mut msg_id = [0u8; 8];
    msg_id.copy_from_slice(&data[8..16]);
    let length = u32::from_le_bytes([data[16], data[17], data[18], data[19]]) as usize;
    if 20 + length > data.len() {
        return Err(MtprotoError::InvalidMessage("unencrypted message is truncated"));
    }
    Ok((i64::from_le_bytes(msg_id), data[20..20 + length].to_vec()))
}

// ---------------------------------------------------------------------------
// Containers
// ---------------------------------------------------------------------------

/// Serializes `msg_container`: every inner message is padded to a multiple of
/// four bytes and `bytes` counts the padding.
pub fn encode_container(messages: &[OutgoingMessage]) -> Vec<u8> {
    let mut w = TlWriter::new();
    w.write_u32(MSG_CONTAINER);
    w.write_vector_header(messages.len());
    for m in messages {
        let padding = (4 - m.body.len() % 4) % 4;
        w.write_i64(m.msg_id);
        w.write_i32(m.seqno);
        w.write_i32((m.body.len() + padding) as i32);
        w.write_raw(&m.body);
        w.write_raw(&[0u8; 3][..padding]);
    }
    w.into_bytes()
}

/// Parses `msg_container` into its inner messages.
pub fn parse_container(body: &[u8]) -> Result<Vec<IncomingMessage>, MtprotoError> {
    let mut r = TlReader::new(body);
    let id = r.read_constructor_id()?;
    if id != MSG_CONTAINER {
        return Err(MtprotoError::InvalidMessage("not a message container"));
    }
    let vector_id = r.read_constructor_id()?;
    if vector_id != vdsgram_tl::VECTOR_ID {
        return Err(MtprotoError::InvalidMessage("container messages are not a vector"));
    }
    let count = r.read_i32()?;
    if !(0..=1024).contains(&count) {
        return Err(MtprotoError::InvalidMessage("invalid container length"));
    }
    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let msg_id = r.read_i64()?;
        let seqno = r.read_i32()?;
        let bytes = r.read_i32()?;
        if bytes < 0 {
            return Err(MtprotoError::InvalidMessage("negative inner message length"));
        }
        let data = r.read_exact(bytes as usize)?;
        out.push(IncomingMessage { msg_id, seqno, body: data.to_vec() });
    }
    Ok(out)
}

/// Unpacks a `gzip_packed` body; every other body is returned unchanged.
pub fn unwrap_gzip(body: Vec<u8>) -> Result<Vec<u8>, MtprotoError> {
    if constructor_id(&body) != Some(GZIP_PACKED) {
        return Ok(body);
    }
    let mut r = TlReader::new(&body);
    r.read_constructor_id()?;
    let packed = r.read_bytes()?;
    Ok(vdsgram_tl::gzip::gunzip(&packed)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vdsgram_crypto::ChaChaRng;

    const AUTH_KEY_HEX: &str = "030a11181f262d343b424950575e656c737a81888f969da4abb2b9c0c7ced5dce3eaf1f8ff060d141b222930373e454c535a61686f767d848b9299a0a7aeb5bcc3cad1d8dfe6edf4fb020910171e252c333a41484f565d646b727980878e959ca3aab1b8bfc6cdd4dbe2e9f0f7fe050c131a21282f363d444b525960676e757c838a91989fa6adb4bbc2c9d0d7dee5ecf3fa01080f161d242b323940474e555c636a71787f868d949ba2a9b0b7bec5ccd3dae1e8eff6fd040b121920272e353c434a51585f666d747b828990979ea5acb3bac1c8cfd6dde4ebf2f900070e151c232a31383f464d545b626970777e858c939aa1a8afb6bdc4cbd2d9e0e7eef5fc";
    const PLAIN_HEX: &str = "0807060504030201e8e8e9eaebecedee040000000f2143650300000014000000aabbccdd30313233343536373839616263646566000000000000000000000000";

    fn unhex<const N: usize>(s: &str) -> [u8; N] {
        let mut out = [0u8; N];
        for i in 0..N {
            out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap();
        }
        out
    }

    fn unhex_vec(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    fn auth_key() -> AuthKey {
        AuthKey::new(unhex(AUTH_KEY_HEX))
    }

    fn envelope(key: &AuthKey, msg_key: &[u8; 16], ciphertext: &[u8]) -> Vec<u8> {
        let mut message = Vec::new();
        message.extend_from_slice(&key.id().to_le_bytes());
        message.extend_from_slice(msg_key);
        message.extend_from_slice(ciphertext);
        message
    }

    fn assert_reference_fields(plain: &PlainMessage) {
        assert_eq!(plain.salt, 0x0102_0304_0506_0708);
        assert_eq!(plain.session_id, -0x1112_1314_1516_1718);
        assert_eq!(plain.msg_id, 0x6543_210f_0000_0004);
        assert_eq!(plain.seqno, 3);
        assert_eq!(plain.body, unhex_vec("aabbccdd30313233343536373839616263646566"));
    }

    #[test]
    fn auth_key_id_matches_reference_vector() {
        assert_eq!(auth_key().id(), 3_587_517_436_832_175_774i64);
    }

    #[test]
    fn mtproto2_vectors() {
        let key = auth_key();
        let plain = unhex_vec(PLAIN_HEX);

        // Client to server (x = 0).
        let msg_key = msg_key_v2(key.key(), &plain, Direction::ClientToServer);
        assert_eq!(msg_key, unhex::<16>("8536a1bb2b1e944727d158ed5e33fd7f"));
        let (aes_key, iv) = key_iv_v2(key.key(), &msg_key, Direction::ClientToServer);
        assert_eq!(aes_key, unhex::<32>("55a59216802b049b588f59482d795de5cb9a44cc2d4d64f9de53d78b5d39931d"));
        assert_eq!(iv, unhex::<32>("b04e5ec21ea161bfa7fecfe34733212dc0f818a9620ee24a93e4ae54ad5d2843"));
        let mut ciphertext = plain.clone();
        encrypt_ige(&aes_key, &iv, &mut ciphertext);
        assert_eq!(
            ciphertext,
            unhex_vec("c981b0cf0629f9548e80ae041965b004c064ef8c91dc9d68c33613e75eb1189a9d09fbc55ee7e6f0ef4b21183bb97a50480625466ff71ddc62f19f1506d38dc3")
        );
        let message = envelope(&key, &msg_key, &ciphertext);
        assert_reference_fields(&decrypt_v2(&key, Direction::ClientToServer, &message).unwrap());
        // The server side of the same message.
        assert!(decrypt_v2(&key, Direction::ServerToClient, &message).is_err());

        // Server to client (x = 8).
        let msg_key_in = msg_key_v2(key.key(), &plain, Direction::ServerToClient);
        assert_eq!(msg_key_in, unhex::<16>("42f2e3fee10d629d1eb8b71644905b17"));
        let (aes_key_in, iv_in) = key_iv_v2(key.key(), &msg_key_in, Direction::ServerToClient);
        assert_eq!(aes_key_in, unhex::<32>("37983035ed48423e3fafc1b1cb95eb2c5d7c4522de7fd87cdfbad1c068f14737"));
        assert_eq!(iv_in, unhex::<32>("c9534ae26c7003885aff8419f25320672400383984940b6baa1f861adbe8f0dd"));
        let mut ciphertext_in = plain.clone();
        encrypt_ige(&aes_key_in, &iv_in, &mut ciphertext_in);
        assert_eq!(
            ciphertext_in,
            unhex_vec("8b64f65b90127da4796287ab9e94f3d218101a9a2fb0ccdce20689a00929cc8388a1027e5952e36684a1bbe1b5a42b0415245b32d990419c68d15563b448b6ce")
        );
        let message_in = envelope(&key, &msg_key_in, &ciphertext_in);
        assert_reference_fields(&decrypt_message_v2(&key, &message_in).unwrap());
        assert!(decrypt_v2(&key, Direction::ClientToServer, &message_in).is_err());

        assert_ne!(msg_key, msg_key_in);
    }

    #[test]
    fn mtproto1_vectors() {
        let key = auth_key();
        let plain = unhex_vec(PLAIN_HEX);
        let msg_key = msg_key_v1(&plain[..52]);
        assert_eq!(msg_key, unhex::<16>("c5e03be54b95a9512fa8874eeb4f0ce5"));
        let (aes_key, iv) = key_iv_v1(key.key(), &msg_key, Direction::ClientToServer);
        assert_eq!(aes_key, unhex::<32>("d3b8cc96debfef4a60d1d260f6c99e2e0e3685761b61d565fb45bf9b3552d7f2"));
        assert_eq!(iv, unhex::<32>("6eab797dc9f1a2ec9c153e1ce90382d3867bfaf25c6d45417dd482e566f37e1d"));

        // Server to client (x = 8): the same plaintext and msg_key, the
        // other direction.
        let (aes_key_in, iv_in) = key_iv_v1(key.key(), &msg_key, Direction::ServerToClient);
        assert_ne!(aes_key_in, aes_key);
        assert_ne!(iv_in, iv);
        assert_eq!(aes_key_in, unhex::<32>("bac07168cacaf161b6c8b32bb615b725c2186ccc682bc41afb13219e6f2c05ac"));
        assert_eq!(iv_in, unhex::<32>("630623b51d1b5bc0b47fff51ba6e42636ab9afcfb018a045888163f1dc3bdd60"));
        let mut ciphertext_in = plain.clone();
        encrypt_ige(&aes_key_in, &iv_in, &mut ciphertext_in);
        assert_eq!(
            ciphertext_in,
            unhex_vec("6f7247036a871cdebe582689e9cb839055baf81c868286b472490f9dc67b1757cb903d21f94a7fdb8571f56dbc78227f4749d4693c04312cc483e3696d02573c")
        );
        let message_in = envelope(&key, &msg_key, &ciphertext_in);
        assert_reference_fields(&decrypt_v1(&key, Direction::ServerToClient, &message_in).unwrap());
        assert!(decrypt_message_v1(&key, &message_in).is_err());
    }

    #[test]
    fn v2_round_trip_and_padding_bounds() {
        let key = auth_key();
        let mut rng = ChaChaRng::from_seed([5; 32]);
        for len in [0usize, 1, 4, 15, 16, 17, 100, 1000] {
            let body: Vec<u8> = (0..len).map(|i| (i * 13) as u8).collect();

            // Client to server.
            let encrypted =
                encrypt_message_v2(&key, -7, 42, 0x6543_210f_0000_0004, 5, &body, &mut rng);
            assert_eq!(encrypted.len() % 16, 8); // 8 byte id + 16 byte msg_key
            let padding = encrypted.len() - 24 - 32 - len;
            assert!((32..=255).contains(&padding), "padding {} for body {}", padding, len);
            let plain = decrypt_v2(&key, Direction::ClientToServer, &encrypted).unwrap();
            assert_eq!(plain.salt, -7);
            assert_eq!(plain.session_id, 42);
            assert_eq!(plain.msg_id, 0x6543_210f_0000_0004);
            assert_eq!(plain.seqno, 5);
            assert_eq!(plain.body, body);

            // Server to client.
            let encrypted = encrypt_v2(
                &key,
                Direction::ServerToClient,
                -7,
                42,
                0x6543_210f_0000_0004,
                5,
                &body,
                &mut rng,
            );
            let plain = decrypt_message_v2(&key, &encrypted).unwrap();
            assert_eq!(plain.salt, -7);
            assert_eq!(plain.session_id, 42);
            assert_eq!(plain.msg_id, 0x6543_210f_0000_0004);
            assert_eq!(plain.seqno, 5);
            assert_eq!(plain.body, body);
        }
    }

    #[test]
    fn v2_rejects_tampered_messages() {
        let key = auth_key();
        let mut rng = ChaChaRng::from_seed([6; 32]);
        let encrypted = encrypt_message_v2(&key, 1, 2, 4, 1, b"hello", &mut rng);
        let decrypt =
            |data: &[u8]| decrypt_v2(&key, Direction::ClientToServer, data).is_err();

        let mut wrong_key_id = encrypted.clone();
        wrong_key_id[0] ^= 1;
        assert!(decrypt(&wrong_key_id));

        let mut flipped_ciphertext = encrypted.clone();
        let last = flipped_ciphertext.len() - 1;
        flipped_ciphertext[last] ^= 0x80;
        assert!(decrypt(&flipped_ciphertext));

        let mut flipped_msg_key = encrypted.clone();
        flipped_msg_key[8] ^= 0x01;
        assert!(decrypt(&flipped_msg_key));

        assert!(decrypt(&encrypted[..encrypted.len() - 16]));
        assert!(decrypt(&encrypted[..55]));
        assert!(decrypt(&[]));

        let other = AuthKey::new([9u8; AUTH_KEY_LEN]);
        assert!(decrypt_v2(&other, Direction::ClientToServer, &encrypted).is_err());
    }

    #[test]
    fn v1_round_trip() {
        let key = auth_key();
        let mut rng = ChaChaRng::from_seed([7; 32]);
        for len in [0usize, 4, 19, 64] {
            let body: Vec<u8> = (0..len).map(|i| (i * 3 + 1) as u8).collect();

            // Client to server: what the binding message uses.
            let encrypted = encrypt_message_v1(&key, 0x6543_210f_0000_0008, 0, &body, &mut rng);
            let plain = decrypt_message_v1(&key, &encrypted).unwrap();
            assert_eq!(plain.msg_id, 0x6543_210f_0000_0008);
            assert_eq!(plain.seqno, 0);
            assert_eq!(plain.body, body);
            assert!(decrypt_v1(&key, Direction::ServerToClient, &encrypted).is_err());

            // Server to client.
            let encrypted =
                encrypt_v1(&key, Direction::ServerToClient, 0x6543_210f_0000_000c, 2, &body, &mut rng);
            let plain = decrypt_v1(&key, Direction::ServerToClient, &encrypted).unwrap();
            assert_eq!(plain.msg_id, 0x6543_210f_0000_000c);
            assert_eq!(plain.seqno, 2);
            assert_eq!(plain.body, body);
        }
        let encrypted = encrypt_message_v1(&key, 8, 0, b"x", &mut rng);
        let mut tampered = encrypted.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(decrypt_message_v1(&key, &tampered).is_err());
    }

    #[test]
    fn unencrypted_envelope() {
        let encoded = encode_unencrypted(0x6543_210f_0000_000c, b"body");
        assert_eq!(encoded.len(), 24);
        assert_eq!(&encoded[..8], &[0u8; 8]);
        assert_eq!(&encoded[8..16], &0x6543_210f_0000_000cu64.to_le_bytes());
        assert_eq!(&encoded[16..20], &4u32.to_le_bytes());
        let (msg_id, body) = decode_unencrypted(&encoded).unwrap();
        assert_eq!(msg_id, 0x6543_210f_0000_000c);
        assert_eq!(body, b"body");

        // Trailing bytes after the declared length are ignored.
        let mut longer = encoded.clone();
        longer.extend_from_slice(b"junk");
        assert_eq!(decode_unencrypted(&longer).unwrap().1, b"body");

        assert!(decode_unencrypted(&encoded[..19]).is_err());
        assert!(decode_unencrypted(&encoded[..23]).is_err());
        let mut nonzero = encoded.clone();
        nonzero[7] = 1;
        assert!(decode_unencrypted(&nonzero).is_err());
    }

    #[test]
    fn container_round_trip() {
        let messages = vec![
            OutgoingMessage { msg_id: 4, seqno: 1, body: vec![1, 2, 3, 4] },
            OutgoingMessage { msg_id: 8, seqno: 3, body: vec![5; 5] },
            OutgoingMessage { msg_id: 12, seqno: 4, body: vec![6; 6] },
        ];
        let encoded = encode_container(&messages);
        assert_eq!(encoded[..4], MSG_CONTAINER.to_le_bytes());
        assert_eq!(encoded[4..8], vdsgram_tl::VECTOR_ID.to_le_bytes());
        assert_eq!(encoded[8..12], 3u32.to_le_bytes());
        // 4 + 4 + 4 (container id, vector id, count) + (16 + 4) + (16 + 8) + (16 + 8)
        assert_eq!(encoded.len(), 4 + 4 + 4 + 20 + 24 + 24);

        let parsed = parse_container(&encoded).unwrap();
        assert_eq!(parsed.len(), 3);
        for (got, want) in parsed.iter().zip(&messages) {
            assert_eq!(got.msg_id, want.msg_id);
            assert_eq!(got.seqno, want.seqno);
            assert!(got.body.starts_with(&want.body));
            assert!(got.body.len() - want.body.len() < 4);
            assert!(got.body[want.body.len()..].iter().all(|&b| b == 0));
        }
    }

    #[test]
    fn container_rejects_garbage() {
        assert!(parse_container(&[]).is_err());
        assert!(parse_container(&MSG_CONTAINER.to_le_bytes()).is_err());
        assert!(parse_container(&[1, 2, 3, 4, 5, 6, 7, 8]).is_err());
        let mut encoded = encode_container(&[OutgoingMessage { msg_id: 4, seqno: 1, body: vec![1] }]);
        encoded.truncate(encoded.len() - 2);
        assert!(parse_container(&encoded).is_err());
    }

    #[test]
    fn gzip_bodies_are_unpacked() {
        let packed = unhex_vec("a1cf7230241f8b08000000000002ff3b5a5c6ed2519e16ea62ac24f8ef3f040000055d49eb14000000000000");
        let unpacked = unwrap_gzip(packed).unwrap();
        assert_eq!(unpacked, unhex_vec("c57377348877665544332211feffffffffffffff"));
        // Everything else passes through.
        assert_eq!(unwrap_gzip(vec![1, 2, 3]).unwrap(), vec![1, 2, 3]);
        // A broken gzip stream is an error, not a panic.
        assert!(unwrap_gzip(unhex_vec("a1cf723004deadbeef")).is_err());
    }
}
