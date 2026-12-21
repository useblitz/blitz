//! The Blitz settings file and UI preferences.
//!
//! As in Element, two files with different authors live in the config directory:
//!
//! - `settings.toml` is a document the user writes. A value that fails validation falls back to
//!   its default and is reported, so a bad edit costs one setting rather than a working app.
//!   A file that does not parse is rejected whole, with a line and column, and the last valid
//!   settings stay in force. A copy of the last file that parsed, `settings.last-valid.toml`,
//!   carries them across restarts.
//! - `prefs.json` holds choices made from menus, such as the shell for new tabs, where the menu
//!   is the explanation. Blitz writes it; anything unreadable there is treated as unset.

mod edit;
mod prefs;
mod schema;

use std::{
    fmt, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use toml_edit::{Document, Item};

pub use edit::update;
pub use prefs::Prefs;
pub use schema::{
    Ai, AiMode, AiReasoning, AntiAliasing, CursorStyle, DEFAULT_FONT, DEFAULT_LANGUAGE,
    DEFAULT_THEME, Level, NERD_FONT_SYMBOLS, Settings, Terminal, Ui, describe, template,
};
use schema::{Raw, SPECS, Value};

/// The directory holding `settings.toml` and `prefs.json`: `BLITZ_CONFIG_DIR` if set, otherwise
/// the platform's config directory, such as `%APPDATA%\Blitz` on Windows.
pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("BLITZ_CONFIG_DIR").filter(|dir| !dir.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let name = if cfg!(any(windows, target_os = "macos")) {
        "Blitz"
    } else {
        "blitz"
    };
    dirs::config_dir().map(|dir| dir.join(name))
}

/// How serious a problem is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Severity {
    /// The value was unusable and its default applies instead.
    Error,
    /// Nothing changed, such as an unknown key that was ignored.
    Warning,
}

/// A setting that could not be applied as written.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Problem {
    /// The dotted key, such as `terminal.font_size`.
    pub key: String,
    /// What is wrong and what applies instead, in English for diagnostics.
    pub message: String,
    /// Structured description, so interfaces can localize the message.
    pub kind: ProblemKind,
    /// One-based line in the file, when known.
    pub line: Option<usize>,
    /// Whether a default replaced the value.
    pub severity: Severity,
}

/// The kind of problem in the settings file, independent of its English wording.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProblemKind {
    /// A top-level table is not a settings section.
    UnknownSection,
    /// A settings section is not a table.
    NotTable {
        /// The section name.
        section: String,
    },
    /// A key inside a section is not a setting.
    UnknownKey,
    /// A value was rejected and its default applies.
    Invalid {
        /// Why the value was rejected.
        reason: InvalidReason,
        /// The default that applies instead.
        fallback: Fallback,
    },
}

/// Why a setting value was rejected.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum InvalidReason {
    /// A number outside its allowed range.
    NumberRange {
        /// Lower bound in TOML form.
        min: String,
        /// Upper bound in TOML form.
        max: String,
    },
    /// Not a number.
    Number,
    /// Not a boolean.
    Bool,
    /// Not one of the allowed choices.
    Choice {
        /// The allowed choices.
        options: Vec<String>,
    },
    /// A required text value is blank.
    NotEmpty,
    /// Not a quoted name.
    NameInQuotes,
    /// Not a list of quoted names.
    NamesInQuotes,
    /// Not a bracketed list.
    ListInBrackets,
}

/// The default value that applies after an invalid setting.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Fallback {
    /// A number in TOML form.
    Number(String),
    /// A boolean.
    Bool(bool),
    /// A choice or name.
    Text(String),
    /// A list of names.
    List(Vec<String>),
    /// An empty list, shown as none.
    EmptyList,
}

impl fmt::Display for Fallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(n) => f.write_str(n),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Text(s) => f.write_str(s),
            Self::List(items) => f.write_str(&items.join(", ")),
            Self::EmptyList => f.write_str("none"),
        }
    }
}

impl ProblemKind {
    /// The English message used in diagnostics and tests.
    pub fn english(&self) -> String {
        match self {
            Self::UnknownSection => "is not a settings section and was ignored".into(),
            Self::NotTable { section } => {
                format!("must be a table, written [{section}]; using its defaults")
            }
            Self::UnknownKey => "is not a setting and was ignored".into(),
            Self::Invalid { reason, fallback } => {
                format!("{}; using {fallback}", reason.english())
            }
        }
    }
}

