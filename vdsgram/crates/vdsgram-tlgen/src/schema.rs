//! Parser for the Telegram TL schema (`schema/telegram_api.tl`).
//!
//! The schema is a list of entries of the form
//!
//! ```text
//! name#id {X:Type} field:type flags.3?type ... = Result;
//! ```
//!
//! Entries before the first `---functions---` marker and inside
//! `---types---` are constructors; entries inside `---functions---` are
//! requests. Constructor ids are taken verbatim from the schema; only
//! entries without an explicit `#id` get one computed from their canonical
//! definition (CRC-32), which is what the official tooling does as well.

use std::collections::{HashMap, HashSet};
use std::fmt;

use vdsgram_crypto::crc32;

/// Declarations that the runtime provides itself and that are therefore not
/// turned into Rust items: the primitive types, `Bool`, the bare `true` and
/// the `vector` constructor.
const BUILTIN_ENTRIES: &[&str] = &[
    "int", "long", "double", "string", "bytes", "int256", "true", "boolFalse", "boolTrue", "vector",
];

/// A schema error, with the offending line number when known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "{}", self.message)
        } else {
            write!(f, "line {}: {}", self.line, self.message)
        }
    }
}

impl std::error::Error for SchemaError {}

fn fail<T>(line: usize, message: impl Into<String>) -> Result<T, SchemaError> {
    Err(SchemaError { line, message: message.into() })
}

/// Whether an entry is a constructor or a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Constructor,
    Function,
}

/// A type as it appears in a field or result position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeRef {
    Int,
    Long,
    Double,
    String,
    Bytes,
    Int256,
    Bool,
    /// The bare `true` type, only valid behind a flags condition.
    True,
    /// A `#` flags register.
    Flags,
    Vector(Box<TypeRef>),
    /// An abstract type such as `User` or `messages.Messages`.
    Named { namespace: Option<String>, name: String },
    /// A type parameter (`!X` in a field, `X` in a result).
    Generic { name: String, bang: bool },
}

/// A single field of an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    /// The flags register and bit this field is conditional on.
    pub flags: Option<(String, u8)>,
    pub ty: TypeRef,
}

/// A constructor or a function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub kind: EntryKind,
    pub name: String,
    pub id: u32,
    /// Whether the id came from the schema instead of being computed.
    pub id_explicit: bool,
    pub type_params: Vec<String>,
    pub fields: Vec<Field>,
    pub result: TypeRef,
    /// The definition as written in the schema, without the trailing `;`.
    pub definition: String,
}

/// An abstract type together with its constructors.
#[derive(Debug, Clone)]
pub struct TypeInfo<'a> {
    /// The TL name, for example `messages.Messages`.
    pub name: String,
    pub namespace: Option<String>,
    /// The part after the namespace, for example `Messages`.
    pub base: String,
    pub constructors: Vec<&'a Entry>,
}

/// A parsed schema.
#[derive(Debug, Clone, Default)]
pub struct Schema {
    pub entries: Vec<Entry>,
}

impl Schema {
    /// Parses a schema file.
    pub fn parse(text: &str) -> Result<Schema, SchemaError> {
        let mut schema = Schema::default();
        let mut kind = EntryKind::Constructor;
        for (index, raw) in text.lines().enumerate() {
            let line_no = index + 1;
            let line = raw.trim();
            if line.is_empty() || line.starts_with("//") {
                continue;
            }
            if let Some(marker) = line.strip_prefix("---").and_then(|rest| rest.strip_suffix("---")) {
                kind = match marker {
                    "types" => EntryKind::Constructor,
                    "functions" => EntryKind::Function,
                    other => return fail(line_no, format!("unknown section `---{}---`", other)),
                };
                continue;
            }
            let body = match line.strip_suffix(';') {
                Some(body) => body.trim_end(),
                None => return fail(line_no, "entry does not end with `;`"),
            };
            let name = body.split(|c: char| c == '#' || c.is_whitespace()).next().unwrap_or("");
            if BUILTIN_ENTRIES.contains(&name) {
                continue;
            }
            schema.entries.push(parse_entry(body, kind, line_no)?);
        }
        Ok(schema)
    }

