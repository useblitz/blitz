//! A single theme supplies all surfaces, text and ANSI colors.
use serde::Deserialize;

/// An opaque sRGB color, stored as 0xRRGGBB.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(try_from = "String")]
pub struct Color(pub u32);

impl TryFrom<String> for Color {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let hex = value
            .strip_prefix('#')
            .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or("expected #RRGGBB")?;
        u32::from_str_radix(hex, 16)
            .map(Self)
            .map_err(|_| "invalid RGB color")
    }
}

/// Ui colors in the theme manifest.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Ui {
    /// Background color.
    pub background: Color,
    /// Foreground color.
    pub foreground: Color,
    /// Active text color.
    pub active_text: Color,
    /// Muted color.
    pub muted: Color,
    /// Border color.
    pub border: Color,
    /// Hover color.
    pub hover: Color,
    /// Active color.
    pub active: Color,
    /// Accent color.
    pub accent: Color,
    /// Danger color.
    pub danger: Color,
    /// Warning color.
    pub warning: Color,
}

/// Terminal colors in the theme manifest.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Terminal {
    /// Foreground color.
    pub foreground: Color,
    /// Cursor color.
    pub cursor: Color,
    /// Black color.
    pub black: Color,
    /// White color.
    pub white: Color,
}

/// Syntax colors in the theme manifest.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Syntax {
    /// Keyword color.
    pub keyword: Color,
    /// String color.
    pub string: Color,
    /// Function color.
    pub function: Color,
    /// Variable color.
    pub variable: Color,
    /// Constant color.
    pub constant: Color,
    /// Type name color.
    pub type_name: Color,
    /// Comment color.
    pub comment: Color,
}

/// Bright colors in the theme manifest.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Bright {
    /// Red color.
    pub red: Color,
    /// Green color.
    pub green: Color,
    /// Yellow color.
    pub yellow: Color,
    /// Blue color.
    pub blue: Color,
    /// Magenta color.
    pub magenta: Color,
    /// Cyan color.
    pub cyan: Color,
    /// White color.
    pub white: Color,
}

/// All groups are required so switching themes never mixes palettes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    /// Window and controls.
    pub ui: Ui,
    /// Terminal defaults and neutral ANSI colors.
    pub terminal: Terminal,
    /// Syntax roles shared with the ANSI palette.
    pub syntax: Syntax,
    /// High-intensity ANSI colors.
    pub bright: Bright,
}

impl Theme {
    /// ANSI slots in SGR order. Bright black shares the comment color.
    pub fn ansi(&self) -> [Color; 16] {
        let s = self.syntax;
        let b = self.bright;
        [
            self.terminal.black,
            s.keyword,
            s.string,
            s.function,
            s.variable,
            s.constant,
            s.type_name,
            self.terminal.white,
            s.comment,
            b.red,
            b.green,
            b.yellow,
            b.blue,
            b.magenta,
            b.cyan,
            b.white,
        ]
    }
}
