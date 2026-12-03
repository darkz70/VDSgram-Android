//! Hand written TL types of the MTProto protocol.
//!
//! These are the types of `mtproto_api.tl` plus the few service messages that
//! only exist in the session layer (`msg_container`, `rpc_result`,
//! `gzip_packed`). The Telegram API itself is generated into `vdsgram-api`;
//! the MTProto types are written by hand because they use `int128` and carry
//! raw object payloads that have no schema driven representation.

use vdsgram_tl::{Encodable, Request, TlError, TlObject, TlReader, TlWriter};

// ---------------------------------------------------------------------------
// Constructor ids (explicit ids from the scheme, never recomputed).
// ---------------------------------------------------------------------------

pub const REQ_PQ_MULTI: u32 = 0xbe7e_8ef1;
pub const RES_PQ: u32 = 0x0516_2463;
pub const P_Q_INNER_DATA_DC: u32 = 0xa9f5_5f95;
pub const P_Q_INNER_DATA_TEMP_DC: u32 = 0x56fd_df88;
pub const REQ_DH_PARAMS: u32 = 0xd712_e4be;
pub const SERVER_DH_PARAMS_OK: u32 = 0xd0e8_075c;
pub const SERVER_DH_PARAMS_FAIL: u32 = 0x79cb_045d;
pub const SERVER_DH_INNER_DATA: u32 = 0xb589_0dba;
pub const CLIENT_DH_INNER_DATA: u32 = 0x6643_b654;
pub const SET_CLIENT_DH_PARAMS: u32 = 0xf504_5f1f;
pub const DH_GEN_OK: u32 = 0x3bcb_f734;
pub const DH_GEN_RETRY: u32 = 0x46dc_1fb9;
pub const DH_GEN_FAIL: u32 = 0xa69d_ae02;
pub const BIND_AUTH_KEY_INNER: u32 = 0x75a3_f765;

pub const RPC_RESULT: u32 = 0xf35c_6d01;
pub const RPC_ERROR: u32 = 0x2144_ca19;
pub const RPC_ANSWER_UNKNOWN: u32 = 0x5e2a_d36e;
pub const RPC_ANSWER_DROPPED_RUNNING: u32 = 0xcd78_e586;
pub const RPC_ANSWER_DROPPED: u32 = 0xa43a_d8b7;
pub const FUTURE_SALT: u32 = 0x0949_d9dc;
pub const FUTURE_SALTS: u32 = 0xae50_0895;
pub const PONG: u32 = 0x3477_73c5;
pub const NEW_SESSION_CREATED: u32 = 0x9ec2_0908;
pub const GZIP_PACKED: u32 = 0x3072_cfa1;
pub const MSG_CONTAINER: u32 = 0x73f1_f8dc;
pub const MSGS_ACK: u32 = 0x62d6_b459;
pub const BAD_MSG_NOTIFICATION: u32 = 0xa7ef_f811;
pub const BAD_SERVER_SALT: u32 = 0xedab_447b;
pub const MSG_RESEND_REQ: u32 = 0x7d86_1a08;
pub const MSGS_STATE_REQ: u32 = 0xda69_fb52;
pub const MSGS_STATE_INFO: u32 = 0x04de_b57d;
pub const MSGS_ALL_INFO: u32 = 0x8cc0_d131;
pub const MSG_DETAILED_INFO: u32 = 0x276d_3ec6;
pub const MSG_NEW_DETAILED_INFO: u32 = 0x809d_b6df;
pub const DESTROY_AUTH_KEY_OK: u32 = 0xf660_e1d4;

pub const PING_DELAY_DISCONNECT: u32 = 0xf342_7b8c;
pub const GET_FUTURE_SALTS: u32 = 0xb921_bd04;
pub const HTTP_WAIT: u32 = 0x9299_359f;
pub const RPC_DROP_ANSWER: u32 = 0x58e4_a740;
pub const DESTROY_AUTH_KEY: u32 = 0xd143_5160;

// ---------------------------------------------------------------------------
// Small helpers that keep the struct definitions below readable.
// ---------------------------------------------------------------------------