    pub fn constructors(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| e.kind == EntryKind::Constructor)
    }

    pub fn functions(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(|e| e.kind == EntryKind::Function)
    }

    /// All abstract types in order of first appearance.
    pub fn types(&self) -> Vec<TypeInfo<'_>> {
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut types: Vec<TypeInfo<'_>> = Vec::new();
        for entry in self.constructors() {
            let key = type_key(&entry.result);
            let (namespace, base) = split_namespace(&key);
            let slot = *index.entry(key.clone()).or_insert_with(|| {
                types.push(TypeInfo {
                    name: key.clone(),
                    namespace: namespace.map(str::to_string),
                    base: base.to_string(),
                    constructors: Vec::new(),
                });
                types.len() - 1
            });
            types[slot].constructors.push(entry);
        }
        types
    }

    /// Checks the invariants the code generator relies on.
    pub fn validate(&self) -> Result<(), SchemaError> {
        let mut names: HashSet<&str> = HashSet::new();
        let mut ids: HashMap<u32, &str> = HashMap::new();
        let mut defined: HashSet<String> = HashSet::new();
        for entry in self.constructors() {
            defined.insert(type_key(&entry.result));
        }
        for entry in &self.entries {
            if !names.insert(entry.name.as_str()) {
                return fail(0, format!("duplicate entry `{}`", entry.name));
            }
            // Ids must be unique among constructors, because decoding
            // dispatches on them. Requests are only ever encoded, and the
            // schema does contain a few request pairs that share an id (the
            // tdlib-only `invokeWith*Prefix` helpers and the generic
            // `invokeWith*` wrappers they mirror).
            if entry.kind == EntryKind::Constructor {
                if let Some(previous) = ids.insert(entry.id, entry.name.as_str()) {
                    return fail(
                        0,
                        format!(
                            "constructor id {:#010x} is used by both `{}` and `{}`",
                            entry.id, previous, entry.name
                        ),
                    );
                }
            }
            let mut registers: HashSet<&str> = HashSet::new();
            for field in &entry.fields {
                if field.ty == TypeRef::Flags {
                    registers.insert(field.name.as_str());
                }
            }
            let mut seen: HashSet<&str> = HashSet::new();
            for field in &entry.fields {
                if !seen.insert(field.name.as_str()) {
                    return fail(0, format!("`{}`: duplicate field `{}`", entry.name, field.name));
                }
                if let Some((register, _)) = &field.flags {
                    if !registers.contains(register.as_str()) {
                        return fail(
                            0,
                            format!(
                                "`{}`: field `{}` refers to unknown flags register `{}`",
                                entry.name, field.name, register
                            ),
                        );
                    }
                }
                if field.ty == TypeRef::True && field.flags.is_none() {
                    return fail(
                        0,
                        format!("`{}`: field `{}` has type `true` without a flags condition", entry.name, field.name),
                    );
                }
                if entry.kind == EntryKind::Constructor {
                    if matches!(field.ty, TypeRef::Generic { .. }) {
                        return fail(
                            0,
                            format!("`{}`: constructors cannot have type parameters", entry.name),
                        );
                    }
                    check_named(&field.ty, &defined, &entry.name)?;
                }
            }
            match entry.kind {
                EntryKind::Constructor => match &entry.result {
                    TypeRef::Named { .. } => {
                        check_named(&entry.result, &defined, &entry.name)?;
                    }
                    _ => return fail(0, format!("`{}`: a constructor must produce a named type", entry.name)),
                },
                EntryKind::Function => {
                    if !matches!(entry.result, TypeRef::Generic { .. }) {
                        check_named(&entry.result, &defined, &entry.name)?;
                    }
                }
            }
        }
        Ok(())
    }
}

fn check_named(ty: &TypeRef, defined: &HashSet<String>, entry: &str) -> Result<(), SchemaError> {
    match ty {
        TypeRef::Vector(inner) => check_named(inner, defined, entry),
        TypeRef::Named { .. } => {
            let key = type_key(ty);
            if defined.contains(&key) {
                Ok(())
            } else {
                fail(0, format!("`{}`: unknown type `{}`", entry, key))
            }
        }
        _ => Ok(()),
    }
}

/// The TL name of a type (`messages.Messages`), or an empty string for the
/// primitive types.
pub fn type_key(ty: &TypeRef) -> String {
    match ty {
        TypeRef::Named { namespace: Some(ns), name } => format!("{}.{}", ns, name),
        TypeRef::Named { namespace: None, name } => name.clone(),
        TypeRef::Vector(inner) => type_key(inner),
        _ => String::new(),
    }
}

