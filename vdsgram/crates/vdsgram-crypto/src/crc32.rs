//! CRC-32 (IEEE 802.3, reflected polynomial `0xEDB88320`).
//!
//! Telegram TL constructor ids are CRC-32 values of the normalized
//! constructor definition strings.

const fn make_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

static TABLE: [u32; 256] = make_table();

/// CRC-32 of `data`.
pub fn crc32(data: &[u8]) -> u32 {
    crc32_update(0, data)
}

/// Incremental CRC-32: pass the previous result back in as `crc`.
pub fn crc32_update(crc: u32, data: &[u8]) -> u32 {
    let mut c = !crc;
    for &b in data {
        c = TABLE[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn incremental_matches_one_shot() {
        let data = b"the quick brown fox jumps over the lazy dog";
        let mut c = 0;
        for chunk in data.chunks(7) {
            c = crc32_update(c, chunk);
        }
        assert_eq!(c, crc32(data));
    }

    #[test]
    fn known_tl_constructor_ids() {
        // Cross-checked against ids published in the Telegram API schema.
        assert_eq!(crc32(b"boolFalse = Bool"), 0xbc79_9737);
        assert_eq!(crc32(b"boolTrue = Bool"), 0x9972_75b5);
        assert_eq!(crc32(b"true = True"), 0x3fed_d339);
        assert_eq!(crc32(b"vector t:Type # [ t ] = Vector t"), 0x1cb5_c415);
        assert_eq!(crc32(b"error code:int text:string = Error"), 0xc4b9_f9bb);
        assert_eq!(crc32(b"req_pq_multi nonce:int128 = ResPQ"), 0xbe7e_8ef1);
        assert_eq!(crc32(b"ping ping_id:long = Pong"), 0x7abe_77ec);
        assert_eq!(crc32(b"rpc_result req_msg_id:long result:Object = RpcResult"), 0xf35c_6d01);
        // Not asserted: msgs_ack (0x62d6b459), msg_resend_req (0x7d861a08),
        // msg_container (0x73f1f8dc) and gzip_packed (0x3072cfa1). These are
        // legacy ids from the original MTProto scheme that no canonical
        // spelling of today's definition reproduces, so code generation must
        // take them verbatim from the schema instead of recomputing them.
        assert_eq!(crc32(b"rpc_error error_code:int error_message:string = RpcError"), 0x2144_ca19);
        assert_eq!(crc32(b"new_session_created first_msg_id:long unique_id:long server_salt:long = NewSession"), 0x9ec2_0908);
        assert_eq!(crc32(b"bad_msg_notification bad_msg_id:long bad_msg_seqno:int error_code:int = BadMsgNotification"), 0xa7ef_f811);
        assert_eq!(crc32(b"bad_server_salt bad_msg_id:long bad_msg_seqno:int error_code:int new_server_salt:long = BadMsgNotification"), 0xedab_447b);
        assert_eq!(crc32(b"pong msg_id:long ping_id:long = Pong"), 0x3477_73c5);
    }
}
