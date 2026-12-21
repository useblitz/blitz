//! Every setting: its key, type, range, default and description.
//!
//! One table drives validation, defaults and the template written on first launch, so the three
//! cannot drift apart. After Element's core settings schema.

use std::fmt;

use crate::InvalidReason;

/// Edge smoothing for terminal glyphs only.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AntiAliasing {
    /// Smooth each color channel independently where supported.
    Subpixel,
    /// Smooth all channels equally.
    Grayscale,
}

/// Shape of the terminal cursor.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CursorStyle {
    /// A filled cell.
    #[default]
    Block,
    /// A line under the cell.
    Underline,
    /// A line before the cell.
    Bar,
}

/// How much an effect moves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Level {
    /// Nothing moves.
    Off,
    /// Short enough to stay out of the way.
    Subtle,
    /// Longer and easy to notice.
    Strong,
}

/// Where questions to a language model go.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AiMode {
    /// Nowhere: the feature is hidden and sends nothing.
    #[default]
    Off,
    /// A model from a plugin that Blitz downloads and runs on this computer.
    Builtin,
    /// A server of the user's own, such as Ollama, LM Studio or llama.cpp.
    Local,
    /// OpenRouter, with the user's key.
    OpenRouter,
}

/// How much reasoning a built-in thinking model may spend before answering.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum AiReasoning {
    /// Answer right away without hidden thinking tokens.
    Off,
    /// Brief thinking (256 tokens) for fast command answers.
    #[default]
    Low,
    /// Moderate thinking (512 tokens) for trickier questions.
    Medium,
    /// No token cap on thinking.
    High,
}

/// The names of each [`Level`], as settings spell them.
const LEVELS: &[&str] = &["off", "subtle", "strong"];

/// The effective settings. Every field holds a usable value.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The terminal grid.
    pub terminal: Terminal,
    /// The window chrome.
    pub ui: Ui,
    /// Optional command help from a language model.
    pub ai: Ai,
}

/// Settings for the terminal grid.
#[derive(Clone, Debug, PartialEq)]
pub struct Terminal {
    /// Ask before closing a shell with child processes.
    pub confirm_close: bool,
    /// Terminal font weight from 100 to 900.
    pub font_weight: f32,
    /// Extra pixels between terminal cells.
    pub letter_spacing: f32,
    /// Allow the terminal font to combine characters.
    pub ligatures: bool,
    /// Space on each side of a pane in pixels.
    pub padding_x: f32,
    /// Space above and below a pane in pixels.
    pub padding_y: f32,
    /// The font family. Whether it exists is checked by the frontend, which knows the fonts.
    pub font_family: String,
    /// Text size in pixels.
    pub font_size: f32,
    /// Line spacing as a multiple of the font size.
    pub line_height: f32,
    /// Families tried, in order, for characters the font lacks.
    pub font_fallbacks: Vec<String>,
    /// Shape of the cursor.
    pub cursor_style: CursorStyle,
    /// How to smooth terminal text.
    pub anti_aliasing: AntiAliasing,
    /// Show a compact Blitz logo, shell version and a tip when a terminal opens.
    pub banner: bool,
    /// Provide an `open` command in shells to open files in their default application.
    pub open_command: bool,
    /// Adapt `mkdir <dir>` in shells to also enter the created directory.
    pub mkdir_cd: bool,
    /// Apply bundled speed and resilience settings for common tools to new tabs,
    /// for variables the user has not already set.
    pub tool_rulesets: bool,
    /// Let full-screen programs replace the theme's background with their own.
    pub program_background: bool,
    /// Keep each tab's output when the window closes, encrypted, to show it on the next start.
    pub restore_history: bool,
    /// Search command and directory history in the Command Bar, and remember visited folders.
    pub history: bool,
    /// Allow programs to write to the system clipboard via OSC 52.
    pub clipboard_write: bool,
    /// Allow programs to read from the system clipboard via OSC 52.
    pub clipboard_read: bool,
    /// Local diagnostic detail at process startup.
    pub log_level: &'static str,
}