/// Splits `messages.Messages` into its namespace and base name.
pub fn split_namespace(name: &str) -> (Option<&str>, &str) {
    match name.split_once('.') {
        Some((namespace, base)) => (Some(namespace), base),
        None => (None, name),
    }
}

fn is_ident(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn is_valid_name(name: &str) -> bool {
    !name.is_empty() && name.split('.').count() <= 2 && name.split('.').all(is_ident)
}

fn parse_entry(body: &str, kind: EntryKind, line_no: usize) -> Result<Entry, SchemaError> {
    let name_end = body.find(|c: char| c == '#' || c.is_whitespace()).unwrap_or(body.len());
    let name = &body[..name_end];
    if !is_valid_name(name) {
        return fail(line_no, format!("invalid entry name `{}`", name));
    }
    let mut rest = &body[name_end..];
    let mut id = 0u32;
    let mut id_explicit = false;
    if let Some(after_hash) = rest.strip_prefix('#') {
        let hex_end = after_hash.find(char::is_whitespace).unwrap_or(after_hash.len());
        let hex = &after_hash[..hex_end];
        if hex.is_empty() || hex.len() > 8 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return fail(line_no, format!("invalid constructor id `#{}`", hex));
        }
        id = match u32::from_str_radix(hex, 16) {
            Ok(id) => id,
            Err(_) => return fail(line_no, format!("invalid constructor id `#{}`", hex)),
        };
        id_explicit = true;
        rest = &after_hash[hex_end..];
    }
    let mut rest = rest.trim_start();
    let mut type_params = Vec::new();
    if let Some(after_brace) = rest.strip_prefix('{') {
        let end = match after_brace.find('}') {
            Some(end) => end,
            None => return fail(line_no, "unterminated type parameter list"),
        };
        for param in after_brace[..end].split_whitespace() {
            let (param_name, param_kind) = match param.split_once(':') {
                Some(parts) => parts,
                None => return fail(line_no, format!("invalid type parameter `{}`", param)),
            };
            if param_kind != "Type" {
                return fail(line_no, format!("unsupported type parameter kind `{}`", param_kind));
            }
            if !is_ident(param_name) {
                return fail(line_no, format!("invalid type parameter name `{}`", param_name));
            }
            type_params.push(param_name.to_string());
        }
        rest = after_brace[end + 1..].trim_start();
    }
    let (fields_text, result_text) = match rest.rsplit_once('=') {
        Some(parts) => parts,
        None => return fail(line_no, "entry has no `= Result` part"),
    };
    let fields = parse_fields(fields_text, &type_params, line_no)?;
    let result = parse_type(result_text, &type_params, line_no)?;
    let mut entry = Entry {
        kind,
        name: name.to_string(),
        id,
        id_explicit,
        type_params,
        fields,
        result,
        definition: body.to_string(),
    };
    if !id_explicit {
        entry.id = crc32(canonical_definition(&entry).as_bytes());
    }
    Ok(entry)
}

fn parse_fields(text: &str, type_params: &[String], line_no: usize) -> Result<Vec<Field>, SchemaError> {
    let mut fields = Vec::new();
    for token in text.split_whitespace() {
        let (name, ty_text) = match token.split_once(':') {
            Some(parts) => parts,
            None => return fail(line_no, format!("malformed field `{}`", token)),
        };
        if !is_ident(name) {
            return fail(line_no, format!("invalid field name `{}`", name));
        }
        if ty_text == "#" {
            fields.push(Field { name: name.to_string(), flags: None, ty: TypeRef::Flags });
            continue;
        }
        let (flags, ty) = parse_field_type(ty_text, type_params, line_no)?;
        fields.push(Field { name: name.to_string(), flags, ty });
    }
    Ok(fields)
}

fn parse_field_type(
    text: &str,
    type_params: &[String],
    line_no: usize,
) -> Result<(Option<(String, u8)>, TypeRef), SchemaError> {
    let mut rest = text;
    let mut flags = None;
    if let Some(question) = rest.find('?') {
        let (register, bit) = match rest[..question].split_once('.') {
            Some(parts) => parts,
            None => return fail(line_no, format!("malformed flags condition in `{}`", text)),
        };
        let bit: u8 = match bit.parse() {
            Ok(bit) if bit <= 31 => bit,
            _ => return fail(line_no, format!("invalid flags bit in `{}`", text)),
        };
        flags = Some((register.to_string(), bit));
        rest = &rest[question + 1..];
    }
    let ty = parse_type(rest, type_params, line_no)?;
    Ok((flags, ty))
}