impl InvalidReason {
    /// The English description of why the value was rejected.
    pub fn english(&self) -> String {
        match self {
            Self::NumberRange { min, max } => format!("must be from {min} to {max}"),
            Self::Number => "must be a number".into(),
            Self::Bool => "must be true or false".into(),
            Self::Choice { options } => format!("must be {}", join_or(options)),
            Self::NotEmpty => "must not be empty".into(),
            Self::NameInQuotes => "must be a name in quotes".into(),
            Self::NamesInQuotes => "must list names in quotes, such as [\"A\", \"B\"]".into(),
            Self::ListInBrackets => "must be a list in brackets, such as [\"A\", \"B\"]".into(),
        }
    }
}

fn join_or(options: &[String]) -> String {
    match options.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => options.concat(),
    }
}

impl Fallback {
    fn from_value(value: Value) -> Self {
        match value {
            Value::Number(n) => Self::Number(n.to_string()),
            Value::Bool(b) => Self::Bool(b),
            Value::Choice(s) => Self::Text(s.to_owned()),
            Value::Text(s) => Self::Text(s),
            Value::List(items) if items.is_empty() => Self::EmptyList,
            Value::List(items) => Self::List(items),
        }
    }
}

impl Problem {
    /// Builds a problem and its English message.
    pub fn new(
        key: impl Into<String>,
        kind: ProblemKind,
        line: Option<usize>,
        severity: Severity,
    ) -> Self {
        let message = kind.english();
        Self {
            key: key.into(),
            message,
            kind,
            line,
            severity,
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.key, self.message)
    }
}

/// A file that does not parse as TOML.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SyntaxError {
    /// One-based line.
    pub line: usize,
    /// One-based column, in characters.
    pub column: usize,
    /// The parser's description.
    pub message: String,
}

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "line {}, column {}: {}",
            self.line, self.column, self.message
        )
    }
}

/// Parsed settings and everything that could not be applied.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    /// The effective settings.
    pub settings: Settings,
    /// Problems in file order.
    pub problems: Vec<Problem>,
}

/// Why the settings file was not applied.
#[derive(Debug)]
pub enum LoadError {
    /// The file could not be read.
    Io(io::Error),
    /// The file is not valid TOML.
    Syntax(SyntaxError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "could not read the settings file: {err}"),
            Self::Syntax(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for LoadError {}

/// One-based line and column of a byte offset.
fn locate(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..text.floor_char_boundary(offset.min(text.len()))];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (line, column)
}

fn raw(item: &Item) -> Raw<'_> {
    if let Some(n) = item.as_integer() {
        Raw::Number(n as f64)
    } else if let Some(n) = item.as_float() {
        Raw::Number(n)
    } else if let Some(b) = item.as_bool() {
        Raw::Bool(b)
    } else if let Some(s) = item.as_str() {
        Raw::Text(s)
    } else if let Some(array) = item.as_array() {
        Raw::List(array.iter().map(|value| value.as_str()).collect())
    } else {
        Raw::Other
    }
}

/// Parses settings text. Unusable values fall back to their defaults and are reported; only a
/// syntax error rejects the whole file.
pub fn parse(text: &str) -> Result<Loaded, SyntaxError> {
    let doc = Document::parse(text).map_err(|err| {
        let (line, column) = locate(text, err.span().map_or(0, |span| span.start));
        let message = err
            .message()
            .lines()
            .next()
            .unwrap_or("invalid TOML")
            .into();
        SyntaxError {
            line,
            column,
            message,
        }
    })?;
    let line = |item: &Item| item.span().map(|span| locate(text, span.start).0);
    let root = doc.as_table();
    let mut problems = Vec::new();

    for (section, item) in root.iter() {
        if !SPECS.iter().any(|spec| spec.section == section) {
            problems.push(Problem::new(
                section,
                ProblemKind::UnknownSection,
                line(item),
                Severity::Warning,
            ));
            continue;
        }
        let Some(table) = item.as_table_like() else {
            problems.push(Problem::new(
                section,
                ProblemKind::NotTable {
                    section: section.into(),
                },
                line(item),
                Severity::Error,
            ));
            continue;
        };
        for (key, item) in table.iter() {
            if !SPECS
                .iter()
                .any(|spec| spec.section == section && spec.key == key)
            {
                problems.push(Problem::new(
                    format!("{section}.{key}"),
                    ProblemKind::UnknownKey,
                    line(item),
                    Severity::Warning,
                ));
            }
        }
    }

    let settings = schema::resolve(|spec| {
        let item = root
            .get(spec.section)
            .and_then(Item::as_table_like)
            .and_then(|table| table.get(spec.key))?;
        match spec.kind.check(raw(item)) {
            Ok(value) => Some(value),
            Err(reason) => {
                let fallback: Value = spec.kind.default_value();
                problems.push(Problem::new(
                    format!("{}.{}", spec.section, spec.key),
                    ProblemKind::Invalid {
                        reason,
                        fallback: Fallback::from_value(fallback),
                    },
                    line(item),
                    Severity::Error,
                ));
                None
            }
        }
    });
    problems.sort_by_key(|problem| problem.line);
    Ok(Loaded { settings, problems })
}