/// Settings for the window chrome.
#[derive(Clone, Debug, PartialEq)]
pub struct Ui {
    /// Choose the source for tabs without a manual name.
    pub tab_title: &'static str,
    /// Interface text size in pixels.
    pub font_size: f32,
    /// Maximum horizontal tab width in pixels.
    pub tab_width: f32,
    /// Height of a tab in either orientation.
    pub tab_height: f32,
    /// Reduce padding and reveal tabs near the top or left edge.
    pub compact: bool,
    /// Keep Blitz above other windows on Windows.
    pub always_on_top: bool,
    /// The single active theme across chrome and terminal.
    pub theme: String,
    /// Control corner radius in pixels.
    pub border_radius: f32,
    /// The language tag for interface strings, or `en` for the built-in English.
    pub language: String,
    /// Show tabs in a column on the left instead of across the top.
    pub vertical_tabs: bool,
    /// Open a fresh terminal when the user closes the last tab.
    pub new_tab_on_last_close: bool,
    /// Animate cursor movement and typed text.
    pub smooth_typing: Level,
    /// Glide through the scrollback instead of jumping by lines.
    pub smooth_scrolling: Level,
    /// Use a translucent window with the current theme.
    pub glass: bool,
    /// Play a sound when opening or closing terminal tabs.
    pub sounds: bool,
    /// Choose the plugin for tab sounds.
    pub sound_pack: String,
    /// Turn animation off.
    pub reduced_motion: bool,
    /// Download new versions in the background and offer to restart.
    pub auto_update: bool,
}

/// Settings for Ask AI. The OpenRouter key is not here: it stays in the credential store.
#[derive(Clone, Debug, PartialEq)]
pub struct Ai {
    /// Which of the two sources answers, if any.
    pub mode: AiMode,
    /// Built-in model ID, or `auto` for the first available one.
    pub builtin_model: String,
    /// How much reasoning a built-in thinking model may spend before answering.
    pub reasoning: AiReasoning,
    /// Address of the local server.
    pub local_url: String,
    /// Model on the local server, or `auto` for the first it lists.
    pub local_model: String,
    /// Model ID on OpenRouter.
    pub openrouter_model: String,
}

impl Default for Settings {
    fn default() -> Self {
        resolve(|_| None)
    }
}

/// The values one setting accepts.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Kind {
    Number {
        min: f64,
        max: f64,
        default: f64,
    },
    Bool(bool),
    Choice(&'static [&'static str], &'static str),
    /// A non-empty name.
    Text(&'static str),
    /// Non-empty names, with these by default.
    List(&'static [&'static str]),
}

/// One setting in the file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spec {
    pub section: &'static str,
    pub key: &'static str,
    /// What the setting does. Each line becomes one comment line in the template.
    pub about: &'static str,
    pub kind: Kind,
}

/// The terminal font when none is set.
pub const DEFAULT_FONT: &str = "Geist Mono";
/// The default fallback font, for the Nerd Font icons prompt themes draw. A font plugin
/// downloads it the first time it is listed.
pub const NERD_FONT_SYMBOLS: &str = "Symbols Nerd Font Mono";
/// Always bundled as a fallback.
pub const DEFAULT_THEME: &str = "Blitz Dark";
/// Built-in interface language, also used when a translation is missing.
pub const DEFAULT_LANGUAGE: &str = "en";