macro_rules! tl_write {
    (int, $w:ident, $v:expr) => {
        $w.write_i32($v)
    };
    (long, $w:ident, $v:expr) => {
        $w.write_i64($v)
    };
    (int128, $w:ident, $v:expr) => {
        $w.write_i128(&$v)
    };
    (int256, $w:ident, $v:expr) => {
        $w.write_i256(&$v)
    };
    (bytes, $w:ident, $v:expr) => {
        $w.write_bytes(&$v)
    };
    (string, $w:ident, $v:expr) => {
        $w.write_string(&$v)
    };
    (raw, $w:ident, $v:expr) => {
        $w.write_raw(&$v)
    };
    (vec_long, $w:ident, $v:expr) => {
        $w.write_vector(&$v)
    };
    (vec_salt, $w:ident, $v:expr) => {
        $w.write_vector(&$v)
    };
}

macro_rules! tl_read {
    (int, $r:ident) => {
        $r.read_i32()?
    };
    (long, $r:ident) => {
        $r.read_i64()?
    };
    (int128, $r:ident) => {
        $r.read_i128()?
    };
    (int256, $r:ident) => {
        $r.read_i256()?
    };
    (bytes, $r:ident) => {
        $r.read_bytes()?
    };
    (string, $r:ident) => {
        $r.read_string()?
    };
    (raw, $r:ident) => {{
        let rest = $r.peek_rest().to_vec();
        $r.skip(rest.len())?;
        rest
    }};
    (vec_long, $r:ident) => {
        $r.read_vector::<i64>()?
    };
    (vec_salt, $r:ident) => {
        $r.read_vector::<FutureSalt>()?
    };
}

/// Defines a TL object: a plain struct, its `Encodable`/`TlObject` impls and
/// the constructor id constant.
macro_rules! tl_struct {
    ($name:ident = $id:expr, { $( $field:ident : $ty:ty => $kind:ident ),* $(,)? }) => {
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $name {
            $( pub $field: $ty, )*
        }

        impl $name {
            /// Constructor id of this type.
            pub const ID: u32 = $id;

            fn serialize_body(&self, _w: &mut TlWriter) {
                $( tl_write!($kind, _w, self.$field); )*
            }

            fn deserialize_body(_r: &mut TlReader) -> Result<Self, TlError> {
                Ok($name {
                    $( $field: tl_read!($kind, _r), )*
                })
            }
        }

        impl Encodable for $name {
            fn constructor_id(&self) -> u32 {
                $id
            }

            fn serialize(&self, w: &mut TlWriter) {
                w.write_u32($id);
                self.serialize_body(w);
            }
        }

        impl TlObject for $name {
            fn deserialize(r: &mut TlReader) -> Result<Self, TlError> {
                let id = r.read_constructor_id()?;
                if id != $id {
                    return Err(TlError::UnexpectedConstructor { expected: $id, found: id });
                }
                Self::deserialize_body(r)
            }
        }
    };
}

// ---------------------------------------------------------------------------
// Key exchange
// ---------------------------------------------------------------------------

tl_struct!(ReqPqMulti = REQ_PQ_MULTI, {
    nonce: [u8; 16] => int128,
});

tl_struct!(ResPq = RES_PQ, {
    nonce: [u8; 16] => int128,
    server_nonce: [u8; 16] => int128,
    pq: Vec<u8> => bytes,
    fingerprints: Vec<i64> => vec_long,
});

tl_struct!(PQInnerDataDc = P_Q_INNER_DATA_DC, {
    pq: Vec<u8> => bytes,
    p: Vec<u8> => bytes,
    q: Vec<u8> => bytes,
    nonce: [u8; 16] => int128,
    server_nonce: [u8; 16] => int128,
    new_nonce: [u8; 32] => int256,
    dc: i32 => int,
});

tl_struct!(PQInnerDataTempDc = P_Q_INNER_DATA_TEMP_DC, {
    pq: Vec<u8> => bytes,
    p: Vec<u8> => bytes,
    q: Vec<u8> => bytes,
    nonce: [u8; 16] => int128,
    server_nonce: [u8; 16] => int128,
    new_nonce: [u8; 32] => int256,
    dc: i32 => int,
    expires_in: i32 => int,
});