/// When a file last changed, to notice edits by polling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stamp {
    modified: Option<SystemTime>,
    len: u64,
}

/// The file's stamp, or `None` if it does not exist.
pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(Stamp {
        modified: meta.modified().ok(),
        len: meta.len(),
    })
}

/// Writes the commented template if no settings file exists yet.
pub fn create(path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => io::Write::write_all(&mut file, template().as_bytes()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(err) => Err(err),
    }
}

/// Reads and parses the settings file. A missing file means every default. A file that parses
/// is also copied beside it, so a later start with a broken file has something to fall back on.
pub fn load(path: &Path) -> Result<Loaded, LoadError> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let loaded = parse(&text).map_err(LoadError::Syntax)?;
            keep(path, &text);
            Ok(loaded)
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Loaded {
            settings: Settings::default(),
            problems: Vec::new(),
        }),
        Err(err) => Err(LoadError::Io(err)),
    }
}

/// Where the copy of the last settings file that parsed is kept.
pub fn last_valid_path(path: &Path) -> PathBuf {
    path.with_file_name("settings.last-valid.toml")
}

/// Stores `text` as the last valid copy, if it changed. A failed write only loses the
/// fallback, so it is not reported.
fn keep(path: &Path, text: &str) {
    let copy = last_valid_path(path);
    if std::fs::read_to_string(&copy).is_ok_and(|kept| kept == text) {
        return;
    }
    let mut partial = copy.clone().into_os_string();
    partial.push(".partial");
    if std::fs::write(&partial, text).is_ok() {
        let _ = std::fs::rename(&partial, &copy);
    }
}