fn strip_vector(text: &str) -> Option<&str> {
    for prefix in ["Vector<", "vector<"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            if let Some(inner) = rest.strip_suffix('>') {
                return Some(inner);
            }
        }
    }
    None
}

/// Parses a type in field or result position.
pub fn parse_type(text: &str, type_params: &[String], line_no: usize) -> Result<TypeRef, SchemaError> {
    let text = text.trim();
    if text.is_empty() {
        return fail(line_no, "missing type");
    }
    if let Some(inner) = strip_vector(text) {
        let inner = parse_type(inner, type_params, line_no)?;
        return Ok(TypeRef::Vector(Box::new(inner)));
    }
    let ty = match text {
        "int" => TypeRef::Int,
        "long" => TypeRef::Long,
        "double" => TypeRef::Double,
        "string" => TypeRef::String,
        "bytes" => TypeRef::Bytes,
        "int256" => TypeRef::Int256,
        "Bool" => TypeRef::Bool,
        "true" => TypeRef::True,
        "#" => TypeRef::Flags,
        _ => {
            if let Some(param) = text.strip_prefix('!') {
                if !type_params.iter().any(|p| p == param) {
                    return fail(line_no, format!("unknown type parameter `{}`", param));
                }
                TypeRef::Generic { name: param.to_string(), bang: true }
            } else if type_params.iter().any(|p| p == text) {
                TypeRef::Generic { name: text.to_string(), bang: false }
            } else {
                let (namespace, name) = match text.split_once('.') {
                    Some((namespace, name)) => (Some(namespace.to_string()), name.to_string()),
                    None => (None, text.to_string()),
                };
                if !is_ident(&name) || namespace.as_deref().map_or(false, |ns| !is_ident(ns)) {
                    return fail(line_no, format!("invalid type name `{}`", text));
                }
                TypeRef::Named { namespace, name }
            }
        }
    };
    Ok(ty)
}

/// The canonical definition of an entry: the string whose CRC-32 is the
/// constructor id. Conditional `true` flags are left out, vectors are
/// written as `Vector item` and type parameters lose their braces.
pub fn canonical_definition(entry: &Entry) -> String {
    let mut out = String::from(entry.name.as_str());
    for param in &entry.type_params {
        out.push(' ');
        out.push_str(param);
        out.push_str(":Type");
    }
    for field in &entry.fields {
        if field.ty == TypeRef::True {
            continue;
        }
        out.push(' ');
        out.push_str(&field.name);
        out.push(':');
        if let Some((register, bit)) = &field.flags {
            out.push_str(register);
            out.push('.');
            out.push_str(&bit.to_string());
            out.push('?');
        }
        out.push_str(&canonical_type(&field.ty));
    }
    out.push_str(" = ");
    out.push_str(&canonical_type(&entry.result));
    out
}

