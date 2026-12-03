//! A text renderer for the view tree, used by the terminal client and by
//! the tests.
//!
//! Sizes are in density independent pixels; one character is eight of them,
//! which is roughly what a terminal cell looks like on a phone.

use crate::node::{Align, FontWeight, Node, Size, Style};
use crate::text::{initials, Span, SpanStyle};
use crate::theme::Color;

/// How many density independent pixels one character is wide.
pub const DP_PER_CHAR: f32 = 8.0;

/// How the text renderer draws.
#[derive(Clone, Debug)]
pub struct TextOptions {
    /// The width of the screen in characters.
    pub width: usize,
    /// Whether to emit ANSI colours.
    pub colors: bool,
}

impl Default for TextOptions {
    fn default() -> Self {
        TextOptions { width: 80, colors: false }
    }
}

#[derive(Clone, Debug, Default)]
struct Segment {
    text: String,
    /// The escape sequence that opens the segment.
    ansi: String,
}

#[derive(Clone, Debug, Default)]
struct Block {
    lines: Vec<Vec<Segment>>,
    width: usize,
}

fn cells(value: f32) -> usize {
    (value / DP_PER_CHAR).round().max(0.0) as usize
}

fn segment(text: &str, ansi: &str) -> Segment {
    Segment { text: text.to_string(), ansi: ansi.to_string() }
}

/// Pads a line to `width` or cuts it there.
fn fit_line(line: &mut Vec<Segment>, width: usize) {
    let mut seen = 0;
    let mut keep = 0;
    for (index, segment) in line.iter_mut().enumerate() {
        let count = segment.text.chars().count();
        if seen + count > width {
            let room = width - seen;
            segment.text = segment.text.chars().take(room).collect();
            seen = width;
            keep = index + 1;
            break;
        }
        seen += count;
        keep = index + 1;
    }
    line.truncate(keep);
    if seen < width {
        line.push(segment(&" ".repeat(width - seen), ""));
    }
}

fn width_of(style: &Style, natural: usize, avail: usize) -> usize {
    let size = match style.width {
        Size::Auto => natural,
        Size::Px(value) => cells(value),
        Size::Percent(percent) => (avail as f32 * percent / 100.0).round().max(0.0) as usize,
        Size::Flex(_) => avail,
    };
    size.min(avail)
}

#[allow(clippy::too_many_arguments)]
fn ansi(
    foreground: Option<Color>,
    background: Option<Color>,
    style: &SpanStyle,
    weight: FontWeight,
    italic: bool,
    underline: bool,
    colors: bool,
) -> String {
    if !colors {
        return String::new();
    }
    let mut codes: Vec<String> = Vec::new();
    if style.bold || weight == FontWeight::Bold {
        codes.push("1".to_string());
    }
    if style.italic || italic {
        codes.push("3".to_string());
    }
    if style.underline || underline || style.link.is_some() {
        codes.push("4".to_string());
    }
    if style.strike {
        codes.push("9".to_string());
    }
    if style.spoiler {
        codes.push("8".to_string());
    }
    if style.code || style.pre {
        codes.push("7".to_string());
    }
    if let Some(color) = foreground {
        codes.push(format!("38;2;{};{};{}", color.r, color.g, color.b));
    }
    if let Some(color) = background {
        codes.push(format!("48;2;{};{};{}", color.r, color.g, color.b));
    }
    if codes.is_empty() {
        String::new()
    } else {
        format!("\x1b[{}m", codes.join(";"))
    }
}

fn node_ansi(style: &Style, options: &TextOptions) -> String {
    ansi(
        style.foreground,
        style.background,
        &SpanStyle::default(),
        style.weight,
        style.italic,
        style.underline,
        options.colors,
    )
}

fn dim(options: &TextOptions) -> String {
    if options.colors {
        "\x1b[2m".to_string()
    } else {
        String::new()
    }
}

// ---------------------------------------------------------------------------
// Text
// ---------------------------------------------------------------------------

