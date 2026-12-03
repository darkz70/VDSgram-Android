//! Telegram API types for VDSgram.
//!
//! The modules under `generated` are produced by `vdsgram-tlgen` from
//! `schema/telegram_api.tl`:
//!
//! * [`objects`] — one struct per TL constructor;
//! * [`types`] — one enum per abstract TL type;
//! * [`functions`] — one struct per TL request, implementing
//!   [`vdsgram_tl::Request`].
//!
//! Namespaced entries live in a module named after the namespace, so
//! `messages.Messages` is `types::messages::Messages` and `users.getUsers`
//! is `functions::users::GetUsers`. Fields that are conditional on a flags
//! register become `Option<T>`; `flags.N?true` fields become `bool`; flags
//! registers themselves are computed while serializing.

#![forbid(unsafe_code)]

pub mod generated {
    pub mod functions;
    pub mod objects;
    pub mod types;
}

pub use generated::{functions, objects, types};

#[cfg(test)]
mod tests {
    use super::*;
    use vdsgram_tl::{to_bytes, Encodable, Request, TlError, TlObject, TlReader};

    #[test]
    fn constructor_ids_match_the_schema() {
        assert_eq!(objects::InputPeerEmpty {}.constructor_id(), 0x7f3b_18ea);
        assert_eq!(objects::InputPeerSelf {}.constructor_id(), 0x7da0_7ec9);
        assert_eq!(objects::InputPeerChat { chat_id: 0 }.constructor_id(), 0x35a9_5cb9);
        assert_eq!(objects::UserEmpty { id: 0 }.constructor_id(), 0xd3bc_4b7a);
        assert_eq!(objects::InputUserSelf {}.constructor_id(), 0xf7c1_b13f);
        assert_eq!(
            objects::InputFile { id: 0, parts: 0, name: String::new(), md5_checksum: String::new() }
                .constructor_id(),
            0xf52f_f27f
        );
        assert_eq!(functions::users::GetUsers { id: Vec::new() }.constructor_id(), 0x0d91_a548);
        let wrapped = functions::InvokeWithLayer {
            layer: 0,
            query: functions::users::GetUsers { id: Vec::new() },
        };
        assert_eq!(wrapped.constructor_id(), 0xda9b_0d0d);

        // Abstract types report the id of the constructor they hold.
        let peer: types::InputPeer = objects::InputPeerSelf {}.into();
        assert_eq!(peer.constructor_id(), 0x7da0_7ec9);
    }

    #[test]
    fn simple_constructor_wire_format() {
        // inputPeerChat#35a95cb9 chat_id:long = InputPeer
        let peer = objects::InputPeerChat { chat_id: 0x0102_0304_0506_0708 };
        let expected = vec![0xb9, 0x5c, 0xa9, 0x35, 0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02, 0x01];
        assert_eq!(to_bytes(&peer), expected);
        assert_eq!(objects::InputPeerChat::deserialize(&mut TlReader::new(&expected)).unwrap(), peer);
    }

    #[test]
    fn flags_and_optional_fields() {
        // inputMediaUploadedPhoto#7d8375da flags:# spoiler:flags.2?true
        // live_photo:flags.3?true file:InputFile stickers:flags.0?Vector<InputDocument>
        // ttl_seconds:flags.1?int video:flags.3?InputDocument = InputMedia
        let media = objects::InputMediaUploadedPhoto {
            spoiler: true,
            live_photo: false,
            file: objects::InputFile {
                id: 1,
                parts: 2,
                name: "a.jpg".to_string(),
                md5_checksum: String::new(),
            }
            .into(),
            stickers: Some(Vec::new()),
            ttl_seconds: None,
            video: None,
        };
        let expected: Vec<u8> = vec![
            0xda, 0x75, 0x83, 0x7d, // constructor id
            0x05, 0x00, 0x00, 0x00, // flags: spoiler (bit 2) | stickers (bit 0)
            0x7f, 0xf2, 0x2f, 0xf5, // inputFile
            0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, // id = 1
            0x02, 0x00, 0x00, 0x00, // parts = 2
            0x05, 0x61, 0x2e, 0x6a, 0x70, 0x67, 0x00, 0x00, // name = "a.jpg"
            0x00, 0x00, 0x00, 0x00, // md5_checksum = ""
            0x15, 0xc4, 0xb5, 0x1c, 0x00, 0x00, 0x00, 0x00, // stickers: empty vector
        ];
        assert_eq!(to_bytes(&media), expected);
        let decoded = objects::InputMediaUploadedPhoto::deserialize(&mut TlReader::new(&expected)).unwrap();
        assert_eq!(decoded, media);

        // Without the optional fields only the flags change.
        let minimal = objects::InputMediaUploadedPhoto {
            spoiler: false,
            live_photo: false,
            file: objects::InputFile {
                id: 0,
                parts: 0,
                name: String::new(),
                md5_checksum: String::new(),
            }
            .into(),
            stickers: None,
            ttl_seconds: Some(60),
            video: None,
        };
        let bytes = to_bytes(&minimal);
        assert_eq!(&bytes[..8], &[0xda, 0x75, 0x83, 0x7d, 0x02, 0x00, 0x00, 0x00]);
        assert_eq!(&bytes[bytes.len() - 4..], &[60, 0, 0, 0]);
        assert_eq!(
            objects::InputMediaUploadedPhoto::deserialize(&mut TlReader::new(&bytes)).unwrap(),
            minimal
        );
    }