fn canonical_type(ty: &TypeRef) -> String {
    match ty {
        TypeRef::Int => "int".to_string(),
        TypeRef::Long => "long".to_string(),
        TypeRef::Double => "double".to_string(),
        TypeRef::String => "string".to_string(),
        TypeRef::Bytes => "bytes".to_string(),
        TypeRef::Int256 => "int256".to_string(),
        TypeRef::Bool => "Bool".to_string(),
        TypeRef::True => "true".to_string(),
        TypeRef::Flags => "#".to_string(),
        TypeRef::Vector(inner) => format!("Vector {}", canonical_type(inner)),
        TypeRef::Named { namespace: Some(namespace), name } => format!("{}.{}", namespace, name),
        TypeRef::Named { namespace: None, name } => name.clone(),
        TypeRef::Generic { name, bang } => {
            if *bang {
                format!("!{}", name)
            } else {
                name.clone()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_small_schema() {
        let text = "\
// a comment

int ? = Int;
true#3fedd339 = True;
vector#1cb5c415 {t:Type} # [ t ] = Vector t;
error#c4b9f9bb code:int text:string = Error;
inputPeerChat#35a95cb9 chat_id:long = InputPeer;
help.configSimple#5a592a6c date:int expires:int rules:vector<AccessPointRule> = help.ConfigSimple;
accessPointRule#4679b65f phone_prefix_rules:string dc_id:int ips:vector<IpPort> = AccessPointRule;
ipPort#d433ad73 ipv4:int port:int = IpPort;
userEmpty#d3bc4b7a id:long = User;
inputUserSelf#f7c1b13f = InputUser;

---functions---

test.useConfigSimple = help.ConfigSimple;
invokeWithLayer#da9b0d0d {X:Type} layer:int query:!X = X;
users.getUsers#0d91a548 id:Vector<InputUser> = Vector<User>;
";
        let schema = Schema::parse(text).unwrap();
        schema.validate().unwrap();
        assert_eq!(schema.constructors().count(), 7);
        assert_eq!(schema.functions().count(), 3);

        let peer = schema.entries.iter().find(|e| e.name == "inputPeerChat").unwrap();
        assert_eq!(peer.id, 0x35a9_5cb9);
        assert!(peer.id_explicit);
        assert_eq!(peer.fields.len(), 1);
        assert_eq!(peer.fields[0].ty, TypeRef::Long);

        let simple = schema.entries.iter().find(|e| e.name == "test.useConfigSimple").unwrap();
        assert!(!simple.id_explicit);
        assert_eq!(simple.id, 0xf9b7_b23d);
        assert_eq!(canonical_definition(simple), "test.useConfigSimple = help.ConfigSimple");

        let layer = schema.entries.iter().find(|e| e.name == "invokeWithLayer").unwrap();
        assert_eq!(layer.type_params, vec!["X".to_string()]);
        assert_eq!(layer.fields[1].ty, TypeRef::Generic { name: "X".to_string(), bang: true });
        assert_eq!(layer.result, TypeRef::Generic { name: "X".to_string(), bang: false });
        assert_eq!(canonical_definition(layer), "invokeWithLayer X:Type layer:int query:!X = X");

        let users = schema.entries.iter().find(|e| e.name == "users.getUsers").unwrap();
        assert_eq!(users.result, TypeRef::Vector(Box::new(TypeRef::Named { namespace: None, name: "User".into() })));
    }

    #[test]
    fn flags_and_conditions() {
        let text = "\
inputMediaUploadedPhoto#7d8375da flags:# spoiler:flags.2?true live_photo:flags.3?true file:InputFile stickers:flags.0?Vector<InputDocument> ttl_seconds:flags.1?int = InputMedia;
inputFile#f52ff27f md5_checksum:string file_name:string = InputFile;
inputDocument#1abfb575 id:long access_hash:long file_reference:bytes = InputDocument;
";
        let schema = Schema::parse(text).unwrap();
        schema.validate().unwrap();
        let entry = &schema.entries[0];
        assert_eq!(entry.fields[0].ty, TypeRef::Flags);
        assert_eq!(entry.fields[1].flags, Some(("flags".to_string(), 2)));
        assert_eq!(entry.fields[1].ty, TypeRef::True);
        assert_eq!(entry.fields[4].flags, Some(("flags".to_string(), 0)));
        assert_eq!(
            entry.fields[4].ty,
            TypeRef::Vector(Box::new(TypeRef::Named { namespace: None, name: "InputDocument".into() }))
        );
        assert_eq!(canonical_definition(entry), "inputMediaUploadedPhoto flags:# file:InputFile stickers:flags.0?Vector InputDocument ttl_seconds:flags.1?int = InputMedia");
    }

    #[test]
    fn rejects_malformed_input() {
        for (text, needle) in [
            ("foo bar:int = Baz", "does not end with `;`"),
            ("foo bar = Baz;", "malformed field"),
            ("foo#xyz bar:int = Baz;", "invalid constructor id"),
            ("foo bar:flags.0?int = Baz;", "unknown flags register"),
            ("foo bar:true = Baz;", "without a flags condition"),
            ("foo bar:Missing = Baz;", "unknown type"),
            ("foo bar:int = Baz;\nfoo baz:int = Baz;", "duplicate entry"),
            ("---nope---\nfoo bar:int = Baz;", "unknown section"),
        ] {
            let error = Schema::parse(text).and_then(|schema| schema.validate()).unwrap_err();
            assert!(error.to_string().contains(needle), "{} => {}", text, error);
        }
    }
}