tl_struct!(ReqDhParams = REQ_DH_PARAMS, {
    nonce: [u8; 16] => int128,
    server_nonce: [u8; 16] => int128,
    p: Vec<u8> => bytes,
    q: Vec<u8> => bytes,
    public_key_fingerprint: i64 => long,
    encrypted_data: Vec<u8> => bytes,
});

tl_struct!(ServerDhParamsOk = SERVER_DH_PARAMS_OK, {
    nonce: [u8; 16] => int128,
    server_nonce: [u8; 16] => int128,
    encrypted_answer: Vec<u8> => bytes,
});

tl_struct!(ServerDhParamsFail = SERVER_DH_PARAMS_FAIL, {
    nonce: [u8; 16] => int128,
    server_nonce: [u8; 16] => int128,
    new_nonce_hash: [u8; 16] => int128,
});

tl_struct!(ServerDhInnerData = SERVER_DH_INNER_DATA, {
    nonce: [u8; 16] => int128,
    server_nonce: [u8; 16] => int128,
    g: i32 => int,
    dh_prime: Vec<u8> => bytes,
    g_a: Vec<u8> => bytes,
    server_time: i32 => int,
});

tl_struct!(ClientDhInnerData = CLIENT_DH_INNER_DATA, {
    nonce: [u8; 16] => int128,
    server_nonce: [u8; 16] => int128,
    retry_id: i64 => long,
    g_b: Vec<u8> => bytes,
});

tl_struct!(SetClientDhParams = SET_CLIENT_DH_PARAMS, {
    nonce: [u8; 16] => int128,
    server_nonce: [u8; 16] => int128,
    encrypted_data: Vec<u8> => bytes,
});

tl_struct!(DhGenOk = DH_GEN_OK, {
    nonce: [u8; 16] => int128,
    server_nonce: [u8; 16] => int128,
    new_nonce_hash1: [u8; 16] => int128,
});

tl_struct!(DhGenRetry = DH_GEN_RETRY, {
    nonce: [u8; 16] => int128,
    server_nonce: [u8; 16] => int128,
    new_nonce_hash2: [u8; 16] => int128,
});

tl_struct!(DhGenFail = DH_GEN_FAIL, {
    nonce: [u8; 16] => int128,
    server_nonce: [u8; 16] => int128,
    new_nonce_hash3: [u8; 16] => int128,
});

tl_struct!(BindAuthKeyInner = BIND_AUTH_KEY_INNER, {
    nonce: i64 => long,
    temp_auth_key_id: i64 => long,
    perm_auth_key_id: i64 => long,
    temp_session_id: i64 => long,
    expires_at: i32 => int,
});

/// `server_DH_params`
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerDhParams {
    Ok(ServerDhParamsOk),
    Fail(ServerDhParamsFail),
}

impl Encodable for ServerDhParams {
    fn constructor_id(&self) -> u32 {
        match self {
            ServerDhParams::Ok(x) => x.constructor_id(),
            ServerDhParams::Fail(x) => x.constructor_id(),
        }
    }

    fn serialize(&self, w: &mut TlWriter) {
        match self {
            ServerDhParams::Ok(x) => x.serialize(w),
            ServerDhParams::Fail(x) => x.serialize(w),
        }
    }
}

impl TlObject for ServerDhParams {
    fn deserialize(r: &mut TlReader) -> Result<Self, TlError> {
        let id = r.read_constructor_id()?;
        match id {
            SERVER_DH_PARAMS_OK => Ok(ServerDhParams::Ok(ServerDhParamsOk::deserialize_body(r)?)),
            SERVER_DH_PARAMS_FAIL => {
                Ok(ServerDhParams::Fail(ServerDhParamsFail::deserialize_body(r)?))
            }
            other => Err(TlError::UnknownConstructor(other)),
        }
    }
}

/// `set_client_DH_params_answer`
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SetClientDhParamsAnswer {
    Ok(DhGenOk),
    Retry(DhGenRetry),
    Fail(DhGenFail),
}

impl Encodable for SetClientDhParamsAnswer {
    fn constructor_id(&self) -> u32 {
        match self {
            SetClientDhParamsAnswer::Ok(x) => x.constructor_id(),
            SetClientDhParamsAnswer::Retry(x) => x.constructor_id(),
            SetClientDhParamsAnswer::Fail(x) => x.constructor_id(),
        }
    }