fn push_word(
    line: &mut Vec<(char, String)>,
    word: &mut Vec<(char, String)>,
    lines: &mut Vec<Vec<(char, String)>>,
    width: usize,
) {
    if word.is_empty() {
        return;
    }
    if !line.is_empty() && line.len() + word.len() > width {
        lines.push(std::mem::take(line));
    }
    line.append(word);
}

/// Breaks styled characters into lines of at most `width` characters.
fn wrap(chars: &[(char, String)], width: usize) -> Vec<Vec<(char, String)>> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut line: Vec<(char, String)> = Vec::new();
    let mut word: Vec<(char, String)> = Vec::new();
    for (ch, style) in chars {
        match *ch {
            '\n' => {
                push_word(&mut line, &mut word, &mut lines, width);
                lines.push(std::mem::take(&mut line));
            }
            '\r' => {}
            ' ' => {
                push_word(&mut line, &mut word, &mut lines, width);
                if line.len() < width {
                    line.push((*ch, style.clone()));
                }
            }
            _ => {
                word.push((*ch, style.clone()));
                if word.len() >= width {
                    // A word that does not fit a line is cut.
                    push_word(&mut line, &mut word, &mut lines, width);
                    if line.len() >= width {
                        lines.push(std::mem::take(&mut line));
                    }
                }
            }
        }
    }
    push_word(&mut line, &mut word, &mut lines, width);
    // A text that ends exactly at a line boundary has no trailing line.
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

fn to_segments(line: &[(char, String)]) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    for (ch, prefix) in line {
        match out.last_mut() {
            Some(last) if last.ansi == *prefix => last.text.push(*ch),
            _ => out.push(segment(&ch.to_string(), prefix)),
        }
    }
    out
}

fn text_block(spans: &[Span], style: &Style, avail: usize, options: &TextOptions) -> Block {
    let pad_h = cells(style.padding.horizontal());
    let left = cells(style.padding.left);
    // Text wraps at the width of its own node, not at the width that is
    // available around it.
    let target = match style.width {
        Size::Auto => avail,
        _ => width_of(style, avail, avail),
    };
    let inner = target.saturating_sub(pad_h).max(1);
    let mut chars: Vec<(char, String)> = Vec::new();
    for span in spans {
        let prefix = ansi(
            style.foreground,
            style.background,
            &span.style,
            style.weight,
            style.italic,
            style.underline,
            options.colors,
        );
        for ch in span.text.chars() {
            chars.push((ch, prefix.clone()));
        }
    }
    let mut lines = wrap(&chars, inner);
    if let Some(max) = style.max_lines {
        if lines.len() > max {
            lines.truncate(max);
            if let Some(last) = lines.last_mut() {
                if last.len() >= inner {
                    last.pop();
                }
                last.push(('…', String::new()));
            }
        }
    }
    let natural = lines.iter().map(|line| line.len()).max().unwrap_or(0) + pad_h;
    let width = width_of(style, natural, avail);
    let mut out: Vec<Vec<Segment>> = Vec::new();
    for _ in 0..cells(style.padding.top) {
        out.push(Vec::new());
    }
    for line in &lines {
        let mut segments = vec![segment(&" ".repeat(left), "")];
        segments.extend(to_segments(line));
        segments.push(segment(&" ".repeat(pad_h.saturating_sub(left)), ""));
        out.push(segments);
    }
    for _ in 0..cells(style.padding.bottom) {
        out.push(Vec::new());
    }
    let mut block = Block { lines: out, width };
    for line in &mut block.lines {
        fit_line(line, width);
    }
    block
}

/// A node that is always one line: buttons, badges, inputs.
fn line_block(text: &str, prefix: &str, style: &Style, avail: usize) -> Block {
    let pad_h = cells(style.padding.horizontal());
    let left = cells(style.padding.left);
    let natural = text.chars().count() + pad_h;
    let width = width_of(style, natural, avail);
    let shown: String = text.chars().take(width.saturating_sub(left)).collect();
    let right = width.saturating_sub(left + shown.chars().count());
    let line = vec![
        segment(&" ".repeat(left), ""),
        segment(&shown, prefix),
        segment(&" ".repeat(right), ""),
    ];
    let mut block = Block { lines: vec![line], width };
    fit_line(&mut block.lines[0], width);
    block
}

