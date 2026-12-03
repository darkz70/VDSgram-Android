//! The view tree as a web page.
//!
//! Every node becomes an element with inline styles, every action a
//! `data-action` attribute. A small script posts the actions back to the
//! server, which is the only thing the page needs to be interactive.

use vdsgram_ui::node::{Align, Edges, FontWeight, Justify, Node, Size, Style};
use vdsgram_ui::protocol::action_to_json;
use vdsgram_ui::text::{self, Span};
use vdsgram_ui::{view, AppState, Screen};

/// Makes text safe for HTML.
pub fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            ch => out.push(ch),
        }
    }
    out
}

fn size_css(size: Size, property: &str, minimum: &str) -> Option<String> {
    match size {
        Size::Auto => None,
        Size::Px(value) => Some(format!("{}:{}px;", property, value)),
        Size::Percent(value) => Some(format!("{}:{}%;", property, value)),
        Size::Flex(weight) => Some(format!("flex:{} 1 0;{}:0;", weight, minimum)),
    }
}

/// The inline style of a node.
pub fn style_to_css(style: &Style) -> String {
    let mut css = String::new();
    if let Some(part) = size_css(style.width, "width", "min-width") {
        css.push_str(&part);
    }
    if let Some(part) = size_css(style.height, "height", "min-height") {
        css.push_str(&part);
    }
    if style.padding != Edges::ZERO {
        css.push_str(&format!(
            "padding:{}px {}px {}px {}px;",
            style.padding.top, style.padding.right, style.padding.bottom, style.padding.left
        ));
    }
    if style.margin != Edges::ZERO {
        css.push_str(&format!(
            "margin:{}px {}px {}px {}px;",
            style.margin.top, style.margin.right, style.margin.bottom, style.margin.left
        ));
    }
    if let Some(color) = style.background {
        css.push_str(&format!("background:{};", color.hex_string()));
    }
    if let Some(color) = style.foreground {
        css.push_str(&format!("color:{};", color.hex_string()));
    }
    css.push_str(&format!("font-size:{}px;", style.font_size));
    match style.weight {
        FontWeight::Regular => {}
        FontWeight::Medium => css.push_str("font-weight:500;"),
        FontWeight::Bold => css.push_str("font-weight:700;"),
    }
    if style.italic {
        css.push_str("font-style:italic;");
    }
    if style.underline {
        css.push_str("text-decoration:underline;");
    }
    match style.align {
        Align::Start => {}
        Align::Center => css.push_str("align-items:center;"),
        Align::End => css.push_str("align-items:flex-end;"),
        Align::Stretch => css.push_str("align-items:stretch;"),
    }
    match style.justify {
        Justify::Start => {}
        Justify::Center => css.push_str("justify-content:center;"),
        Justify::End => css.push_str("justify-content:flex-end;"),
        Justify::SpaceBetween => css.push_str("justify-content:space-between;"),
    }
    if style.radius > 0.0 {
        css.push_str(&format!("border-radius:{}px;", style.radius));
    }
    if let Some(lines) = style.max_lines {
        css.push_str(&format!(
            "display:-webkit-box;-webkit-box-orient:vertical;-webkit-line-clamp:{};overflow:hidden;",
            lines
        ));
    }
    if style.gap > 0.0 {
        css.push_str(&format!("gap:{}px;", style.gap));
    }
    css
}

fn spans_html(spans: &[Span]) -> String {
    let mut out = String::new();
    for span in spans {
        let style = &span.style;
        let mut css = String::new();
        if style.bold {
            css.push_str("font-weight:700;");
        }
        if style.italic {
            css.push_str("font-style:italic;");
        }
        if style.underline {
            css.push_str("text-decoration:underline;");
        }
        if style.strike {
            css.push_str("text-decoration:line-through;");
        }
        if style.code || style.pre {
            css.push_str(
                "font-family:ui-monospace,monospace;background:rgba(127,127,127,.18);border-radius:4px;padding:0 3px;",
            );
        }
        if style.spoiler {
            css.push_str("background:currentColor;color:transparent;");
        }
        if style.blockquote {
            css.push_str("border-left:3px solid currentColor;padding-left:6px;display:block;");
        }
        if style.mention {
            css.push_str("color:#2f80ed;");
        }
        let body = escape(&span.text);
        match &style.link {
            Some(url) => out.push_str(&format!(
                "<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\" style=\"{}\">{}</a>",
                escape(url),
                escape(&css),
                body
            )),
            None => out.push_str(&format!("<span style=\"{}\">{}</span>", escape(&css), body)),
        }
    }
    out
}

fn children_html(children: &[Node]) -> String {
    children.iter().map(node_to_html).collect()
}

fn action_attribute(action: &vdsgram_ui::Action) -> String {
    escape(&action_to_json(action).to_string())
}