    fn serialize(&self, w: &mut TlWriter) {
        match self {
            SetClientDhParamsAnswer::Ok(x) => x.serialize(w),
            SetClientDhParamsAnswer::Retry(x) => x.serialize(w),
            SetClientDhParamsAnswer::Fail(x) => x.serialize(w),
        }
    }
}

impl TlObject for SetClientDhParamsAnswer {
    fn deserialize(r: &mut TlReader) -> Result<Self, TlError> {
        let id = r.read_constructor_id()?;
        match id {
            DH_GEN_OK => Ok(SetClientDhParamsAnswer::Ok(DhGenOk::deserialize_body(r)?)),
            DH_GEN_RETRY => Ok(SetClientDhParamsAnswer::Retry(DhGenRetry::deserialize_body(r)?)),
            DH_GEN_FAIL => Ok(SetClientDhParamsAnswer::Fail(DhGenFail::deserialize_body(r)?)),
            other => Err(TlError::UnknownConstructor(other)),
        }
    }
}

// ---------------------------------------------------------------------------
// Session layer
// ---------------------------------------------------------------------------

// rpc_result req_msg_id:long result:Object = RpcResult;
// The result is kept as raw bytes: it is a Telegram API object that only the
// caller knows how to parse.
tl_struct!(RpcResult = RPC_RESULT, {
    req_msg_id: i64 => long,
    result: Vec<u8> => raw,
});

tl_struct!(RpcError = RPC_ERROR, {
    error_code: i32 => int,
    error_message: String => string,
});

tl_struct!(MsgsAck = MSGS_ACK, {
    msg_ids: Vec<i64> => vec_long,
});

tl_struct!(FutureSalt = FUTURE_SALT, {
    valid_since: i32 => int,
    valid_until: i32 => int,
    salt: i64 => long,
});

tl_struct!(FutureSalts = FUTURE_SALTS, {
    req_msg_id: i64 => long,
    now: i32 => int,
    salts: Vec<FutureSalt> => vec_salt,
});

tl_struct!(Pong = PONG, {
    msg_id: i64 => long,
    ping_id: i64 => long,
});

tl_struct!(NewSessionCreated = NEW_SESSION_CREATED, {
    first_msg_id: i64 => long,
    unique_id: i64 => long,
    server_salt: i64 => long,
});

tl_struct!(BadMsgNotification = BAD_MSG_NOTIFICATION, {
    bad_msg_id: i64 => long,
    bad_msg_seqno: i32 => int,
    error_code: i32 => int,
});

tl_struct!(BadServerSalt = BAD_SERVER_SALT, {
    bad_msg_id: i64 => long,
    bad_msg_seqno: i32 => int,
    error_code: i32 => int,
    new_server_salt: i64 => long,
});

tl_struct!(MsgDetailedInfo = MSG_DETAILED_INFO, {
    msg_id: i64 => long,
    answer_msg_id: i64 => long,
    bytes: i32 => int,
    status: i32 => int,
});

tl_struct!(MsgNewDetailedInfo = MSG_NEW_DETAILED_INFO, {
    answer_msg_id: i64 => long,
    bytes: i32 => int,
    status: i32 => int,
});

tl_struct!(MsgsStateInfo = MSGS_STATE_INFO, {
    req_msg_id: i64 => long,
    info: String => string,
});

tl_struct!(MsgsAllInfo = MSGS_ALL_INFO, {
    msg_ids: Vec<i64> => vec_long,
    info: String => string,
});

tl_struct!(MsgResendReq = MSG_RESEND_REQ, {
    msg_ids: Vec<i64> => vec_long,
});

tl_struct!(MsgsStateReq = MSGS_STATE_REQ, {
    msg_ids: Vec<i64> => vec_long,
});

tl_struct!(PingDelayDisconnect = PING_DELAY_DISCONNECT, {
    ping_id: i64 => long,
    disconnect_delay: i32 => int,
});

tl_struct!(GetFutureSalts = GET_FUTURE_SALTS, {
    num: i32 => int,
});

tl_struct!(HttpWait = HTTP_WAIT, {
    max_delay: i32 => int,
    wait_after: i32 => int,
    max_wait: i32 => int,
});

tl_struct!(RpcDropAnswer = RPC_DROP_ANSWER, {
    req_msg_id: i64 => long,
});