// ---------------------------------------------------------------------------
// Layout
// ---------------------------------------------------------------------------

fn natural_width(node: &Node, avail: usize, options: &TextOptions) -> usize {
    match node {
        Node::Text { style, spans } => {
            let longest = spans
                .iter()
                .flat_map(|span| span.text.split('\n'))
                .map(|line| line.chars().count())
                .max()
                .unwrap_or(0);
            (longest + cells(style.padding.horizontal())).min(avail)
        }
        Node::Tap { child, .. } => natural_width(child, avail, options),
        _ => layout(node, avail, options).width,
    }
}

fn column_block(style: &Style, children: &[Node], avail: usize, options: &TextOptions) -> Block {
    let pad_h = cells(style.padding.horizontal());
    let left = cells(style.padding.left);
    let target = match style.width {
        Size::Auto => avail,
        _ => width_of(style, avail, avail),
    };
    let inner = target.saturating_sub(pad_h).max(1);
    let blocks: Vec<Block> = children.iter().map(|child| layout(child, inner, options)).collect();
    let natural = blocks.iter().map(|block| block.width).max().unwrap_or(0) + pad_h;
    let width = width_of(style, natural, avail);
    let inner = width.saturating_sub(pad_h);
    let gap_lines = cells(style.gap);
    let mut lines: Vec<Vec<Segment>> = Vec::new();
    for _ in 0..cells(style.padding.top) {
        lines.push(Vec::new());
    }
    for (index, mut block) in blocks.into_iter().enumerate() {
        if index > 0 {
            for _ in 0..gap_lines {
                lines.push(Vec::new());
            }
        }
        let indent = match style.align {
            Align::Center => inner.saturating_sub(block.width) / 2,
            Align::End => inner.saturating_sub(block.width),
            _ => 0,
        };
        for mut line in block.lines.drain(..) {
            let mut out = vec![segment(&" ".repeat(left + indent), "")];
            out.append(&mut line);
            lines.push(out);
        }
    }
    for _ in 0..cells(style.padding.bottom) {
        lines.push(Vec::new());
    }
    let mut block = Block { lines, width };
    for line in &mut block.lines {
        fit_line(line, width);
    }
    block
}

fn row_block(style: &Style, children: &[Node], avail: usize, options: &TextOptions) -> Block {
    let pad_h = cells(style.padding.horizontal());
    let left = cells(style.padding.left);
    let target = match style.width {
        Size::Auto => avail,
        _ => width_of(style, avail, avail),
    };
    let inner = target.saturating_sub(pad_h).max(1);
    let gap = cells(style.gap);
    let gaps = gap * children.len().saturating_sub(1);

    // Everything that does not stretch is measured first; what is left
    // goes to the flexible children.
    let mut fixed = 0;
    let mut flex_total = 0.0f32;
    for child in children {
        match child.style().map(|style| style.width) {
            Some(Size::Flex(weight)) => flex_total += weight.max(0.0),
            _ => fixed += natural_width(child, inner, options),
        }
    }
    let free = inner.saturating_sub(fixed + gaps);

    let mut blocks: Vec<Block> = Vec::new();
    let mut used_flex = 0.0f32;
    let mut given = 0usize;
    let mut total = 0usize;
    for child in children {
        let allotted = match child.style().map(|style| style.width) {
            Some(Size::Flex(weight)) if flex_total > 0.0 => {
                used_flex += weight.max(0.0);
                let share = (free as f32 * used_flex / flex_total).round().max(0.0) as usize;
                let width = share.saturating_sub(given).max(1);
                given += width;
                width
            }
            _ => natural_width(child, inner, options).min(inner),
        };
        let mut block = layout(child, allotted, options);
        for line in &mut block.lines {
            fit_line(line, allotted);
        }
        block.width = allotted;
        total += allotted;
        blocks.push(block);
    }

    let height = blocks.iter().map(|block| block.lines.len()).max().unwrap_or(0);
    let mut lines: Vec<Vec<Segment>> = Vec::new();
    for _ in 0..cells(style.padding.top) {
        lines.push(Vec::new());
    }
    for row in 0..height {
        let mut line = vec![segment(&" ".repeat(left), "")];
        for (index, block) in blocks.iter().enumerate() {
            if index > 0 && gap > 0 {
                line.push(segment(&" ".repeat(gap), ""));
            }
            let offset = match style.align {
                Align::Center => (height - block.lines.len()) / 2,
                Align::End => height - block.lines.len(),
                _ => 0,
            };
            if row >= offset && row - offset < block.lines.len() {
                line.extend(block.lines[row - offset].iter().cloned());
            } else {
                line.push(segment(&" ".repeat(block.width), ""));
            }
        }
        line.push(segment(&" ".repeat(pad_h.saturating_sub(left)), ""));
        lines.push(line);
    }
    for _ in 0..cells(style.padding.bottom) {
        lines.push(Vec::new());
    }
    let width = (total + gaps + pad_h).min(avail);
    let mut block = Block { lines, width };
    for line in &mut block.lines {
        fit_line(line, width);
    }
    block
}