    #[test]
    fn keyword_and_odd_field_names() {
        // photoSize#75c78e60 type:string w:int h:int size:int = PhotoSize
        let size = objects::PhotoSize { r#type: "x".to_string(), w: 100, h: 200, size: 300 };
        let expected = vec![
            0x60, 0x8e, 0xc7, 0x75, 0x01, 0x78, 0x00, 0x00, 100, 0, 0, 0, 200, 0, 0, 0, 44, 1, 0, 0,
        ];
        assert_eq!(to_bytes(&size), expected);
        assert_eq!(objects::PhotoSize::deserialize(&mut TlReader::new(&expected)).unwrap(), size);

        // inputCheckPasswordSRP#d27ff082 srp_id:long A:bytes M1:bytes = InputCheckPasswordSRP
        let srp = objects::InputCheckPasswordSRP { srp_id: 7, a: vec![1, 2, 3], m1: vec![4, 5] };
        let expected = vec![
            0x82, 0xf0, 0x7f, 0xd2, 7, 0, 0, 0, 0, 0, 0, 0, 3, 1, 2, 3, 2, 4, 5, 0,
        ];
        assert_eq!(to_bytes(&srp), expected);
        assert_eq!(objects::InputCheckPasswordSRP::deserialize(&mut TlReader::new(&expected)).unwrap(), srp);

        // updates.channelDifferenceEmpty#3e11affb flags:# final:flags.0?true pts:int
        // timeout:flags.1?int = updates.ChannelDifference
        let empty = objects::updates::ChannelDifferenceEmpty { r#final: true, pts: 5, timeout: None };
        let expected = vec![0xfb, 0xaf, 0x11, 0x3e, 1, 0, 0, 0, 5, 0, 0, 0];
        assert_eq!(to_bytes(&empty), expected);
        let decoded = types::updates::ChannelDifference::deserialize(&mut TlReader::new(&expected)).unwrap();
        assert_eq!(decoded, types::updates::ChannelDifference::ChannelDifferenceEmpty(empty));
    }

    /// Compiles only if the escaped field names exist.
    #[allow(dead_code)]
    fn escaped_field_names(
        user: &objects::User,
        option: &objects::DcOption,
        video: &objects::PageBlockVideo,
        admin: &objects::ChannelParticipantAdmin,
    ) -> (bool, bool, bool, bool) {
        (user.self_, option.r#static, video.r#loop, admin.self_)
    }

    #[test]
    fn abstract_types_dispatch_on_the_constructor_id() {
        let bytes = [0xb9, 0x5c, 0xa9, 0x35, 1, 0, 0, 0, 0, 0, 0, 0];
        let peer = types::InputPeer::deserialize(&mut TlReader::new(&bytes)).unwrap();
        assert_eq!(peer, types::InputPeer::InputPeerChat(objects::InputPeerChat { chat_id: 1 }));
        assert_eq!(to_bytes(&peer), bytes);

        // A constructor of a different type must not decode as InputPeer.
        let other = [0x7a, 0x4b, 0xbc, 0xd3, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(
            types::InputPeer::deserialize(&mut TlReader::new(&other)),
            Err(TlError::UnknownConstructor(0xd3bc_4b7a))
        );
        // A truncated value is reported as such.
        assert_eq!(
            types::InputPeer::deserialize(&mut TlReader::new(&bytes[..6])),
            Err(TlError::UnexpectedEof)
        );

        // messages.messagesNotModified#74535f21 count:int = messages.Messages
        let bytes = [0x21, 0x5f, 0x53, 0x74, 7, 0, 0, 0];
        let messages = types::messages::Messages::deserialize(&mut TlReader::new(&bytes)).unwrap();
        assert_eq!(
            messages,
            types::messages::Messages::MessagesNotModified(objects::messages::MessagesNotModified { count: 7 })
        );
    }

    #[test]
    fn vector_results_decode() {
        // vector { userEmpty#d3bc4b7a id:long }
        let bytes = [
            0x15, 0xc4, 0xb5, 0x1c, 1, 0, 0, 0, 0x7a, 0x4b, 0xbc, 0xd3, 5, 0, 0, 0, 0, 0, 0, 0,
        ];
        let users = Vec::<types::User>::deserialize(&mut TlReader::new(&bytes)).unwrap();
        assert_eq!(users, vec![types::User::UserEmpty(objects::UserEmpty { id: 5 })]);
        assert_eq!(to_bytes(&users), bytes);
    }

    #[test]
    fn requests_encode_and_carry_their_result_type() {
        // users.getUsers#d91a548 id:Vector<InputUser> = Vector<User>
        let request = functions::users::GetUsers { id: vec![objects::InputUserSelf {}.into()] };
        let expected = vec![
            0x48, 0xa5, 0x91, 0x0d, 0x15, 0xc4, 0xb5, 0x1c, 1, 0, 0, 0, 0x3f, 0xb1, 0xc1, 0xf7,
        ];
        assert_eq!(to_bytes(&request), expected);

        // The associated result type is the one the server sends back.
        let result: <functions::users::GetUsers as Request>::Result = Vec::<types::User>::new();
        assert!(result.is_empty());

        // invokeWithLayer#da9b0d0d {X:Type} layer:int query:!X = X
        let wrapped = functions::InvokeWithLayer { layer: 235, query: request };
        let expected = vec![
            0x0d, 0x0d, 0x9b, 0xda, 0xeb, 0x00, 0x00, 0x00, 0x48, 0xa5, 0x91, 0x0d, 0x15, 0xc4, 0xb5,
            0x1c, 1, 0, 0, 0, 0x3f, 0xb1, 0xc1, 0xf7,
        ];
        assert_eq!(to_bytes(&wrapped), expected);
        let result: <functions::InvokeWithLayer<functions::users::GetUsers> as Request>::Result =
            Vec::<types::User>::new();
        assert!(result.is_empty());
    }
}
