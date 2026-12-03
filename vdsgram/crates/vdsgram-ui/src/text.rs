//! Message text with Telegram's formatting entities.
//!
//! Telegram counts entity offsets in UTF-16 code units. Everything in this
//! module works on the text itself, so the conversion happens once, in
//! [`utf16_to_byte`].

/// The kind of a formatting entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityKind {
    Bold,
    Italic,
    Underline,
    Strike,
    Code,
    Pre,
    TextUrl,
    Mention,
    Hashtag,
    Email,
    Phone,
    Spoiler,
    Blockquote,
}

impl EntityKind {
    /// The name used in the JSON protocol.
    pub fn name(self) -> &'static str {
        match self {
            EntityKind::Bold => "bold",
            EntityKind::Italic => "italic",
            EntityKind::Underline => "underline",
            EntityKind::Strike => "strike",
            EntityKind::Code => "code",
            EntityKind::Pre => "pre",
            EntityKind::TextUrl => "text_url",
            EntityKind::Mention => "mention",
            EntityKind::Hashtag => "hashtag",
            EntityKind::Email => "email",
            EntityKind::Phone => "phone",
            EntityKind::Spoiler => "spoiler",
            EntityKind::Blockquote => "blockquote",
        }
    }

    pub fn parse(name: &str) -> Option<EntityKind> {
        Some(match name {
            "bold" => EntityKind::Bold,
            "italic" => EntityKind::Italic,
            "underline" => EntityKind::Underline,
            "strike" => EntityKind::Strike,
            "code" => EntityKind::Code,
            "pre" => EntityKind::Pre,
            "text_url" => EntityKind::TextUrl,
            "mention" => EntityKind::Mention,
            "hashtag" => EntityKind::Hashtag,
            "email" => EntityKind::Email,
            "phone" => EntityKind::Phone,
            "spoiler" => EntityKind::Spoiler,
            "blockquote" => EntityKind::Blockquote,
            _ => return None,
        })
    }
}

/// How a piece of text is drawn.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpanStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    pub pre: bool,
    pub spoiler: bool,
    pub blockquote: bool,
    pub mention: bool,
    pub link: Option<String>,
}

impl SpanStyle {
    fn apply(&mut self, kind: EntityKind) {
        match kind {
            EntityKind::Bold => self.bold = true,
            EntityKind::Italic => self.italic = true,
            EntityKind::Underline => self.underline = true,
            EntityKind::Strike => self.strike = true,
            EntityKind::Code => self.code = true,
            EntityKind::Pre => {
                self.pre = true;
                self.code = true;
            }
            EntityKind::TextUrl => self.underline = true,
            EntityKind::Mention | EntityKind::Hashtag | EntityKind::Email | EntityKind::Phone => {
                self.mention = true
            }
            EntityKind::Spoiler => self.spoiler = true,
            EntityKind::Blockquote => self.blockquote = true,
        }
    }
}

/// A formatting entity of the Telegram API.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entity {
    pub kind: EntityKind,
    /// Offset and length in UTF-16 code units.
    pub offset: usize,
    pub length: usize,
    pub url: Option<String>,
    pub language: Option<String>,
}

/// A run of text with one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: SpanStyle,
}

impl Span {
    pub fn plain(text: impl Into<String>) -> Self {
        Span { text: text.into(), style: SpanStyle::default() }
    }
}

/// A message text with its entities.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormattedText {
    pub text: String,
    pub entities: Vec<Entity>,
}

impl FormattedText {
    pub fn plain(text: impl Into<String>) -> Self {
        FormattedText { text: text.into(), entities: Vec::new() }
    }

    pub fn new(text: impl Into<String>, entities: Vec<Entity>) -> Self {
        FormattedText { text: text.into(), entities }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// The length in UTF-16 code units, the unit Telegram counts in.
    pub fn utf16_len(&self) -> usize {
        self.text.encode_utf16().count()
    }

    /// The text without formatting, on one line and at most `max_chars`
    /// characters long.
    pub fn preview(&self, max_chars: usize) -> String {
        let mut out = String::new();
        let mut count = 0;
        let mut truncated = false;
        for ch in self.text.chars() {
            if count == max_chars {
                truncated = true;
                break;
            }
            out.push(if ch == '\n' || ch == '\r' { ' ' } else { ch });
            count += 1;
        }
        if truncated {
            out.push('…');
        }
        out
    }

    /// Splits the text into styled spans. Overlapping entities are cut at
    /// their boundaries, so a span never carries two styles at once.
    pub fn spans(&self) -> Vec<Span> {
        if self.entities.is_empty() {
            return if self.text.is_empty() {
                Vec::new()
            } else {
                vec![Span::plain(self.text.clone())]
            };
        }

        let ranges: Vec<(usize, usize, &Entity)> = self
            .entities
            .iter()
            .filter(|entity| entity.length > 0)
            .map(|entity| {
                let start = utf16_to_byte(&self.text, entity.offset);
                let end = utf16_to_byte(&self.text, entity.offset + entity.length);
                (start, end, entity)
            })
            .filter(|(start, end, _)| start < end)
            .collect();

        let mut cuts = vec![0, self.text.len()];
        for (start, end, _) in &ranges {
            cuts.push(*start);
            cuts.push(*end);
        }
        cuts.retain(|cut| self.text.is_char_boundary(*cut));
        cuts.sort_unstable();
        cuts.dedup();

        let mut spans: Vec<Span> = Vec::new();
        for pair in cuts.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            let mut style = SpanStyle::default();
            for (from, to, entity) in &ranges {
                if *from <= start && end <= *to {
                    style.apply(entity.kind);
                    if entity.kind == EntityKind::TextUrl {
                        style.link = entity.url.clone();
                    }
                }
            }
            let text = self.text[start..end].to_string();
            match spans.last_mut() {
                Some(last) if last.style == style => last.text.push_str(&text),
                _ => spans.push(Span { text, style }),
            }
        }
        spans
    }
}

/// The byte index of the UTF-16 offset `offset` in `text`.
///
/// An offset in the middle of a surrogate pair, or past the end, gives the
/// start of the character (or the end of the text).
pub fn utf16_to_byte(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (index, ch) in text.char_indices() {
        let next = units + ch.len_utf16();
        if next > offset {
            return index;
        }
        units = next;
    }
    text.len()
}

/// The UTF-16 offset of the byte index `byte` in `text`.
pub fn byte_to_utf16(text: &str, byte: usize) -> usize {
    text[..byte].chars().map(char::len_utf16).sum()
}

/// The initials of a title: the first letter of its first two words.
pub fn initials(title: &str) -> String {
    let mut out = String::new();
    for word in title.split_whitespace().take(2) {
        if let Some(ch) = word.chars().next() {
            out.extend(ch.to_uppercase());
        }
    }
    if out.is_empty() {
        out.push('?');
    }
    out
}
