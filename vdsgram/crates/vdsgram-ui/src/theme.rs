//! Colours and the two themes of the application.

use std::fmt;

/// A colour with eight bits per channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const TRANSPARENT: Color = Color::rgba(0, 0, 0, 0);
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const WHITE: Color = Color::rgb(255, 255, 255);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Color { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Color { r, g, b, a }
    }

    /// `0xRRGGBB`.
    pub const fn hex(value: u32) -> Self {
        Color::rgb((value >> 16) as u8, (value >> 8) as u8, value as u8)
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Color { a, ..self }
    }

    /// `#rrggbb`, or `#rrggbbaa` when the colour is translucent.
    pub fn hex_string(self) -> String {
        if self.a == 255 {
            format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
        } else {
            format!("#{:02x}{:02x}{:02x}{:02x}", self.r, self.g, self.b, self.a)
        }
    }

    /// Parses `#rgb`, `#rrggbb` and `#rrggbbaa`.
    pub fn parse(text: &str) -> Option<Color> {
        let hex = text.strip_prefix('#')?;
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let digit = |at: usize| u8::from_str_radix(&hex[at..at + 1], 16).ok();
        let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
        match hex.len() {
            3 => Some(Color::rgb(digit(0)? * 17, digit(1)? * 17, digit(2)? * 17)),
            6 => Some(Color::rgb(byte(0)?, byte(2)?, byte(4)?)),
            8 => Some(Color::rgba(byte(0)?, byte(2)?, byte(4)?, byte(6)?)),
            _ => None,
        }
    }

    /// Relative luminance in `0..=1`.
    pub fn luminance(self) -> f32 {
        let channel = |value: u8| {
            let value = value as f32 / 255.0;
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(self.r) + 0.7152 * channel(self.g) + 0.0722 * channel(self.b)
    }

    /// Black or white, whichever is easier to read on this colour.
    pub fn contrast_text(self) -> Color {
        if self.luminance() > 0.36 {
            Color::BLACK
        } else {
            Color::WHITE
        }
    }
}

impl fmt::Display for Color {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.hex_string())
    }
}

/// The colours of one appearance.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: &'static str,
    pub dark: bool,
    pub background: Color,
    pub surface: Color,
    pub surface_alt: Color,
    pub primary: Color,
    pub on_primary: Color,
    pub text: Color,
    pub text_secondary: Color,
    pub divider: Color,
    pub bubble_out: Color,
    pub bubble_in: Color,
    pub on_bubble_out: Color,
    pub on_bubble_in: Color,
    pub danger: Color,
    pub unread: Color,
    pub online: Color,
    pub link: Color,
}

impl Theme {
    pub fn light() -> Self {
        Theme {
            name: "light",
            dark: false,
            background: Color::hex(0xf4f4f5),
            surface: Color::hex(0xffffff),
            surface_alt: Color::hex(0xeceef2),
            primary: Color::hex(0x3390ec),
            on_primary: Color::hex(0xffffff),
            text: Color::hex(0x000000),
            text_secondary: Color::hex(0x707579),
            divider: Color::hex(0xdadce0),
            bubble_out: Color::hex(0xeeffde),
            bubble_in: Color::hex(0xffffff),
            on_bubble_out: Color::hex(0x111827),
            on_bubble_in: Color::hex(0x111827),
            danger: Color::hex(0xe53935),
            unread: Color::hex(0x2f80ed),
            online: Color::hex(0x34c759),
            link: Color::hex(0x2f80ed),
        }
    }

    pub fn dark() -> Self {
        Theme {
            name: "dark",
            dark: true,
            background: Color::hex(0x0f1720),
            surface: Color::hex(0x17212b),
            surface_alt: Color::hex(0x202b36),
            primary: Color::hex(0x8774e1),
            on_primary: Color::hex(0xffffff),
            text: Color::hex(0xffffff),
            text_secondary: Color::hex(0xaaa9ad),
            divider: Color::hex(0x2a2a2e),
            bubble_out: Color::hex(0x8774e1),
            bubble_in: Color::hex(0x182533),
            on_bubble_out: Color::hex(0xffffff),
            on_bubble_in: Color::hex(0xe6edf3),
            danger: Color::hex(0xff6b6b),
            unread: Color::hex(0x8774e1),
            online: Color::hex(0x4cd964),
            link: Color::hex(0x7cc4ff),
        }
    }

    pub fn by_name(name: &str) -> Option<Theme> {
        match name {
            "light" => Some(Theme::light()),
            "dark" => Some(Theme::dark()),
            _ => None,
        }
    }
}

/// A stable colour for the avatar of `title`.
pub fn avatar_color(title: &str) -> Color {
    const PALETTE: [u32; 8] = [
        0xe17076, 0x7bc862, 0xe5ae47, 0x65aadd, 0xa695e7, 0xee7aae, 0x6ec9cb, 0xf08a5d,
    ];
    // FNV-1a: the same title always gets the same colour, on every device.
    let mut hash: u32 = 0x811c_9dc5;
    for byte in title.as_bytes() {
        hash ^= *byte as u32;
        hash = hash.wrapping_mul(0x0100_0193);
    }
    Color::hex(PALETTE[(hash % PALETTE.len() as u32) as usize])
}