tl_struct!(DestroyAuthKey = DESTROY_AUTH_KEY, {});

impl Request for ReqPqMulti {
    type Result = ResPq;
}

impl Request for ReqDhParams {
    type Result = ServerDhParams;
}

impl Request for SetClientDhParams {
    type Result = SetClientDhParamsAnswer;
}

impl Request for PingDelayDisconnect {
    type Result = Pong;
}

impl Request for GetFutureSalts {
    type Result = FutureSalts;
}

/// Returns the constructor id stored in the first four bytes of `data`.
pub fn constructor_id(data: &[u8]) -> Option<u32> {
    if data.len() < 4 {
        return None;
    }
    let mut id = [0u8; 4];
    id.copy_from_slice(&data[..4]);
    Some(u32::from_le_bytes(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vdsgram_tl::to_bytes;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
            .collect()
    }

    fn round_trip<T: TlObject + PartialEq + std::fmt::Debug>(value: &T) {
        let bytes = to_bytes(value);
        let mut r = TlReader::new(&bytes);
        let parsed = T::deserialize(&mut r).unwrap();
        assert_eq!(&parsed, value);
        assert!(r.is_empty(), "trailing bytes after {}", std::any::type_name::<T>());
    }

    #[test]
    fn golden_req_pq_multi() {
        let mut nonce = [0u8; 16];
        for (i, b) in nonce.iter_mut().enumerate() {
            *b = i as u8;
        }
        let bytes = to_bytes(&ReqPqMulti { nonce });
        let mut expected = unhex("f18e7ebe");
        expected.extend_from_slice(&nonce);
        assert_eq!(bytes, expected);
    }

    #[test]
    fn golden_msgs_ack() {
        let bytes = to_bytes(&MsgsAck { msg_ids: vec![1, -2] });
        assert_eq!(
            bytes,
            unhex("59b4d66215c4b51c020000000100000000000000feffffffffffffff")
        );
    }

    #[test]
    fn golden_pong() {
        let pong = Pong { msg_id: 0x1122_3344_5566_7788, ping_id: -2 };
        let bytes = to_bytes(&pong);
        assert_eq!(
            bytes,
            unhex("c57377348877665544332211feffffffffffffff")
        );
        round_trip(&pong);
    }

    #[test]
    fn round_trips() {
        round_trip(&ResPq {
            nonce: [1; 16],
            server_nonce: [2; 16],
            pq: vec![0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08],
            fingerprints: vec![-1, 2, 3],
        });
        round_trip(&PQInnerDataDc {
            pq: vec![1, 2, 3, 4, 5, 6, 7, 8],
            p: vec![9, 9, 9, 9],
            q: vec![8, 8, 8, 8],
            nonce: [3; 16],
            server_nonce: [4; 16],
            new_nonce: [5; 32],
            dc: 2,
        });
        round_trip(&PQInnerDataTempDc {
            pq: vec![1, 2, 3, 4, 5, 6, 7, 8],
            p: vec![9, 9, 9, 9],
            q: vec![8, 8, 8, 8],
            nonce: [3; 16],
            server_nonce: [4; 16],
            new_nonce: [5; 32],
            dc: -2,
            expires_in: 86400,
        });
        round_trip(&ReqDhParams {
            nonce: [6; 16],
            server_nonce: [7; 16],
            p: vec![1, 2, 3, 4],
            q: vec![5, 6, 7, 8],
            public_key_fingerprint: 0xb258_98df_208d_2603u64 as i64,
            encrypted_data: vec![0; 256],
        });
        round_trip(&ServerDhInnerData {
            nonce: [8; 16],
            server_nonce: [9; 16],
            g: 3,
            dh_prime: vec![0xaa; 256],
            g_a: vec![0xbb; 256],
            server_time: 1_700_000_000,
        });
        round_trip(&ClientDhInnerData {
            nonce: [1; 16],
            server_nonce: [2; 16],
            retry_id: 0,
            g_b: vec![0xcc; 256],
        });
        round_trip(&SetClientDhParams {
            nonce: [1; 16],
            server_nonce: [2; 16],
            encrypted_data: vec![7; 400],
        });
        round_trip(&BindAuthKeyInner {
            nonce: -5,
            temp_auth_key_id: 6,
            perm_auth_key_id: 7,
            temp_session_id: 8,
            expires_at: 1_700_086_400,
        });
        round_trip(&FutureSalt { valid_since: 10, valid_until: 20, salt: -30 });
        round_trip(&FutureSalts {
            req_msg_id: 40,
            now: 50,
            salts: vec![
                FutureSalt { valid_since: 1, valid_until: 2, salt: 3 },
                FutureSalt { valid_since: 4, valid_until: 5, salt: 6 },
            ],
        });
        round_trip(&NewSessionCreated { first_msg_id: 1, unique_id: 2, server_salt: 3 });
        round_trip(&BadServerSalt {
            bad_msg_id: 1,
            bad_msg_seqno: 2,
            error_code: 48,
            new_server_salt: 4,
        });
        round_trip(&BadMsgNotification { bad_msg_id: 1, bad_msg_seqno: 2, error_code: 16 });
        round_trip(&MsgDetailedInfo { msg_id: 1, answer_msg_id: 2, bytes: 3, status: 4 });
        round_trip(&MsgNewDetailedInfo { answer_msg_id: 2, bytes: 3, status: 4 });
        round_trip(&MsgsStateInfo { req_msg_id: 1, info: "abc".into() });
        round_trip(&MsgsAllInfo { msg_ids: vec![1, 2], info: "ab".into() });
        round_trip(&MsgResendReq { msg_ids: vec![3] });
        round_trip(&MsgsStateReq { msg_ids: vec![4] });
        round_trip(&PingDelayDisconnect { ping_id: 5, disconnect_delay: 60 });
        round_trip(&GetFutureSalts { num: 3 });
        round_trip(&HttpWait { max_delay: 1, wait_after: 2, max_wait: 3 });
        round_trip(&RpcDropAnswer { req_msg_id: 9 });
        round_trip(&RpcError { error_code: 400, error_message: "PHONE_NUMBER_INVALID".into() });
        round_trip(&DestroyAuthKey {});
    }

    #[test]
    fn rpc_result_keeps_raw_payload() {
        let result = to_bytes(&Pong { msg_id: 1, ping_id: 2 });
        let rpc = RpcResult { req_msg_id: 77, result: result.clone() };
        let bytes = to_bytes(&rpc);
        assert_eq!(bytes.len(), 4 + 8 + result.len());
        let mut r = TlReader::new(&bytes);
        let parsed = RpcResult::deserialize(&mut r).unwrap();
        assert_eq!(parsed, rpc);
        assert!(r.is_empty());
    }

    #[test]
    fn enums_dispatch_on_constructor() {
        let ok = ServerDhParams::Ok(ServerDhParamsOk {
            nonce: [1; 16],
            server_nonce: [2; 16],
            encrypted_answer: vec![3; 16],
        });
        let fail = ServerDhParams::Fail(ServerDhParamsFail {
            nonce: [1; 16],
            server_nonce: [2; 16],
            new_nonce_hash: [3; 16],
        });
        round_trip(&ok);
        round_trip(&fail);

        let answers = [
            SetClientDhParamsAnswer::Ok(DhGenOk {
                nonce: [1; 16],
                server_nonce: [2; 16],
                new_nonce_hash1: [3; 16],
            }),
            SetClientDhParamsAnswer::Retry(DhGenRetry {
                nonce: [1; 16],
                server_nonce: [2; 16],
                new_nonce_hash2: [4; 16],
            }),
            SetClientDhParamsAnswer::Fail(DhGenFail {
                nonce: [1; 16],
                server_nonce: [2; 16],
                new_nonce_hash3: [5; 16],
            }),
        ];
        for a in &answers {
            round_trip(a);
        }
    }

    #[test]
    fn wrong_constructor_is_rejected() {
        let bytes = to_bytes(&Pong { msg_id: 1, ping_id: 2 });
        let mut r = TlReader::new(&bytes);
        assert_eq!(
            MsgsAck::deserialize(&mut r),
            Err(TlError::UnexpectedConstructor { expected: MSGS_ACK, found: PONG })
        );
        assert_eq!(constructor_id(&bytes), Some(PONG));
        assert_eq!(constructor_id(&[1, 2]), None);
    }
}
