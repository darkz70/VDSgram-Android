//! Code generator that turns the Telegram TL schema into Rust.
//!
//! Run it with `cargo run -p vdsgram-tlgen` from the `vdsgram` directory; it
//! reads `schema/telegram_api.tl` and rewrites
//! `crates/vdsgram-api/src/generated/`.

#![forbid(unsafe_code)]

pub mod emit;
pub mod naming;
pub mod schema;

pub use emit::{generate, Generated};
pub use schema::{canonical_definition, Schema};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::naming::upper_camel;
    use vdsgram_crypto::crc32;

    const SCHEMA: &str = include_str!("../../../schema/telegram_api.tl");

    const SMALL: &str = "\
boolFalse#bc799737 = Bool;
boolTrue#997275b5 = Bool;
vector#1cb5c415 {t:Type} # [ t ] = Vector t;
inputPeerEmpty#7f3b18ea = InputPeer;
inputPeerSelf#7da07ec9 = InputPeer;
inputPeerChat#35a95cb9 chat_id:long = InputPeer;
inputFile#f52ff27f id:long parts:int name:string md5_checksum:string = InputFile;
inputMediaUploadedPhoto#7d8375da flags:# spoiler:flags.2?true live_photo:flags.3?true file:InputFile stickers:flags.0?Vector<InputDocument> ttl_seconds:flags.1?int = InputMedia;
inputDocument#1abfb575 id:long access_hash:long file_reference:bytes = InputDocument;
user#b1b8cc83 flags:# self:flags.10?true id:long type:flags.0?string photo:flags.5?InputPeer = User;
help.configSimple#5a592a6c date:int expires:int rules:vector<AccessPointRule> = help.ConfigSimple;
accessPointRule#4679b65f phone_prefix_rules:string dc_id:int ips:vector<IpPort> = AccessPointRule;
ipPort#d433ad73 ipv4:int port:int = IpPort;
inputUserSelf#f7c1b13f = InputUser;
account.Password#957b50fb flags:# has_recovery:flags.0?true email_unconfirmed_pattern:flags.3?string = account.Password;

---functions---