/// One node as HTML.
pub fn node_to_html(node: &Node) -> String {
    match node {
        Node::Column { style, children } => format!(
            "<div class=\"column\" style=\"{}\">{}</div>",
            escape(&style_to_css(style)),
            children_html(children)
        ),
        Node::Row { style, children } => format!(
            "<div class=\"row\" style=\"{}\">{}</div>",
            escape(&style_to_css(style)),
            children_html(children)
        ),
        Node::List { style, children } => format!(
            "<div class=\"list\" style=\"{}\">{}</div>",
            escape(&style_to_css(style)),
            children_html(children)
        ),
        Node::Text { style, spans } => {
            let mut css = style_to_css(style);
            match style.align {
                Align::Center => css.push_str("text-align:center;"),
                Align::End => css.push_str("text-align:right;"),
                _ => {}
            }
            format!(
                "<div class=\"text\" style=\"{}\">{}</div>",
                escape(&css),
                spans_html(spans)
            )
        }
        Node::Avatar { style, title, color, online } => {
            let mut css = style_to_css(style);
            css.push_str(&format!(
                "background:{};color:{};",
                color.hex_string(),
                color.contrast_text().hex_string()
            ));
            let dot = if *online == Some(true) { "<span class=\"dot\"></span>" } else { "" };
            format!(
                "<div class=\"avatar\" style=\"{}\">{}{}</div>",
                escape(&css),
                escape(&text::initials(title)),
                dot
            )
        }
        Node::Badge { style, text } => format!(
            "<span class=\"badge\" style=\"{}\">{}</span>",
            escape(&style_to_css(style)),
            escape(text)
        ),
        Node::Button { style, label, action, enabled } => format!(
            "<button style=\"{}\" data-action=\"{}\"{}>{}</button>",
            escape(&style_to_css(style)),
            action_attribute(action),
            if *enabled { "" } else { " disabled" },
            escape(label)
        ),
        Node::Input { style, id, value, placeholder, secure, multiline } => {
            let css = escape(&style_to_css(style));
            if *multiline {
                format!(
                    "<textarea rows=\"1\" style=\"{}\" data-input=\"{}\" placeholder=\"{}\">{}</textarea>",
                    css,
                    escape(id),
                    escape(placeholder),
                    escape(value)
                )
            } else {
                format!(
                    "<input type=\"{}\" style=\"{}\" data-input=\"{}\" placeholder=\"{}\" value=\"{}\">",
                    if *secure { "password" } else { "text" },
                    css,
                    escape(id),
                    escape(placeholder),
                    escape(value)
                )
            }
        }
        Node::Image { style, url, label } => format!(
            "<img style=\"{}\" src=\"{}\" alt=\"{}\">",
            escape(&style_to_css(style)),
            escape(url),
            escape(label)
        ),
        Node::Divider { style } => {
            format!("<hr style=\"{}\">", escape(&style_to_css(style)))
        }
        Node::Spacer { size } => {
            format!("<div style=\"height:{}px;flex:none\"></div>", size)
        }
        Node::Tap { action, child } => format!(
            "<div class=\"tap\" data-action=\"{}\">{}</div>",
            action_attribute(action),
            node_to_html(child)
        ),
    }
}

const CSS: &str = "\
* { box-sizing: border-box; }
html, body { margin: 0; height: 100%; background: #1c1f26; font-family: system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif; }
.phone { width: 390px; height: 780px; margin: 24px auto; border-radius: 28px; overflow: hidden; box-shadow: 0 20px 60px rgba(0,0,0,.45); display: flex; }
.phone > .column { flex: 1; min-width: 0; }
.column { display: flex; flex-direction: column; min-width: 0; }
.row { display: flex; flex-direction: row; min-width: 0; }
.list { display: flex; flex-direction: column; overflow-y: auto; min-height: 0; }
.text { white-space: pre-wrap; overflow-wrap: anywhere; }
.avatar { display: flex; align-items: center; justify-content: center; border-radius: 50%; font-weight: 700; flex: none; position: relative; }
.avatar .dot { position: absolute; right: -1px; bottom: -1px; width: 12px; height: 12px; border-radius: 50%; background: #34c759; border: 2px solid #fff; }
.badge { display: inline-flex; align-items: center; justify-content: center; flex: none; }
button { font: inherit; border: 0; cursor: pointer; }
button:disabled { opacity: .5; cursor: default; }
input, textarea { font: inherit; border: 0; outline: 0; width: 100%; resize: none; }
.tap { cursor: pointer; }
.tap:hover { filter: brightness(.97); }
";

const SCRIPT: &str = "\
const send = (action) => fetch('/action', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(action) });
const reload = () => {
  const el = document.activeElement;
  if (el && el.dataset && el.dataset.input) sessionStorage.setItem('focus', el.dataset.input);
  location.reload();
};
document.addEventListener('click', (event) => {
  const el = event.target.closest('[data-action]');
  if (!el || el.disabled) return;
  event.preventDefault();
  send(JSON.parse(el.dataset.action)).then(reload);
});
document.addEventListener('input', (event) => {
  const el = event.target.closest('[data-input]');
  if (el) send({ type: 'input_changed', id: el.dataset.input, value: el.value });
});
document.addEventListener('keydown', (event) => {
  if (event.key !== 'Enter' || event.shiftKey) return;
  const el = event.target.closest('[data-input]');
  if (!el) return;
  event.preventDefault();
  const peer = document.querySelector('meta[name=\"vdsgram-peer\"]').content;
  if (el.dataset.input === 'composer' && peer) send({ type: 'send_message', peer: peer }).then(reload);
});
addEventListener('load', () => {
  const id = sessionStorage.getItem('focus');
  const el = id && document.querySelector('[data-input=\"' + id + '\"]');
  if (el) { el.focus(); el.selectionStart = el.value.length; }
});
";

fn document(body: &str, title: &str, peer: &str) -> String {
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
         <meta name=\"vdsgram-peer\" content=\"{}\">\n<title>{}</title>\n<style>\n{}</style>\n\
         </head>\n<body>\n<div class=\"phone\">{}</div>\n<script>\n{}</script>\n</body>\n</html>\n",
        escape(peer),
        escape(title),
        CSS,
        body,
        SCRIPT
    )
}

/// A whole page for a view tree.
pub fn render_html(node: &Node, title: &str) -> String {
    document(&node_to_html(node), title, "")
}

/// The page of an application state.
pub fn render_page(state: &AppState) -> String {
    let peer = match state.screen {
        Screen::Chat { peer } => peer.to_string(),
        _ => String::new(),
    };
    document(&node_to_html(&view(state)), "VDSgram preview", &peer)
}