/// The settings from the last file that parsed, for a start whose file does not. Its problems
/// are dropped, since their lines no longer match the file being edited.
pub fn last_valid(path: &Path) -> Option<Settings> {
    let text = std::fs::read_to_string(last_valid_path(path)).ok()?;
    parse(&text).ok().map(|loaded| loaded.settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_and_sounds_have_independent_defaults() {
        let ui = Settings::default().ui;
        assert!(ui.sounds && !ui.glass);
        assert_eq!(ui.sound_pack, "Blitz Sounds");
        let loaded=parse("[ui]\nglass=true\nglass_opacity=101\nglass_blur='bad'\nsounds=false\nsound_pack='Wood'").expect("valid TOML");
        assert_eq!(loaded.problems.len(), 2);
        assert!(
            loaded
                .problems
                .iter()
                .all(|p| matches!(p.kind, ProblemKind::UnknownKey))
        );
        let ui = loaded.settings.ui;
        assert!(ui.glass && !ui.sounds);
        assert_eq!(ui.sound_pack, "Wood");
    }

    #[test]
    fn smooth_motion_has_levels_and_still_accepts_the_old_switch() {
        let ui = Settings::default().ui;
        assert_eq!(
            (ui.smooth_typing, ui.smooth_scrolling),
            (Level::Subtle, Level::Subtle)
        );
        for (value, level) in [
            ("\"off\"", Level::Off),
            ("\"subtle\"", Level::Subtle),
            ("\"strong\"", Level::Strong),
            ("false", Level::Off),
            ("true", Level::Subtle),
        ] {
            let text = format!("[ui]\nsmooth_typing = {value}\nsmooth_scrolling = {value}");
            let loaded = parse(&text).expect("valid TOML");
            assert!(loaded.problems.is_empty(), "{value}");
            let ui = loaded.settings.ui;
            assert_eq!((ui.smooth_typing, ui.smooth_scrolling), (level, level));
        }
        // Other choices never were switches.
        let wrong = parse("terminal.cursor_style = true").expect("valid TOML");
        assert_eq!(wrong.problems.len(), 1);
    }

    #[test]
    fn border_radius_allows_square_controls_and_falls_back_outside_the_range() {
        let square = parse("ui.border_radius = 0").expect("valid setting");
        assert_eq!(square.settings.ui.border_radius, 0.);
        for value in [-1, 14] {
            let loaded = parse(&format!("ui.border_radius = {value}")).expect("valid TOML");
            assert_eq!(loaded.settings.ui.border_radius, 7.);
            assert_eq!(loaded.problems.len(), 1);
        }
    }

    #[test]
    fn the_template_parses_to_the_defaults() {
        let loaded = parse(&template()).expect("template parses");
        assert_eq!(loaded.settings, Settings::default());
        assert!(loaded.problems.is_empty());
        let mut uncommented = template();
        for spec in SPECS {
            let key = format!("\n# {} = ", spec.key);
            let header = format!("[{}]", spec.section);
            let section = uncommented
                .split_once(&header)
                .expect("section")
                .1
                .split("\n[")
                .next()
                .expect("body");
            assert_eq!(section.matches(&key).count(), 1, "{}", spec.key);
            uncommented = uncommented.replacen(&key, &format!("\n{} = ", spec.key), 1);
        }
        assert_eq!(parse(&uncommented).expect("all defaults parse"), loaded);
    }

    #[test]
    fn terminal_smoothing_choices_and_fallback() {
        for (name, mode) in [
            ("subpixel", AntiAliasing::Subpixel),
            ("grayscale", AntiAliasing::Grayscale),
        ] {
            let loaded = parse(&format!("terminal.anti_aliasing = \"{name}\"")).expect("parses");
            assert!(loaded.problems.is_empty());
            assert_eq!(loaded.settings.terminal.anti_aliasing, mode);
        }
        let invalid = parse("terminal.anti_aliasing = \"off\"").expect("valid TOML");
        assert_eq!(invalid.problems.len(), 1);
        assert_eq!(
            invalid.settings.terminal.anti_aliasing,
            AntiAliasing::Subpixel
        );
    }

    #[test]
    fn closing_the_last_tab_defaults_to_opening_a_new_one() {
        assert!(Settings::default().ui.new_tab_on_last_close);
        let disabled = parse("ui.new_tab_on_last_close = false").expect("parses");
        assert!(!disabled.settings.ui.new_tab_on_last_close);
    }

    #[test]
    fn close_confirmation_and_independent_sizes() {
        assert!(Settings::default().terminal.confirm_close);
        let s = parse("terminal.confirm_close = false\nterminal.font_size = 18\nui.font_size = 14")
            .expect("valid")
            .settings;
        assert!(!s.terminal.confirm_close);
        assert_eq!((s.ui.font_size, s.terminal.font_size), (14., 18.));
    }

    #[test]
    fn restore_history_defaults_on_and_accepts_false() {
        assert!(Settings::default().terminal.restore_history);
        let disabled = parse("terminal.restore_history = false").expect("parses");
        assert!(!disabled.settings.terminal.restore_history);
    }

    #[test]
    fn history_defaults_on_and_accepts_false() {
        assert!(Settings::default().terminal.history);
        let disabled = parse("terminal.history = false").expect("parses");
        assert!(disabled.problems.is_empty());
        assert!(!disabled.settings.terminal.history);
    }

    #[test]
    fn open_command_defaults_on_and_accepts_false() {
        assert!(Settings::default().terminal.open_command);
        let disabled = parse("terminal.open_command = false").expect("parses");
        assert!(disabled.problems.is_empty());
        assert!(!disabled.settings.terminal.open_command);

        let invalid = parse("terminal.open_command = \"yes\"").expect("valid TOML");
        assert_eq!(invalid.problems.len(), 1);
        assert!(invalid.settings.terminal.open_command);
    }

    #[test]
    fn mkdir_cd_defaults_on_and_accepts_false() {
        // Arrange & Act: the default and an explicit setting.
        let disabled = parse("terminal.mkdir_cd = false").expect("parses");
        // Assert: on by default, off when set, and on again for a bad value.
        assert!(Settings::default().terminal.mkdir_cd);
        assert!(disabled.problems.is_empty());
        assert!(!disabled.settings.terminal.mkdir_cd);
        let invalid = parse("terminal.mkdir_cd = \"yes\"").expect("valid TOML");
        assert_eq!(invalid.problems.len(), 1);
        assert!(invalid.settings.terminal.mkdir_cd);
    }

    #[test]
    fn banner_defaults_on_and_accepts_false() {
        // Arrange & Act: the default and an explicit setting.
        let disabled = parse("terminal.banner = false").expect("parses");
        // Assert: on by default, off when set, and on again for a bad value.
        assert!(Settings::default().terminal.banner);
        assert!(disabled.problems.is_empty());
        assert!(!disabled.settings.terminal.banner);
        let invalid = parse("terminal.banner = \"yes\"").expect("valid TOML");
        assert_eq!(invalid.problems.len(), 1);
        assert!(invalid.settings.terminal.banner);
    }

    #[test]
    fn tool_rulesets_default_on_and_accept_false() {
        // Arrange & Act: the default and an explicit setting.
        let disabled = parse("terminal.tool_rulesets = false").expect("parses");
        // Assert: on by default, off when set, and on again for a bad value.
        assert!(Settings::default().terminal.tool_rulesets);
        assert!(disabled.problems.is_empty());
        assert!(!disabled.settings.terminal.tool_rulesets);
        let invalid = parse("terminal.tool_rulesets = \"yes\"").expect("valid TOML");
        assert_eq!(invalid.problems.len(), 1);
        assert!(invalid.settings.terminal.tool_rulesets);
    }

    #[test]
    fn ai_is_off_until_a_source_is_chosen() {
        assert_eq!(Settings::default().ai.mode, AiMode::Off);
        let invalid = parse("ai.mode = \"on\"").expect("valid TOML");
        assert_eq!(invalid.problems.len(), 1);
        assert_eq!(invalid.settings.ai.mode, AiMode::Off);
        let local = parse("[ai]\nmode = \"local\"\nlocal_model = \"qwen\"\n").expect("parses");
        assert!(local.problems.is_empty());
        assert_eq!(local.settings.ai.mode, AiMode::Local);
        assert_eq!(local.settings.ai.local_model, "qwen");
        let routed = parse("ai.mode = \"openrouter\"").expect("parses").settings;
        assert_eq!(routed.ai.mode, AiMode::OpenRouter);
        let builtin = parse("ai.mode = \"builtin\"").expect("parses").settings;
        assert_eq!(builtin.ai.mode, AiMode::Builtin);
    }

    #[test]
    fn valid_values_apply_in_any_toml_form() {
        let dotted = parse("terminal.font_size = 14.5\n").expect("parses");
        assert_eq!(dotted.settings.terminal.font_size, 14.5);
        let loaded = parse(
            "ui = { reduced_motion = true }\n[terminal]\nfont_size = 14.5\nline_height = 2\n\
             cursor_style = \"bar\"\n",
        )
        .expect("parses");
        assert!(loaded.problems.is_empty());
        let Settings { terminal, ui, .. } = loaded.settings;
        assert_eq!(terminal.font_size, 14.5);
        assert_eq!(terminal.line_height, 2.);
        assert_eq!(terminal.cursor_style, CursorStyle::Bar);
        assert!(ui.reduced_motion);
    }

    #[test]
    fn an_unusable_value_falls_back_alone_and_names_its_line() {
        let loaded = parse(
            "[terminal]\nfont_size = 99\nline_height = 1.5\ncursor_style = \"beam\"\n\
             [ui]\nreduced_motion = \"yes\"\n",
        )
        .expect("parses");
        assert_eq!(loaded.settings.terminal.font_size, 12.);
        assert_eq!(loaded.settings.terminal.line_height, 1.5);
        let messages: Vec<_> = loaded
            .problems
            .iter()
            .map(|p| (p.line, p.to_string()))
            .collect();
        assert_eq!(
            messages,
            [
                (
                    Some(2),
                    "terminal.font_size must be from 6 to 40; using 12".into()
                ),
                (
                    Some(4),
                    "terminal.cursor_style must be block, underline or bar; using block".into()
                ),
                (
                    Some(6),
                    "ui.reduced_motion must be true or false; using false".into()
                ),
            ]
        );
    }

    #[test]
    fn fonts_take_names_and_lists_of_names() {
        let loaded = parse(
            "[terminal]\nfont_family = \"  JetBrains Mono \"\n\
             font_fallbacks = [\"Symbols Nerd Font Mono\", \"Segoe UI Emoji\"]\n\
             [ui]\nvertical_tabs = true\n",
        )
        .expect("parses");
        assert!(loaded.problems.is_empty());
        let terminal = &loaded.settings.terminal;
        assert_eq!(terminal.font_family, "JetBrains Mono");
        assert_eq!(
            terminal.font_fallbacks,
            ["Symbols Nerd Font Mono", "Segoe UI Emoji"]
        );
        assert!(loaded.settings.ui.vertical_tabs);

        let bad = parse("[terminal]\nfont_family = \" \"\nfont_fallbacks = [\"A\", 3]\n")
            .expect("parses");
        assert_eq!(bad.settings, Settings::default());
        let messages: Vec<_> = bad.problems.iter().map(ToString::to_string).collect();
        assert_eq!(
            messages,
            [
                "terminal.font_family must not be empty; using Geist Mono",
                "terminal.font_fallbacks must list names in quotes, such as [\"A\", \"B\"]; \
                 using Symbols Nerd Font Mono",
            ]
        );
        assert_eq!(bad.settings.terminal.font_fallbacks, [NERD_FONT_SYMBOLS]);

        // An explicit empty list turns the default fallback off.
        let none = parse("[terminal]\nfont_fallbacks = []\n").expect("parses");
        assert!(none.problems.is_empty());
        assert!(none.settings.terminal.font_fallbacks.is_empty());
    }

    #[test]
    fn unknown_keys_are_warnings() {
        let loaded = parse("[terminal]\nfontsize = 14\n[theme]\nname = \"x\"\n").expect("ok");
        assert_eq!(loaded.settings, Settings::default());
        let keys: Vec<_> = loaded
            .problems
            .iter()
            .map(|p| (p.key.as_str(), p.severity))
            .collect();
        assert_eq!(
            keys,
            [
                ("terminal.fontsize", Severity::Warning),
                ("theme", Severity::Warning)
            ]
        );
    }

    #[test]
    fn language_defaults_to_english_and_accepts_plugin_tags() {
        let defaults = parse(&template()).expect("template parses").settings;
        assert_eq!(defaults.ui.language, DEFAULT_LANGUAGE);
        let loaded = parse("[ui]\nlanguage = \"de\"\n").expect("parses");
        assert_eq!(loaded.settings.ui.language, "de");
        assert!(loaded.problems.is_empty());
        let bad = parse("[ui]\nlanguage = 3\n").expect("parses");
        assert_eq!(bad.settings.ui.language, DEFAULT_LANGUAGE);
        assert!(matches!(
            bad.problems.as_slice(),
            [Problem {
                key,
                kind: ProblemKind::Invalid { .. },
                ..
            }] if key == "ui.language"
        ));
    }

    #[test]
    fn a_syntax_error_reports_line_and_column() {
        let err = parse("[terminal]\nfont_size = 12\ncursor_style \"bar\"\n").expect_err("bad");
        assert_eq!((err.line, err.column), (3, 14));
        assert!(!err.message.is_empty());
    }

    #[test]
    fn create_writes_the_template_once_and_load_reads_it() {
        let dir = std::env::temp_dir().join(format!("blitz-settings-{}", std::process::id()));
        let path = dir.join("settings.toml");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(load(&path).expect("missing is fine").problems.is_empty());
        create(&path).expect("created");
        std::fs::write(&path, "[terminal]\nfont_size = 16\n").expect("edited");
        create(&path).expect("kept");
        let loaded = load(&path).expect("loads");
        assert_eq!(loaded.settings.terminal.font_size, 16.);
        assert!(stamp(&path).is_some());
        std::fs::remove_dir_all(&dir).expect("cleaned up");
    }

    #[test]
    fn a_broken_file_falls_back_to_the_last_one_that_parsed() {
        let dir = std::env::temp_dir().join(format!("blitz-last-valid-{}", std::process::id()));
        let path = dir.join("settings.toml");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("made");
        assert_eq!(last_valid(&path), None, "nothing parsed yet");
        std::fs::write(&path, "[terminal]\nfont_size = 16\n").expect("written");
        load(&path).expect("loads");
        std::fs::write(&path, "[terminal]\nfont_size = \n").expect("broken");
        assert!(matches!(load(&path), Err(LoadError::Syntax(_))));
        let kept = last_valid(&path).expect("the earlier file was kept");
        assert_eq!(kept.terminal.font_size, 16.);
        std::fs::remove_dir_all(&dir).expect("cleaned up");
    }
}