fn layout(node: &Node, avail: usize, options: &TextOptions) -> Block {
    let avail = avail.max(1);
    match node {
        Node::Text { style, spans } => text_block(spans, style, avail, options),
        Node::Avatar { style, title, color, online } => {
            let label = format!(" {} ", initials(title));
            let prefix = ansi(
                Some(color.contrast_text()),
                Some(*color),
                &SpanStyle::default(),
                FontWeight::Bold,
                false,
                false,
                options.colors,
            );
            let mut block = line_block(&label, &prefix, style, avail);
            if *online == Some(true) {
                let dot = ansi(
                    Some(Color::hex(0x34c759)),
                    None,
                    &SpanStyle::default(),
                    FontWeight::Regular,
                    false,
                    false,
                    options.colors,
                );
                block.lines[0].push(segment("●", &dot));
                block.width += 1;
            }
            block
        }
        Node::Badge { style, text } => {
            line_block(&format!("[{}]", text), &node_ansi(style, options), style, avail)
        }
        Node::Button { style, label, enabled, .. } => {
            let prefix = if *enabled { node_ansi(style, options) } else { dim(options) };
            line_block(&format!("[{}]", label), &prefix, style, avail)
        }
        Node::Input { style, value, placeholder, .. } => {
            let (text, prefix) = if value.is_empty() {
                // A labelled field has no placeholder; the caret stays visible.
                (format!("{}▏", placeholder), dim(options))
            } else {
                (format!("{}▏", value.replace('\n', " ")), node_ansi(style, options))
            };
            line_block(&text, &prefix, style, avail)
        }
        Node::Image { style, label, .. } => {
            line_block(&format!("[{}]", label), &dim(options), style, avail)
        }
        Node::Divider { style } => {
            let width = width_of(style, avail, avail);
            let mut block = Block {
                lines: vec![vec![segment(&"─".repeat(width), &node_ansi(style, options))]],
                width,
            };
            fit_line(&mut block.lines[0], width);
            block
        }
        Node::Spacer { size } => {
            let count = if *size <= 0.0 { 0 } else { cells(*size).max(1) };
            Block { lines: vec![Vec::new(); count], width: 0 }
        }
        Node::Tap { child, .. } => layout(child, avail, options),
        Node::Column { style, children } | Node::List { style, children } => {
            column_block(style, children, avail, options)
        }
        Node::Row { style, children } => row_block(style, children, avail, options),
    }
}

/// Draws a view tree as text. Every line is at most `options.width`
/// characters wide and ends with a line break.
pub fn render_text(node: &Node, options: &TextOptions) -> String {
    let block = layout(node, options.width.max(1), options);
    let mut out = String::new();
    for line in &block.lines {
        let mut text = String::new();
        for segment in line {
            if segment.ansi.is_empty() {
                text.push_str(&segment.text);
            } else {
                text.push_str(&segment.ansi);
                text.push_str(&segment.text);
                text.push_str("\x1b[0m");
            }
        }
        out.push_str(text.trim_end());
        out.push('\n');
    }
    while out.ends_with("\n\n") {
        out.pop();
    }
    out
}
