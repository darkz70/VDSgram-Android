//! The view tree: a platform independent description of a screen.
//!
//! A platform renders the tree with its own widgets. Nothing here knows
//! about Android views, terminals or HTML, which is what lets the same
//! screen be drawn by all three.

use crate::event::Action;
use crate::text::Span;
use crate::theme::Color;

/// A size in density independent pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    /// As large as the content.
    Auto,
    /// An exact size.
    Px(f32),
    /// A share of the parent.
    Percent(f32),
    /// A share of what is left in the parent.
    Flex(f32),
}

impl Default for Size {
    fn default() -> Self {
        Size::Auto
    }
}

/// Four distances around a box.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edges {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Edges {
    pub const ZERO: Edges = Edges { left: 0.0, top: 0.0, right: 0.0, bottom: 0.0 };

    pub const fn all(value: f32) -> Self {
        Edges { left: value, top: value, right: value, bottom: value }
    }

    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Edges { left: horizontal, top: vertical, right: horizontal, bottom: vertical }
    }

    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

/// How children are placed on the cross axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

impl Default for Align {
    fn default() -> Self {
        Align::Start
    }
}

/// How children are placed on the main axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Justify {
    Start,
    Center,
    End,
    SpaceBetween,
}

impl Default for Justify {
    fn default() -> Self {
        Justify::Start
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FontWeight {
    Regular,
    Medium,
    Bold,
}

impl Default for FontWeight {
    fn default() -> Self {
        FontWeight::Regular
    }
}

/// How a node looks and where it sits.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    pub width: Size,
    pub height: Size,
    pub padding: Edges,
    pub margin: Edges,
    pub background: Option<Color>,
    pub foreground: Option<Color>,
    pub font_size: f32,
    pub weight: FontWeight,
    pub italic: bool,
    pub underline: bool,
    pub align: Align,
    pub justify: Justify,
    pub radius: f32,
    /// The most lines a text shows; the last one is cut with an ellipsis.
    pub max_lines: Option<usize>,
    /// The space between children.
    pub gap: f32,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            width: Size::Auto,
            height: Size::Auto,
            padding: Edges::ZERO,
            margin: Edges::ZERO,
            background: None,
            foreground: None,
            font_size: 16.0,
            weight: FontWeight::Regular,
            italic: false,
            underline: false,
            align: Align::Start,
            justify: Justify::Start,
            radius: 0.0,
            max_lines: None,
            gap: 0.0,
        }
    }
}

impl Style {
    pub fn width(mut self, size: Size) -> Self {
        self.width = size;
        self
    }

    pub fn height(mut self, size: Size) -> Self {
        self.height = size;
        self
    }

    pub fn flex(mut self, weight: f32) -> Self {
        self.width = Size::Flex(weight);
        self
    }

    pub fn padding(mut self, value: f32) -> Self {
        self.padding = Edges::all(value);
        self
    }

    pub fn padding_xy(mut self, horizontal: f32, vertical: f32) -> Self {
        self.padding = Edges::symmetric(horizontal, vertical);
        self
    }

    pub fn margin(mut self, value: f32) -> Self {
        self.margin = Edges::all(value);
        self
    }

    pub fn margin_xy(mut self, horizontal: f32, vertical: f32) -> Self {
        self.margin = Edges::symmetric(horizontal, vertical);
        self
    }

    pub fn background(mut self, color: Color) -> Self {
        self.background = Some(color);
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.foreground = Some(color);
        self
    }

    /// The font size.
    pub fn size(mut self, value: f32) -> Self {
        self.font_size = value;
        self
    }

    pub fn bold(mut self) -> Self {
        self.weight = FontWeight::Bold;
        self
    }

    pub fn italic(mut self) -> Self {
        self.italic = true;
        self
    }

    pub fn underline(mut self) -> Self {
        self.underline = true;
        self
    }

    pub fn align(mut self, align: Align) -> Self {
        self.align = align;
        self
    }

    pub fn justify(mut self, justify: Justify) -> Self {
        self.justify = justify;
        self
    }