pub(crate) const SPECS: &[Spec] = &[
    Spec {
        section: "terminal",
        key: "font_family",
        about: "The terminal font: any installed monospace font, or a font plugin. Geist Mono\n\
                is built in. JetBrains Mono, Cascadia Mono, Zed Mono, Iosevka, IBM Plex Mono\n\
                and Fira Code download the first time they are chosen.",
        kind: Kind::Text(DEFAULT_FONT),
    },
    Spec {
        section: "terminal",
        key: "font_size",
        about: "Text size in pixels.",
        kind: Kind::Number {
            min: 6.,
            max: 40.,
            default: 12.,
        },
    },
    Spec {
        section: "terminal",
        key: "line_height",
        about: "Line spacing as a multiple of the font size.",
        kind: Kind::Number {
            min: 1.,
            max: 2.5,
            default: 1.35,
        },
    },
    Spec {
        section: "terminal",
        key: "font_fallbacks",
        about: "Fonts tried, in order, for characters the terminal font lacks.\n\
                Symbols Nerd Font Mono supplies the Nerd Font icons that prompt themes use;\n\
                it downloads the first time it is listed. [] turns fallbacks off.",
        kind: Kind::List(&[NERD_FONT_SYMBOLS]),
    },
    Spec {
        section: "terminal",
        key: "cursor_style",
        about: "Shape of the cursor.",
        kind: Kind::Choice(&["block", "underline", "bar"], "block"),
    },
    Spec {
        section: "terminal",
        key: "anti_aliasing",
        about: "Terminal text smoothing. Subpixel uses RGB edges where supported and grayscale\n\
                elsewhere. Choose grayscale for neutral edges.",
        kind: Kind::Choice(&["subpixel", "grayscale"], "subpixel"),
    },
    Spec {
        section: "terminal",
        key: "banner",
        about: "Show a compact Blitz logo, version, shell version and a tip when a terminal opens.\n\
                Applies to new tabs.",
        kind: Kind::Bool(true),
    },
    Spec {
        section: "terminal",
        key: "open_command",
        about: "Provide an \"open\" command in shells to open files and folders in their\n\
                default application. Applies to new tabs.",
        kind: Kind::Bool(true),
    },
    Spec {
        section: "terminal",
        key: "mkdir_cd",
        about: "Adapt \"mkdir <dir>\" in shells to change into the created directory immediately\n\
                and print a muted note referring to this setting. Applies to new tabs.",
        kind: Kind::Bool(true),
    },
    Spec {
        section: "terminal",
        key: "tool_rulesets",
        about: "Apply speed and resilience settings for common tools (Git, npm, Cargo,\n\
                pip, uv, Yarn and pnpm) to new tabs, only for variables you have not\n\
                already set. Applies to new tabs.",
        kind: Kind::Bool(true),
    },
    Spec {
        section: "terminal",
        key: "program_background",
        about: "Let full-screen programs fill the window with their own background. Off shows the\n\
                theme's background instead, when the two are similar enough to read.",
        kind: Kind::Bool(false),
    },
    Spec {
        section: "terminal",
        key: "confirm_close",
        about: "Ask before closing a shell with child processes.",
        kind: Kind::Bool(true),
    },
    Spec {
        section: "terminal",
        key: "font_weight",
        about: "Terminal font weight from 100 to 900.",
        kind: Kind::Number {
            default: 400.,
            min: 100.,
            max: 900.,
        },
    },
    Spec {
        section: "terminal",
        key: "letter_spacing",
        about: "Extra pixels between terminal cells.",
        kind: Kind::Number {
            default: 0.,
            min: 0.,
            max: 6.,
        },
    },
    Spec {
        section: "terminal",
        key: "ligatures",
        about: "Allow the terminal font to combine characters.",
        kind: Kind::Bool(true),
    },
    Spec {
        section: "terminal",
        key: "padding_x",
        about: "Space on each side of a pane in pixels.",
        kind: Kind::Number {
            default: 18.,
            min: 0.,
            max: 64.,
        },
    },
    Spec {
        section: "terminal",
        key: "padding_y",
        about: "Space above and below a pane in pixels.",
        kind: Kind::Number {
            default: 11.,
            min: 0.,
            max: 64.,
        },
    },
    Spec {
        section: "terminal",
        key: "log_level",
        about: "Local diagnostics at startup. Activity adds pipeline checkpoints.",
        kind: Kind::Choice(&["off", "private", "activity"], "private"),
    },
    Spec {
        section: "terminal",
        key: "restore_history",
        about: "Bring back each tab's output and folder after Blitz restarts. The output is\n\
                encrypted with a key in the system's credential store and deleted once shown.\n\
                Tabs, names and splits come back either way.",
        kind: Kind::Bool(true),
    },
    Spec {
        section: "terminal",
        key: "history",
        about: "Search command and directory history in the Command Bar, and remember visited\n\
                folders.",
        kind: Kind::Bool(true),
    },
    Spec {
        section: "terminal",
        key: "clipboard_write",
        about: "Allow running programs (such as SSH, tmux or Neovim) to copy text to the\n\
                system clipboard using OSC 52.",
        kind: Kind::Bool(true),
    },
    Spec {
        section: "terminal",
        key: "clipboard_read",
        about: "Allow running programs to read the system clipboard using OSC 52.\n\
                Keep this off unless you trust every program running in your terminal.",
        kind: Kind::Bool(false),
    },
    Spec {
        section: "ui",
        key: "tab_title",
        about: "Choose the source for tabs without a manual name.",
        kind: Kind::Choice(
            &["automatic", "shell", "folder", "path", "shell-folder"],
            "automatic",
        ),
    },
    Spec {
        section: "ui",
        key: "font_size",
        about: "Interface text size in pixels.",
        kind: Kind::Number {
            default: 12.,
            min: 10.,
            max: 16.,
        },
    },
    Spec {
        section: "ui",
        key: "tab_height",
        about: "Tab height in pixels.",
        kind: Kind::Number {
            min: 26.,
            max: 44.,
            default: 26.,
        },
    },
    Spec {
        section: "ui",
        key: "tab_width",
        about: "Maximum horizontal tab width in pixels.",
        kind: Kind::Number {
            default: 180.,
            min: 90.,
            max: 360.,
        },
    },
    Spec {
        section: "ui",
        key: "compact",
        about: "Reduce padding and reveal tabs near the top or left edge.",
        kind: Kind::Bool(false),
    },
    Spec {
        section: "ui",
        key: "always_on_top",
        about: "Keep Blitz above other windows on Windows.",
        kind: Kind::Bool(false),
    },
    Spec {
        section: "ui",
        key: "border_radius",
        about: "Control corner radius in pixels.",
        kind: Kind::Number {
            min: 0.,
            max: 13.,
            default: 7.,
        },
    },
    Spec {
        section: "ui",
        key: "theme",
        about: "One theme for the interface, terminal and syntax colors.\n\
                Blitz Dark, Blitz Light, Sublime Monokai, Sublime Mariana, Sublime Breakers, \
                Sublime Sixteen, Sublime Celeste, \
                TextMate Twilight, TextMate Mac Classic, Atom One Dark, Atom One Light, \
                JetBrains Darcula, JetBrains IntelliJ Light, Neovim Tokyo Night, \
                Neovim Tokyo Night Storm, Neovim Tokyo Night Day, \
                VS Code Dark+, VS Code Light+, VS Code Dark Modern, \
                Campbell, Ubuntu, macOS Basic, \
                Xcode Dark, Xcode Light, Xcode Midnight, Xcode Bare, Xcode Basic, \
                Xcode Civic, Xcode Classic Dark, Xcode Classic Light, Xcode Dusk, \
                Xcode High Contrast Dark, Xcode High Contrast Light, Xcode Low Key, \
                Xcode Presentation Dark, Xcode Presentation Light, Xcode Printing, \
                Xcode Spartan, Xcode Sunset, Vim Desert, Vim Elflord, Vim Peachpuff, Vim Murphy, \
                Zed One Dark, Zed One Light, Zed Ayu Dark, Zed Ayu Light, Zed Ayu Mirage, \
                Zed Gruvbox Dark, Zed Gruvbox Dark Hard, Zed Gruvbox Dark Soft, Zed Gruvbox Light, \
                Zed Gruvbox Light Hard, Zed Gruvbox Light Soft, Mistral Vibe Dark, \
                Mistral Vibe Light, DeepSeek Harness Dark, DeepSeek Harness Light, \
                Claude Code Dark, Claude Code Light, Claude Code Dark Daltonized or \
                Claude Code Light Daltonized.",
        kind: Kind::Text(DEFAULT_THEME),
    },
    Spec {
        section: "ui",
        key: "language",
        about: "The language for interface strings. English is built in; localization plugins\n\
                add languages such as German (\"de\").",
        kind: Kind::Text(DEFAULT_LANGUAGE),
    },
    Spec {
        section: "ui",
        key: "vertical_tabs",
        about: "Show tabs in a column on the left instead of across the top.",
        kind: Kind::Bool(false),
    },
    Spec {
        section: "ui",
        key: "new_tab_on_last_close",
        about: "Open a new terminal tab when you close the last tab in a window.",
        kind: Kind::Bool(true),
    },
    Spec {
        section: "ui",
        key: "smooth_typing",
        about: "Glide the cursor and fade in typed text unless motion is reduced. Strong also\n\
                glides across rows and long distances.",
        kind: Kind::Choice(LEVELS, "subtle"),
    },
    Spec {
        section: "ui",
        key: "smooth_scrolling",
        about: "Glide through the scrollback unless motion is reduced.",
        kind: Kind::Choice(LEVELS, "subtle"),
    },
    Spec {
        section: "ui",
        key: "glass",
        about: "Use a translucent window with the current theme.",
        kind: Kind::Bool(false),
    },
    Spec {
        section: "ui",
        key: "sounds",
        about: "Play a sound when opening or closing terminal tabs.",
        kind: Kind::Bool(true),
    },
    Spec {
        section: "ui",
        key: "sound_pack",
        about: "Choose the plugin for tab sounds.",
        kind: Kind::Text("Blitz Sounds"),
    },
    Spec {
        section: "ui",
        key: "reduced_motion",
        about: "Turn animation off. BLITZ_REDUCED_MOTION=1 also does.",
        kind: Kind::Bool(false),
    },
    Spec {
        section: "ui",
        key: "auto_update",
        about: "Download new versions of Blitz in the background and offer to restart. Installs\n\
                that a package manager such as Scoop or Homebrew owns are left to it.",
        kind: Kind::Bool(true),
    },
    Spec {
        section: "ai",
        key: "mode",
        about: "Ask a language model for commands and explanations. Off hides the feature and\n\
                sends nothing. Builtin downloads a small model once and runs it on this\n\
                computer, starting in the background while Blitz is idle. Local uses a server\n\
                of yours, such as Ollama, LM Studio or llama.cpp. OpenRouter needs an API key,\n\
                entered in the Settings tab.",
        kind: Kind::Choice(&["off", "builtin", "local", "openrouter"], "off"),
    },
    Spec {
        section: "ai",
        key: "builtin_model",
        about: "Built-in model to download and run on this computer. \"auto\" picks the first\n\
                available one.",
        kind: Kind::Text("auto"),
    },
    Spec {
        section: "ai",
        key: "reasoning",
        about: "How long a built-in thinking model may reason before answering.\n\
                Off skips thinking. Low uses up to 256 tokens, medium 512, high is uncapped.",
        kind: Kind::Choice(&["off", "low", "medium", "high"], "low"),
    },
    Spec {
        section: "ai",
        key: "local_url",
        about: "Address of the local server's OpenAI-compatible API. Ollama uses port 11434,\n\
                LM Studio 1234 and llama.cpp 8080.",
        kind: Kind::Text("http://localhost:11434/v1"),
    },
    Spec {
        section: "ai",
        key: "local_model",
        about: "Model on the local server. \"auto\" takes the first one it lists.",
        kind: Kind::Text("auto"),
    },
    Spec {
        section: "ai",
        key: "openrouter_model",
        about: "Model ID on OpenRouter. \"openrouter/auto\" lets OpenRouter choose.",
        kind: Kind::Text("openrouter/auto"),
    },
];