invokeWithLayer#da9b0d0d {X:Type} layer:int query:!X = X;
users.getUsers#d91a548 id:Vector<InputUser> = Vector<User>;
account.getPassword#548a30f5 = account.Password;
";

    fn generate_small() -> Generated {
        let schema = Schema::parse(SMALL).unwrap();
        schema.validate().unwrap();
        generate(&schema, "small.tl", "00").unwrap()
    }

    #[test]
    fn bundled_schema_parses_and_validates() {
        let schema = Schema::parse(SCHEMA).unwrap();
        schema.validate().unwrap();
        assert_eq!(schema.constructors().count(), 1758);
        assert_eq!(schema.functions().count(), 885);
        assert_eq!(schema.types().len(), 669);
        let biggest = schema.types().into_iter().max_by_key(|t| t.constructors.len()).unwrap();
        assert_eq!(biggest.constructors.len(), 176);
    }

    #[test]
    fn ids_are_taken_from_the_schema() {
        let schema = Schema::parse(SCHEMA).unwrap();
        let by_name = |name: &str| schema.entries.iter().find(|e| e.name == name).unwrap().id;
        assert_eq!(by_name("user"), 0xb1b8_cc83);
        assert_eq!(by_name("message"), 0x7600_b9d3);
        assert_eq!(by_name("channel"), 0x7ad1_5240);
        assert_eq!(by_name("inputPeerChat"), 0x35a9_5cb9);
        assert_eq!(by_name("users.getUsers"), 0x0d91_a548);
        assert_eq!(by_name("help.configSimple"), 0x5a59_2a6c);
        // The only two entries without an explicit id.
        assert_eq!(by_name("test.useConfigSimple"), 0xf9b7_b23d);
        assert_eq!(by_name("test.parseInputAppEvent"), 0xbb0d_87f1);
        let explicit = schema.entries.iter().filter(|e| e.id_explicit).count();
        assert_eq!(explicit, schema.entries.len() - 2);
    }

    #[test]
    fn canonical_form_reproduces_published_ids() {
        let schema = Schema::parse(SCHEMA).unwrap();
        for (name, id) in [
            ("invokeWithLayer", 0xda9b_0d0d),
            ("invokeAfterMsg", 0xcb9f_372d),
            ("messageActionChatCreate", 0xbd47_cbad),
            ("messageActionTopicEdit", 0xc094_4820),
            ("test.useConfigSimple", 0xf9b7_b23d),
        ] {
            let entry = schema.entries.iter().find(|e| e.name == name).unwrap();
            assert_eq!(crc32(canonical_definition(entry).as_bytes()), id, "{}", name);
        }
        assert_eq!(crc32(b"vector t:Type # [ t ] = Vector t"), 0x1cb5_c415);
    }

    #[test]
    fn objects_carry_fields_and_flags() {
        let generated = generate_small();
        let objects = &generated.objects;
        assert!(objects.contains("pub struct InputPeerChat {\n    pub chat_id: i64,\n}"));
        assert!(objects.contains("pub struct InputPeerEmpty {}"));
        assert!(objects.contains("pub mod help {\n    use vdsgram_tl::{Encodable, TlError, TlObject, TlReader, TlWriter};\n"));
        assert!(objects.contains("    pub struct ConfigSimple {\n        pub date: i32,"));
        // Conditional fields become Option, `?true` becomes bool.
        assert!(objects.contains("pub spoiler: bool,"));
        assert!(objects.contains("pub live_photo: bool,"));
        assert!(objects.contains("pub file: crate::types::InputFile,"));
        assert!(objects.contains("pub stickers: Option<Vec<crate::types::InputDocument>>,"));
        assert!(objects.contains("pub ttl_seconds: Option<i32>,"));
        // Flags are computed from the fields that are present, in field order.
        assert!(objects.contains("let mut flags: u32 = 0;"));
        assert!(objects.contains("if self.spoiler {\n            flags |= 1 << 2;\n        }"));
        assert!(objects.contains("if self.live_photo {\n            flags |= 1 << 3;\n        }"));
        assert!(objects.contains("if self.stickers.is_some() {\n            flags |= 1 << 0;\n        }"));
        assert!(objects.contains("if self.ttl_seconds.is_some() {\n            flags |= 1 << 1;\n        }"));
        // Keyword field names are escaped.
        assert!(objects.contains("pub self_: bool,"));
        assert!(objects.contains("pub r#type: Option<String>,"));
        assert!(objects.contains("Ok(Self {\n            id,"));
    }

    #[test]
    fn types_dispatch_on_constructor_id() {
        let generated = generate_small();
        let types = &generated.types;
        assert!(types.contains(
            "pub enum InputPeer {\n    InputPeerEmpty(crate::objects::InputPeerEmpty),\n    InputPeerSelf(crate::objects::InputPeerSelf),\n    InputPeerChat(crate::objects::InputPeerChat),\n}"
        ));
        assert!(types.contains("0x35a9_5cb9 => Ok(InputPeer::InputPeerChat(crate::objects::InputPeerChat::deserialize_body(r)?)),"));
        assert!(types.contains("_ => Err(TlError::UnknownConstructor(id)),"));
        assert!(types.contains("impl Encodable for InputPeer {"));
        assert!(types.contains("impl TlObject for InputPeer {\n    fn deserialize(r: &mut TlReader) -> Result<Self, TlError> {\n        let id = r.read_u32()?;"));
        assert!(types.contains("impl From<crate::objects::InputPeerChat> for InputPeer {"));
        assert!(types.contains("pub mod help {\n    use vdsgram_tl::{Encodable, TlError, TlObject, TlReader, TlWriter};\n"));
        assert!(types.contains("pub enum Password {"));
    }

    #[test]
    fn functions_carry_their_result_type() {
        let generated = generate_small();
        let functions = &generated.functions;
        assert!(functions.contains("pub struct InvokeWithLayer<X> {\n    pub layer: i32,\n    pub query: X,\n}"));
        assert!(functions.contains("impl<X: Encodable> Encodable for InvokeWithLayer<X> {"));
        assert!(functions.contains("impl<X: Request> Request for InvokeWithLayer<X> {\n    type Result = X::Result;\n}"));
        assert!(functions.contains("self.query.serialize(w);"));
        assert!(functions.contains("pub mod users {\n    use vdsgram_tl::{Encodable, Request, TlWriter};\n"));
        assert!(functions.contains("pub struct GetUsers {\n        pub id: Vec<crate::types::InputUser>,\n    }"));
        assert!(functions.contains("impl Request for GetUsers {\n        type Result = Vec<crate::types::User>;\n    }"));
        assert!(functions.contains("pub mod account {\n    use vdsgram_tl::{Encodable, Request, TlWriter};\n"));
        assert!(functions.contains("type Result = crate::types::account::Password;"));
    }

    #[test]
    fn generated_files_are_balanced() {
        let generated = generate_small();
        for text in [&generated.objects, &generated.types, &generated.functions] {
            assert_eq!(text.matches('{').count(), text.matches('}').count());
            assert_eq!(text.matches('(').count(), text.matches(')').count());
        }
    }

    #[test]
    fn recursive_types_are_boxed() {
        let text = "\
inputPeerEmpty#7f3b18ea = InputPeer;
inputPeerUserFromMessage#fe10e815 peer:InputPeer msg_id:int user_id:long = InputPeer;
userEmpty#d3bc4b7a id:long = User;
messageEntityBold#bd610bc9 offset:int length:int = MessageEntity;
messageEntityTextUrl#76a6d327 offset:int length:int url:string = MessageEntity;
";
        let schema = Schema::parse(text).unwrap();
        schema.validate().unwrap();
        let generated = generate(&schema, "recursive.tl", "00").unwrap();
        let types = &generated.types;
        assert!(types.contains(
            "/// Boxed because this constructor makes the type recursive.\n    InputPeerUserFromMessage(Box<crate::objects::InputPeerUserFromMessage>),"
        ));
        assert!(types.contains(
            "0xfe10_e815 => Ok(InputPeer::InputPeerUserFromMessage(Box::new(crate::objects::InputPeerUserFromMessage::deserialize_body(r)?))),"
        ));
        assert!(types.contains("InputPeer::InputPeerUserFromMessage(Box::new(value))"));
        // Types that are not recursive keep their payloads unboxed.
        assert!(types.contains("    UserEmpty(crate::objects::UserEmpty),"));
        assert!(types.contains("    MessageEntityBold(crate::objects::MessageEntityBold),"));
    }

    #[test]
    fn full_schema_generates() {
        let schema = Schema::parse(SCHEMA).unwrap();
        let generated = generate(&schema, "telegram_api.tl", "00").unwrap();
        for text in [&generated.objects, &generated.types, &generated.functions] {
            assert_eq!(text.matches('{').count(), text.matches('}').count());
        }
        let biggest = schema.types().into_iter().max_by_key(|t| t.constructors.len()).unwrap();
        assert!(generated.types.contains(&format!("pub enum {} {{", upper_camel(&biggest.base))));
        assert!(generated.objects.contains("pub struct User {"));
        assert!(generated.functions.contains("pub struct GetUsers {"));
        // The recursive groups of the schema.
        for boxed in [
            "InputPeerUserFromMessage(Box<crate::objects::InputPeerUserFromMessage>)",
            "InputMediaPoll(Box<crate::objects::InputMediaPoll>)",
            "MessageMediaPoll(Box<crate::objects::MessageMediaPoll>)",
            "TextBold(Box<crate::objects::TextBold>)",
            "PageBlockCover(Box<crate::objects::PageBlockCover>)",
            "PollResults(Box<crate::objects::PollResults>)",
        ] {
            assert!(generated.types.contains(boxed), "{}", boxed);
        }
        assert!(generated.types.contains("    UserEmpty(crate::objects::UserEmpty),"));
    }
}
