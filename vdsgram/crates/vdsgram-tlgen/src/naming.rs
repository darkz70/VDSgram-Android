//! Mapping from TL names to Rust names.

use crate::schema::{split_namespace, Field, TypeRef};

/// Rust keywords and reserved words that cannot be used as plain identifiers.
const KEYWORDS: &[&str] = &[
    "as", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "false", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return",
    "self", "Self", "static", "struct", "super", "trait", "true", "type", "unsafe", "use", "where",
    "while", "async", "await", "try", "union", "macro", "yield", "abstract", "become", "box", "do",
    "final", "gen", "override", "priv", "typeof", "unsized", "virtual",
];

/// Identifiers that cannot be written as raw identifiers either.
const NON_RAW: &[&str] = &["self", "Self", "super", "crate"];

/// `messageActionChatCreate` -> `MessageActionChatCreate`,
/// `p_q_inner_data` -> `PQInnerData`.
pub fn upper_camel(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut capitalize = true;
    for ch in name.chars() {
        if ch == '_' || ch == '.' {
            capitalize = true;
            continue;
        }
        if capitalize {
            out.extend(ch.to_uppercase());
            capitalize = false;
        } else {
            out.push(ch);
        }
    }
    out
}

/// Converts a TL field name to `snake_case`. TL names are already written
/// that way except for a few capitals (`A`, `M1`).
pub fn snake_case(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    let mut out = String::with_capacity(name.len() + 4);
    for (index, &ch) in chars.iter().enumerate() {
        if !ch.is_ascii_uppercase() {
            out.push(ch);
            continue;
        }
        let previous_is_lower = index > 0
            && (chars[index - 1].is_ascii_lowercase() || chars[index - 1].is_ascii_digit());
        let next_is_lower = chars.get(index + 1).map_or(false, |c| c.is_ascii_lowercase());
        if index > 0 && (previous_is_lower || next_is_lower) {
            out.push('_');
        }
        out.push(ch.to_ascii_lowercase());
    }
    out
}

fn escape_keyword(ident: &str) -> String {
    if !KEYWORDS.contains(&ident) {
        ident.to_string()
    } else if NON_RAW.contains(&ident) {
        format!("{}_", ident)
    } else {
        format!("r#{}", ident)
    }
}

/// The Rust identifier of a field, for example `r#type` or `self_`.
pub fn field_ident(name: &str) -> String {
    escape_keyword(&snake_case(name))
}

/// The Rust identifier of an enum variant.
pub fn variant_ident(name: &str) -> String {
    escape_keyword(&upper_camel(name))
}

/// The path of the struct generated for a constructor.
pub fn object_path(entry_name: &str) -> String {
    let (namespace, base) = split_namespace(entry_name);
    match namespace {
        Some(namespace) => format!("crate::objects::{}::{}", namespace, upper_camel(base)),
        None => format!("crate::objects::{}", upper_camel(base)),
    }
}

/// The Rust type of a value of the given TL type.
pub fn rust_type(ty: &TypeRef) -> String {
    match ty {
        TypeRef::Int => "i32".to_string(),
        TypeRef::Long => "i64".to_string(),
        TypeRef::Double => "f64".to_string(),
        TypeRef::String => "String".to_string(),
        TypeRef::Bytes => "Vec<u8>".to_string(),
        TypeRef::Int256 => "[u8; 32]".to_string(),
        TypeRef::Bool | TypeRef::True => "bool".to_string(),
        TypeRef::Flags => "u32".to_string(),
        TypeRef::Vector(inner) => format!("Vec<{}>", rust_type(inner)),
        TypeRef::Named { namespace: Some(namespace), name } => {
            format!("crate::types::{}::{}", namespace, upper_camel(name))
        }
        TypeRef::Named { namespace: None, name } => format!("crate::types::{}", upper_camel(name)),
        TypeRef::Generic { name, .. } => name.clone(),
    }
}

/// The Rust type of a struct field, including the `Option` wrapper for
/// conditional fields.
pub fn field_type(field: &Field) -> String {
    let base = rust_type(&field.ty);
    match &field.flags {
        Some(_) if field.ty != TypeRef::True => format!("Option<{}>", base),
        _ => base,
    }
}

/// The Rust type produced by a request.
pub fn result_type(ty: &TypeRef) -> String {
    match ty {
        TypeRef::Generic { name, .. } => format!("{}::Result", name),
        other => rust_type(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upper_camel_cases() {
        assert_eq!(upper_camel("user"), "User");
        assert_eq!(upper_camel("messageActionChatCreate"), "MessageActionChatCreate");
        assert_eq!(upper_camel("p_q_inner_data"), "PQInnerData");
        assert_eq!(upper_camel("inputBotInlineMessageID64"), "InputBotInlineMessageID64");
        assert_eq!(upper_camel("pageBlockHeading1"), "PageBlockHeading1");
        assert_eq!(upper_camel("storage.fileMp4"), "StorageFileMp4");
    }

    #[test]
    fn snake_cases() {
        assert_eq!(snake_case("access_hash"), "access_hash");
        assert_eq!(snake_case("A"), "a");
        assert_eq!(snake_case("M1"), "m1");
        assert_eq!(snake_case("sha256"), "sha256");
        assert_eq!(snake_case("phone_number"), "phone_number");
    }

    #[test]
    fn escapes_keywords() {
        assert_eq!(field_ident("type"), "r#type");
        assert_eq!(field_ident("self"), "self_");
        assert_eq!(field_ident("loop"), "r#loop");
        assert_eq!(field_ident("static"), "r#static");
        assert_eq!(field_ident("final"), "r#final");
        assert_eq!(field_ident("title"), "title");
        assert_eq!(field_ident("A"), "a");
    }

    #[test]
    fn paths_and_types() {
        assert_eq!(object_path("user"), "crate::objects::User");
        assert_eq!(object_path("help.configSimple"), "crate::objects::help::ConfigSimple");
        assert_eq!(rust_type(&TypeRef::Int), "i32");
        assert_eq!(rust_type(&TypeRef::Bytes), "Vec<u8>");
        assert_eq!(rust_type(&TypeRef::Int256), "[u8; 32]");
        assert_eq!(
            rust_type(&TypeRef::Named { namespace: Some("messages".into()), name: "Messages".into() }),
            "crate::types::messages::Messages"
        );
        assert_eq!(
            rust_type(&TypeRef::Vector(Box::new(TypeRef::Named { namespace: None, name: "User".into() }))),
            "Vec<crate::types::User>"
        );
        assert_eq!(result_type(&TypeRef::Generic { name: "X".into(), bang: false }), "X::Result");
    }
}