    pub fn radius(mut self, value: f32) -> Self {
        self.radius = value;
        self
    }

    pub fn max_lines(mut self, lines: usize) -> Self {
        self.max_lines = Some(lines);
        self
    }

    pub fn gap(mut self, value: f32) -> Self {
        self.gap = value;
        self
    }
}

/// One element of a screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// Children below each other.
    Column { style: Style, children: Vec<Node> },
    /// Children next to each other.
    Row { style: Style, children: Vec<Node> },
    /// A scrollable column.
    List { style: Style, children: Vec<Node> },
    /// Formatted text.
    Text { style: Style, spans: Vec<Span> },
    /// The round picture of a chat or a user.
    Avatar { style: Style, title: String, color: Color, online: Option<bool> },
    /// A small counter, for unread messages.
    Badge { style: Style, text: String },
    /// A button with a label.
    Button { style: Style, label: String, action: Action, enabled: bool },
    /// A text field; `id` names the value in `Action::InputChanged`.
    Input { style: Style, id: String, value: String, placeholder: String, secure: bool, multiline: bool },
    /// A picture loaded from `url`.
    Image { style: Style, url: String, label: String },
    /// A horizontal line.
    Divider { style: Style },
    /// Empty space.
    Spacer { size: f32 },
    /// Anything that does something when it is tapped.
    Tap { action: Action, child: Box<Node> },
}

impl Node {
    pub fn column(children: Vec<Node>) -> Node {
        Node::Column { style: Style::default(), children }
    }

    pub fn row(children: Vec<Node>) -> Node {
        Node::Row { style: Style::default(), children }
    }

    pub fn list(children: Vec<Node>) -> Node {
        Node::List { style: Style::default(), children }
    }

    pub fn text(content: impl Into<String>) -> Node {
        Node::Text { style: Style::default(), spans: vec![Span::plain(content)] }
    }

    pub fn rich(spans: Vec<Span>) -> Node {
        Node::Text { style: Style::default(), spans }
    }

    pub fn button(label: impl Into<String>, action: Action, enabled: bool) -> Node {
        Node::Button { style: Style::default(), label: label.into(), action, enabled }
    }

    pub fn input(
        id: impl Into<String>,
        value: impl Into<String>,
        placeholder: impl Into<String>,
        multiline: bool,
    ) -> Node {
        Node::Input {
            style: Style::default(),
            id: id.into(),
            value: value.into(),
            placeholder: placeholder.into(),
            secure: false,
            multiline,
        }
    }

    pub fn badge(text: impl Into<String>) -> Node {
        Node::Badge { style: Style::default(), text: text.into() }
    }

    pub fn tap(action: Action, child: Node) -> Node {
        Node::Tap { action, child: Box::new(child) }
    }

    pub fn spacer(size: f32) -> Node {
        Node::Spacer { size }
    }

    pub fn divider() -> Node {
        Node::Divider { style: Style::default() }
    }

    /// The style of the node, if it has one.
    pub fn style(&self) -> Option<&Style> {
        match self {
            Node::Column { style, .. }
            | Node::Row { style, .. }
            | Node::List { style, .. }
            | Node::Text { style, .. }
            | Node::Avatar { style, .. }
            | Node::Badge { style, .. }
            | Node::Button { style, .. }
            | Node::Input { style, .. }
            | Node::Image { style, .. }
            | Node::Divider { style, .. } => Some(style),
            Node::Spacer { .. } | Node::Tap { .. } => None,
        }
    }

    /// Replaces the style of the node.
    pub fn with_style(mut self, new_style: Style) -> Node {
        match &mut self {
            Node::Column { style, .. }
            | Node::Row { style, .. }
            | Node::List { style, .. }
            | Node::Text { style, .. }
            | Node::Avatar { style, .. }
            | Node::Badge { style, .. }
            | Node::Button { style, .. }
            | Node::Input { style, .. }
            | Node::Image { style, .. }
            | Node::Divider { style, .. } => *style = new_style,
            Node::Spacer { .. } | Node::Tap { .. } => {}
        }
        self
    }
}