/// A value that passed validation.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Number(f64),
    Bool(bool),
    Choice(&'static str),
    Text(String),
    List(Vec<String>),
}

/// The value in words, for messages.
impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(n) => write!(f, "{n}"),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Choice(s) => f.write_str(s),
            Self::Text(s) => f.write_str(s),
            Self::List(items) if items.is_empty() => f.write_str("none"),
            Self::List(items) => f.write_str(&items.join(", ")),
        }
    }
}

/// A TOML basic string.
fn quote(text: &str) -> String {
    let mut out = String::from('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Value {
    /// The value as TOML, for the template.
    fn toml(&self) -> String {
        match self {
            Self::Choice(s) => quote(s),
            Self::Text(s) => quote(s),
            Self::List(items) => {
                let items: Vec<_> = items.iter().map(|s| quote(s)).collect();
                format!("[{}]", items.join(", "))
            }
            other => other.to_string(),
        }
    }
}

/// What a raw file value looks like, as far as validation needs to know.
pub(crate) enum Raw<'a> {
    Number(f64),
    Bool(bool),
    Text(&'a str),
    /// An array, with `None` for each item that is not a string.
    List(Vec<Option<&'a str>>),
    /// A table or date.
    Other,
}

/// A trimmed name, or nothing if it is blank.
fn name(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

impl Kind {
    pub fn default_value(self) -> Value {
        match self {
            Self::Number { default, .. } => Value::Number(default),
            Self::Bool(default) => Value::Bool(default),
            Self::Choice(_, default) => Value::Choice(default),
            Self::Text(default) => Value::Text(default.to_owned()),
            Self::List(default) => Value::List(default.iter().map(|&s| s.to_owned()).collect()),
        }
    }

    /// The value, or why it cannot be used.
    pub fn check(self, raw: Raw<'_>) -> Result<Value, InvalidReason> {
        match (self, raw) {
            (Self::Number { min, max, .. }, Raw::Number(n)) if (min..=max).contains(&n) => {
                Ok(Value::Number(n))
            }
            (Self::Number { min, max, .. }, Raw::Number(_)) => Err(InvalidReason::NumberRange {
                min: min.to_string(),
                max: max.to_string(),
            }),
            (Self::Number { .. }, _) => Err(InvalidReason::Number),
            (Self::Bool(_), Raw::Bool(b)) => Ok(Value::Bool(b)),
            (Self::Bool(_), _) => Err(InvalidReason::Bool),
            (Self::Choice(options, _), Raw::Text(text)) => options
                .iter()
                .find(|option| **option == text)
                .map(|option| Value::Choice(option))
                .ok_or_else(|| InvalidReason::Choice {
                    options: options.iter().map(|option| (*option).to_owned()).collect(),
                }),
            // Levels replaced switches, whose "on" looked like "subtle".
            (Self::Choice(options, _), Raw::Bool(on)) if options == LEVELS => {
                Ok(Value::Choice(if on { "subtle" } else { "off" }))
            }
            (Self::Choice(options, _), _) => Err(InvalidReason::Choice {
                options: options.iter().map(|option| (*option).to_owned()).collect(),
            }),
            (Self::Text(_), Raw::Text(text)) => {
                name(text).map(Value::Text).ok_or(InvalidReason::NotEmpty)
            }
            (Self::Text(_), _) => Err(InvalidReason::NameInQuotes),
            (Self::List(_), Raw::List(items)) => items
                .into_iter()
                .map(|item| item.and_then(name))
                .collect::<Option<Vec<_>>>()
                .map(Value::List)
                .ok_or(InvalidReason::NamesInQuotes),
            (Self::List(_), _) => Err(InvalidReason::ListInBrackets),
        }
    }

    /// The accepted values in words, for the template.
    pub fn describe(self) -> String {
        match self {
            Self::Number { min, max, .. } => format!("From {min} to {max}."),
            Self::Bool(_) => "Either true or false.".into(),
            Self::Choice(options, _) => format!("One of {}.", one_of(options, true)),
            Self::Text(_) => "A name in quotes.".into(),
            Self::List(_) => "A list of names in quotes.".into(),
        }
    }
}

/// "a, b or c", quoted as TOML strings for the template.
fn one_of(options: &[&str], quote: bool) -> String {
    let quoted: Vec<_> = options
        .iter()
        .map(|o| {
            if quote {
                format!("\"{o}\"")
            } else {
                (*o).into()
            }
        })
        .collect();
    match quoted.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => quoted.concat(),
    }
}

/// Builds settings from `lookup`, which returns each spec's checked value or `None` for the
/// default.
pub(crate) fn resolve(mut lookup: impl FnMut(&Spec) -> Option<Value>) -> Settings {
    let mut get = |section: &str, key: &str| {
        let spec = SPECS
            .iter()
            .find(|spec| spec.section == section && spec.key == key)
            .expect("every field has a spec");
        lookup(spec).unwrap_or_else(|| spec.kind.default_value())
    };
    let number = |value: Value| match value {
        Value::Number(n) => n as f32,
        _ => unreachable!("number specs yield numbers"),
    };
    let level = |value: Value| match value {
        Value::Choice("off") => Level::Off,
        Value::Choice("strong") => Level::Strong,
        _ => Level::Subtle,
    };
    let text = |value: Value| match value {
        Value::Text(text) => text,
        _ => unreachable!("text specs yield text"),
    };
    let ai = Ai {
        mode: match get("ai", "mode") {
            Value::Choice("builtin") => AiMode::Builtin,
            Value::Choice("local") => AiMode::Local,
            Value::Choice("openrouter") => AiMode::OpenRouter,
            _ => AiMode::Off,
        },
        builtin_model: text(get("ai", "builtin_model")),
        reasoning: match get("ai", "reasoning") {
            Value::Choice("off") => AiReasoning::Off,
            Value::Choice("medium") => AiReasoning::Medium,
            Value::Choice("high") => AiReasoning::High,
            _ => AiReasoning::Low,
        },
        local_url: text(get("ai", "local_url")),
        local_model: text(get("ai", "local_model")),
        openrouter_model: text(get("ai", "openrouter_model")),
    };
    let font_family = match get("terminal", "font_family") {
        Value::Text(name) => name,
        _ => unreachable!("text specs yield text"),
    };
    let font_size = number(get("terminal", "font_size"));
    let line_height = number(get("terminal", "line_height"));
    let font_fallbacks = match get("terminal", "font_fallbacks") {
        Value::List(names) => names,
        _ => unreachable!("list specs yield lists"),
    };
    let cursor_style = match get("terminal", "cursor_style") {
        Value::Choice("underline") => CursorStyle::Underline,
        Value::Choice("bar") => CursorStyle::Bar,
        _ => CursorStyle::Block,
    };
    let anti_aliasing = match get("terminal", "anti_aliasing") {
        Value::Choice("grayscale") => AntiAliasing::Grayscale,
        _ => AntiAliasing::Subpixel,
    };
    let open_command = matches!(get("terminal", "open_command"), Value::Bool(true));
    let mkdir_cd = matches!(get("terminal", "mkdir_cd"), Value::Bool(true));
    let restore_history = matches!(get("terminal", "restore_history"), Value::Bool(true));
    let history = matches!(get("terminal", "history"), Value::Bool(true));
    let clipboard_write = matches!(get("terminal", "clipboard_write"), Value::Bool(true));
    let clipboard_read = matches!(get("terminal", "clipboard_read"), Value::Bool(true));
    let new_tab_on_last_close = matches!(get("ui", "new_tab_on_last_close"), Value::Bool(true));
    let vertical_tabs = matches!(get("ui", "vertical_tabs"), Value::Bool(true));
    let reduced_motion = matches!(get("ui", "reduced_motion"), Value::Bool(true));
    Settings {
        terminal: Terminal {
            confirm_close: matches!(get("terminal", "confirm_close"), Value::Bool(true)),
            font_weight: number(get("terminal", "font_weight")),
            letter_spacing: number(get("terminal", "letter_spacing")),
            ligatures: matches!(get("terminal", "ligatures"), Value::Bool(true)),
            padding_x: number(get("terminal", "padding_x")),
            padding_y: number(get("terminal", "padding_y")),
            font_family,
            font_size,
            line_height,
            font_fallbacks,
            cursor_style,
            anti_aliasing,
            banner: matches!(get("terminal", "banner"), Value::Bool(true)),
            open_command,
            mkdir_cd,
            tool_rulesets: matches!(get("terminal", "tool_rulesets"), Value::Bool(true)),
            program_background: matches!(get("terminal", "program_background"), Value::Bool(true)),
            restore_history,
            history,
            clipboard_write,
            clipboard_read,
            log_level: match get("terminal", "log_level") {
                Value::Choice(v) => v,
                _ => unreachable!("choice spec"),
            },
        },
        ui: Ui {
            tab_title: match get("ui", "tab_title") {
                Value::Choice(v) => v,
                _ => unreachable!("choice spec"),
            },
            font_size: number(get("ui", "font_size")),
            tab_width: number(get("ui", "tab_width")),
            tab_height: number(get("ui", "tab_height")),
            compact: matches!(get("ui", "compact"), Value::Bool(true)),
            always_on_top: matches!(get("ui", "always_on_top"), Value::Bool(true)),
            border_radius: number(get("ui", "border_radius")),
            theme: match get("ui", "theme") {
                Value::Text(name) => name,
                _ => unreachable!("text specs yield text"),
            },
            language: match get("ui", "language") {
                Value::Text(name) => name,
                _ => unreachable!("text specs yield text"),
            },
            vertical_tabs,
            new_tab_on_last_close,
            smooth_typing: level(get("ui", "smooth_typing")),
            smooth_scrolling: level(get("ui", "smooth_scrolling")),
            glass: matches!(get("ui", "glass"), Value::Bool(true)),
            sounds: matches!(get("ui", "sounds"), Value::Bool(true)),
            sound_pack: match get("ui", "sound_pack") {
                Value::Text(v) => v,
                _ => unreachable!("text spec"),
            },
            reduced_motion,
            auto_update: matches!(get("ui", "auto_update"), Value::Bool(true)),
        },
        ai,
    }
}

/// Compact schema reference for every setting, used as context for Ask AI.
pub fn describe() -> String {
    let mut out = String::new();
    for spec in SPECS {
        let summary = spec.about.lines().next().unwrap_or_default().trim();
        out.push_str(&format!(
            "- {}.{} ({}, default {}): {}\n",
            spec.section,
            spec.key,
            spec.kind.describe(),
            spec.kind.default_value().toml(),
            summary,
        ));
    }
    out
}

/// The file written on first launch: every setting commented out at its default.
pub fn template() -> String {
    let mut out = String::from(
        "# Blitz settings\n\
         #\n\
         # Saved changes apply right away. Remove the # in front of a setting to change it.\n\
         # A value Blitz cannot use falls back to its default and shows a warning in the tab bar.\n",
    );
    let mut section = "";
    for spec in SPECS {
        if spec.section != section {
            section = spec.section;
            out.push_str(&format!("\n[{section}]\n\n"));
        } else {
            out.push('\n');
        }
        for line in spec.about.lines() {
            out.push_str(&format!("# {}\n", line.trim()));
        }
        out.push_str(&format!(
            "# {}\n# {} = {}\n",
            spec.kind.describe(),
            spec.key,
            spec.kind.default_value().toml()
        ));
    }
    out
}
