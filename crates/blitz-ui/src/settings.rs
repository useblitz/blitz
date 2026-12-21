//! The Settings application tab. Tab zero is reserved because session tabs start at one.

use crate::{
    Blitz, TabId, TextEdit,
    i18n::{Language, Text},
};
use blitz_settings::{AiMode, AiReasoning, AntiAliasing, CursorStyle, Level, Settings};
use gpui::{Context, Pixels, Point, ScrollHandle};
use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    rc::Rc,
};

pub const SETTINGS: TabId = TabId(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Field {
    Glass,
    Sounds,
    SoundPack,
    Theme,
    Language,
    Vertical,
    LastTab,
    Radius,
    Smooth,
    Scrolling,
    Motion,
    Font,
    Size,
    Height,
    Fallbacks,
    Smoothing,
    Cursor,
    LogLevel,
    History,
    BarHistory,
    ClipboardWrite,
    ClipboardRead,
    Banner,
    Open,
    MkdirCd,
    ToolRulesets,
    ProgramBg,
    Confirm,
    Titles,
    UiSize,
    Weight,
    Tracking,
    Ligatures,
    PadX,
    PadY,
    TabWidth,
    TabHeight,
    Compact,
    Topmost,
    Updates,
    AiSource,
    AiBuiltinModel,
    AiReasoning,
    AiUrl,
    AiModel,
    AiKey,
    AiRouterModel,
}
use Field::*;

/// One page of onboarding: its heading, the line under it and the rows it offers.
pub struct Step {
    pub title: Text,
    pub about: Text,
    pub fields: &'static [Field],
}

/// The pages of onboarding with something of their own besides rows.
pub const WELCOME_STEP: usize = 0;
pub const SHELL_STEP: usize = 1;
pub const LOOK_STEP: usize = 2;

pub const STEPS: &[Step] = &[
    Step {
        title: Text::Welcome,
        about: Text::SetupNote,
        fields: &[Field::Language],
    },
    Step {
        title: Text::SetupShellTitle,
        about: Text::SetupShellAbout,
        fields: &[],
    },
    Step {
        title: Text::SetupLookTitle,
        about: Text::SetupLookAbout,
        fields: &[Field::Theme, Field::Font, Field::Size],
    },
    Step {
        title: Text::Privacy,
        about: Text::SetupPrivacyAbout,
        fields: &[
            Field::BarHistory,
            Field::History,
            Field::ClipboardWrite,
            Field::ClipboardRead,
        ],
    },
    Step {
        title: Text::AskAi,
        about: Text::SetupAiAbout,
        fields: &[
            Field::AiSource,
            Field::AiBuiltinModel,
            Field::AiReasoning,
            Field::AiUrl,
            Field::AiModel,
            Field::AiKey,
            Field::AiRouterModel,
        ],
    },
];

pub const AI_GROUP: usize = 4;
pub const PLUGINS_GROUP: usize = 5;
pub const UPDATES_GROUP: usize = 6;

pub const GROUPS: [Text; 7] = [
    Text::GroupGeneral,
    Text::GroupAppearance,
    Text::GroupTypography,
    Text::GroupTerminal,
    Text::GroupAi,
    Text::GroupPlugins,
    Text::GroupUpdates,
];
pub const FIELDS: [Field; 47] = [
    Language,
    Updates,
    LastTab,
    Topmost,
    BarHistory,
    History,
    ClipboardWrite,
    ClipboardRead,
    LogLevel,
    Theme,
    Glass,
    Sounds,
    SoundPack,
    Vertical,
    PadX,
    PadY,
    TabWidth,
    TabHeight,
    Compact,
    Titles,
    Radius,
    Smooth,
    Scrolling,
    Motion,
    Font,
    Size,
    UiSize,
    Weight,
    Tracking,
    Ligatures,
    Height,
    Fallbacks,
    Smoothing,
    Cursor,
    ProgramBg,
    Confirm,
    Banner,
    Open,
    MkdirCd,
    ToolRulesets,
    AiSource,
    AiBuiltinModel,
    AiReasoning,
    AiUrl,
    AiModel,
    AiKey,
    AiRouterModel,
];

impl Field {
    pub fn group(self) -> usize {
        match self {
            Language | LastTab | Topmost | BarHistory | History | ClipboardWrite
            | ClipboardRead | LogLevel => 0,
            Theme | Glass | Sounds | SoundPack | Vertical | PadX | PadY | TabWidth | TabHeight
            | Compact | Titles | Radius | Smooth | Scrolling | Motion => 1,
            Font | Size | UiSize | Weight | Tracking | Ligatures | Height | Fallbacks
            | Smoothing => 2,
            Cursor | ProgramBg | Confirm | Banner | Open | MkdirCd | ToolRulesets => 3,
            AiSource | AiBuiltinModel | AiReasoning | AiUrl | AiModel | AiKey | AiRouterModel => {
                AI_GROUP
            }
            Updates => UPDATES_GROUP,
        }
    }
    /// The mode a row belongs to, nested below the choice of mode.
    pub fn ai_mode(self) -> Option<AiMode> {
        match self {
            AiBuiltinModel | AiReasoning => Some(AiMode::Builtin),
            AiUrl | AiModel => Some(AiMode::Local),
            AiKey | AiRouterModel => Some(AiMode::OpenRouter),
            _ => None,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Glass => "ui.glass",
            Sounds => "ui.sounds",
            SoundPack => "ui.sound_pack",
            Theme => "ui.theme",
            Language => "ui.language",
            Vertical => "ui.vertical_tabs",
            LastTab => "ui.new_tab_on_last_close",
            Radius => "ui.border_radius",
            Smooth => "ui.smooth_typing",
            Scrolling => "ui.smooth_scrolling",
            Motion => "ui.reduced_motion",
            Font => "terminal.font_family",
            Size => "terminal.font_size",
            Height => "terminal.line_height",
            Fallbacks => "terminal.font_fallbacks",
            Smoothing => "terminal.anti_aliasing",
            Cursor => "terminal.cursor_style",
            Confirm => "terminal.confirm_close",
            Weight => "terminal.font_weight",
            Tracking => "terminal.letter_spacing",
            Ligatures => "terminal.ligatures",
            PadX => "terminal.padding_x",
            PadY => "terminal.padding_y",
            Titles => "ui.tab_title",
            UiSize => "ui.font_size",
            TabWidth => "ui.tab_width",
            TabHeight => "ui.tab_height",
            Compact => "ui.compact",
            Topmost => "ui.always_on_top",
            Updates => "ui.auto_update",
            LogLevel => "terminal.log_level",
            History => "terminal.restore_history",
            BarHistory => "terminal.history",
            ClipboardWrite => "terminal.clipboard_write",
            ClipboardRead => "terminal.clipboard_read",
            Banner => "terminal.banner",
            Open => "terminal.open_command",
            MkdirCd => "terminal.mkdir_cd",
            ToolRulesets => "terminal.tool_rulesets",
            ProgramBg => "terminal.program_background",
            AiSource => "ai.mode",
            AiBuiltinModel => "ai.builtin_model",
            AiReasoning => "ai.reasoning",
            AiUrl => "ai.local_url",
            AiModel => "ai.local_model",
            // Not a setting in the file: the key stays in the credential store.
            AiKey => "ai.openrouter_key",
            AiRouterModel => "ai.openrouter_model",
        }
    }
    pub fn title(self) -> Text {
        match self {
            Glass => Text::GlassTitle,
            Sounds => Text::SoundsTitle,
            SoundPack => Text::SoundPackTitle,
            Theme => Text::ThemeTitle,
            Language => Text::LanguageTitle,
            Vertical => Text::VerticalTitle,
            LastTab => Text::LastTabTitle,
            Radius => Text::RadiusTitle,
            Smooth => Text::SmoothTitle,
            Scrolling => Text::ScrollingTitle,
            Motion => Text::MotionTitle,
            Font => Text::FontTitle,
            Size => Text::SizeTitle,
            Height => Text::HeightTitle,
            Fallbacks => Text::FallbacksTitle,
            Smoothing => Text::SmoothingTitle,
            Cursor => Text::CursorTitle,
            Confirm => Text::ConfirmTitle,
            Weight => Text::WeightTitle,
            Tracking => Text::TrackingTitle,
            Ligatures => Text::LigaturesTitle,
            PadX => Text::PadXTitle,
            PadY => Text::PadYTitle,
            Titles => Text::TitlesTitle,
            UiSize => Text::UiSizeTitle,
            TabWidth => Text::TabWidthTitle,
            TabHeight => Text::TabHeightTitle,
            Compact => Text::CompactTitle,
            Topmost => Text::TopmostTitle,
            Updates => Text::UpdatesTitle,
            LogLevel => Text::LogTitle,
            History => Text::HistoryTitle,
            BarHistory => Text::BarHistoryTitle,
            ClipboardWrite => Text::ClipboardWriteTitle,
            ClipboardRead => Text::ClipboardReadTitle,
            Banner => Text::BannerTitle,
            Open => Text::OpenTitle,
            MkdirCd => Text::MkdirCdTitle,
            ToolRulesets => Text::ToolRulesetsTitle,
            ProgramBg => Text::ProgramBgTitle,
            AiSource => Text::AiModeTitle,
            AiBuiltinModel | AiModel | AiRouterModel => Text::AiModelTitle,
            AiReasoning => Text::AiReasoningTitle,
            AiUrl => Text::AiUrlTitle,
            AiKey => Text::AiKeyTitle,
        }
    }
    pub fn about(self) -> Text {
        match self {
            Glass => Text::GlassAbout,
            Sounds => Text::SoundsAbout,
            SoundPack => Text::SoundPackAbout,
            Theme => Text::ThemeAbout,
            Language => Text::LanguageAbout,
            Vertical => Text::VerticalAbout,
            LastTab => Text::LastTabAbout,
            Radius => Text::RadiusAbout,
            Smooth => Text::SmoothAbout,
            Scrolling => Text::ScrollingAbout,
            Motion => Text::MotionAbout,
            Font => Text::FontAbout,
            Size => Text::SizeAbout,
            Height => Text::HeightAbout,
            Fallbacks => Text::FallbacksAbout,
            Smoothing => Text::SmoothingAbout,
            Cursor => Text::CursorAbout,
            Confirm => Text::ConfirmAbout,
            Weight => Text::WeightAbout,
            Tracking => Text::TrackingAbout,
            Ligatures => Text::LigaturesAbout,
            PadX => Text::PadXAbout,
            PadY => Text::PadYAbout,
            Titles => Text::TitlesAbout,
            UiSize => Text::UiSizeAbout,
            TabWidth => Text::TabWidthAbout,
            TabHeight => Text::TabHeightAbout,
            Compact => Text::CompactAbout,
            Topmost => Text::TopmostAbout,
            Updates => Text::UpdatesAbout,
            LogLevel => Text::LogAbout,
            History => Text::HistoryAbout,
            BarHistory => Text::BarHistoryAbout,
            ClipboardWrite => Text::ClipboardWriteAbout,
            ClipboardRead => Text::ClipboardReadAbout,
            Banner => Text::BannerAbout,
            Open => Text::OpenAbout,
            MkdirCd => Text::MkdirCdAbout,
            ToolRulesets => Text::ToolRulesetsAbout,
            ProgramBg => Text::ProgramBgAbout,
            AiSource => Text::AiModeAbout,
            AiBuiltinModel => Text::AiBuiltinModelAbout,
            AiReasoning => Text::AiReasoningAbout,
            AiUrl => Text::AiUrlAbout,
            AiModel => Text::AiModelAbout,
            AiRouterModel => Text::AiRouterModelAbout,
            AiKey => Text::AiKeyAbout,
        }
    }
    pub fn value(self, s: &Settings) -> String {
        let t = &s.terminal;
        match self {
            Glass => s.ui.glass.to_string(),
            Sounds => s.ui.sounds.to_string(),
            SoundPack => s.ui.sound_pack.clone(),
            Theme => s.ui.theme.clone(),
            Language => s.ui.language.clone(),
            Vertical => s.ui.vertical_tabs.to_string(),
            LastTab => s.ui.new_tab_on_last_close.to_string(),
            Radius => s.ui.border_radius.to_string(),
            Smooth => level(s.ui.smooth_typing),
            Scrolling => level(s.ui.smooth_scrolling),
            Motion => s.ui.reduced_motion.to_string(),
            Font => t.font_family.clone(),
            Size => t.font_size.to_string(),
            Height => t.line_height.to_string(),
            Fallbacks => t.font_fallbacks.join(", "),
            Smoothing => match t.anti_aliasing {
                AntiAliasing::Subpixel => "subpixel",
                AntiAliasing::Grayscale => "grayscale",
            }
            .into(),
            Cursor => match t.cursor_style {
                CursorStyle::Block => "block",
                CursorStyle::Bar => "bar",
                CursorStyle::Underline => "underline",
            }
            .into(),
            Confirm => s.terminal.confirm_close.to_string(),
            Weight => s.terminal.font_weight.to_string(),
            Tracking => s.terminal.letter_spacing.to_string(),
            Ligatures => s.terminal.ligatures.to_string(),
            PadX => s.terminal.padding_x.to_string(),
            PadY => s.terminal.padding_y.to_string(),
            Titles => s.ui.tab_title.to_string(),
            UiSize => s.ui.font_size.to_string(),
            TabWidth => s.ui.tab_width.to_string(),
            TabHeight => s.ui.tab_height.to_string(),
            Compact => s.ui.compact.to_string(),
            Topmost => s.ui.always_on_top.to_string(),
            Updates => s.ui.auto_update.to_string(),
            LogLevel => t.log_level.into(),
            History => t.restore_history.to_string(),
            BarHistory => t.history.to_string(),
            ClipboardWrite => t.clipboard_write.to_string(),
            ClipboardRead => t.clipboard_read.to_string(),
            Banner => t.banner.to_string(),
            Open => t.open_command.to_string(),
            MkdirCd => t.mkdir_cd.to_string(),
            ToolRulesets => t.tool_rulesets.to_string(),
            ProgramBg => t.program_background.to_string(),
            AiSource => match s.ai.mode {
                AiMode::Off => "off",
                AiMode::Builtin => "builtin",
                AiMode::Local => "local",
                AiMode::OpenRouter => "openrouter",
            }
            .into(),
            AiBuiltinModel => s.ai.builtin_model.clone(),
            AiReasoning => match s.ai.reasoning {
                AiReasoning::Off => "off",
                AiReasoning::Low => "low",
                AiReasoning::Medium => "medium",
                AiReasoning::High => "high",
            }
            .into(),
            AiUrl => s.ai.local_url.clone(),
            AiModel => s.ai.local_model.clone(),
            AiRouterModel => s.ai.openrouter_model.clone(),
            AiKey => String::new(),
        }
    }
    pub fn display(self, value: &str, app: &Blitz) -> String {
        match self {
            Language => app.language_name(value),
            Titles => match value {
                "automatic" => app.tr(Text::SourceAutomatic).to_string(),
                "shell" => app.tr(Text::SourceShell).to_string(),
                "folder" => app.tr(Text::SourceFolder).to_string(),
                "path" => app.tr(Text::SourcePath).to_string(),
                "shell-folder" => app.tr(Text::SourceShellfolder).to_string(),
                other => other.to_owned(),
            },
            Cursor => match value {
                "block" => app.tr(Text::CursorBlock).to_string(),
                "bar" => app.tr(Text::CursorBar).to_string(),
                "underline" => app.tr(Text::CursorUnderline).to_string(),
                other => other.to_owned(),
            },
            Smooth | Scrolling => match value {
                "off" => app.tr(Text::LevelOff).to_string(),
                "subtle" => app.tr(Text::LevelSubtle).to_string(),
                "strong" => app.tr(Text::LevelStrong).to_string(),
                other => other.to_owned(),
            },
            Smoothing => match value {
                "subpixel" => app.tr(Text::SmoothingSubpixel).to_string(),
                "grayscale" => app.tr(Text::SmoothingGrayscale).to_string(),
                other => other.to_owned(),
            },
            AiSource => match value {
                "off" => app.tr(Text::LevelOff).to_string(),
                "builtin" => match app.builtin_name() {
                    Some(model) => format!("{} · {model}", app.tr(Text::AiBuiltin)),
                    None => app.tr(Text::AiBuiltin).to_string(),
                },
                "local" => app.tr(Text::AiLocal).to_string(),
                "openrouter" => "OpenRouter".into(),
                other => other.to_owned(),
            },
            AiBuiltinModel => app.builtin_model_label(value),
            AiReasoning => match value {
                "off" => app.tr(Text::LevelOff).to_string(),
                "low" => app.tr(Text::ReasoningLow).to_string(),
                "medium" => app.tr(Text::ReasoningMedium).to_string(),
                "high" => app.tr(Text::ReasoningHigh).to_string(),
                other => other.to_owned(),
            },
            AiModel if value == blitz_ai::FIRST_MODEL => app.tr(Text::AiFirstModel).to_string(),
            AiKey => match app.ai.key {
                crate::ai::KeyState::Saved => app.tr(Text::AiKeySaved).to_string(),
                _ => String::new(),
            },
            _ => value.to_owned(),
        }
    }
    pub fn options(self, app: &Blitz) -> Vec<String> {
        match self {
            SoundPack => app
                .shells
                .sounds
                .iter()
                .map(|(name, _)| name.clone())
                .collect(),
            Theme => app
                .shells
                .themes
                .iter()
                .map(|(name, _)| name.clone())
                .collect(),
            Language => {
                let mut options = vec![blitz_settings::DEFAULT_LANGUAGE.to_owned()];
                for locale in &app.shells.locales {
                    if !options
                        .iter()
                        .any(|code| code.eq_ignore_ascii_case(&locale.locale))
                    {
                        options.push(locale.locale.clone());
                    }
                }
                options
            }
            Font => app
                .shells
                .fonts
                .iter()
                .filter(|font| font.kind == blitz_plugins::FontKind::Monospace)
                .map(|font| font.family.clone())
                .chain([app.tr(Text::CustomFont).to_string()])
                .collect(),
            LogLevel => ["off", "private", "activity"].map(String::from).to_vec(),
            Titles => ["automatic", "shell", "folder", "path", "shell-folder"]
                .map(String::from)
                .to_vec(),
            Cursor => vec!["block".into(), "bar".into(), "underline".into()],
            Smoothing => vec!["subpixel".into(), "grayscale".into()],
            Smooth | Scrolling => ["off", "subtle", "strong"].map(String::from).to_vec(),
            AiSource => ["off", "builtin", "local", "openrouter"]
                .into_iter()
                .filter(|mode| *mode != "builtin" || app.builtin_name().is_some())
                .map(String::from)
                .collect(),
            AiBuiltinModel => app.builtin_models(),
            AiReasoning => ["off", "low", "medium", "high"].map(String::from).to_vec(),
            AiModel | AiRouterModel => app.ai_models(),
            _ => vec![],
        }
    }
    /// Whether the row is a switch, on or off.
    pub fn is_toggle(self) -> bool {
        matches!(
            self,
            Glass
                | Sounds
                | Motion
                | Vertical
                | LastTab
                | Confirm
                | Ligatures
                | Compact
                | Topmost
                | Updates
                | History
                | BarHistory
                | ClipboardWrite
                | ClipboardRead
                | Banner
                | Open
                | MkdirCd
                | ToolRulesets
                | ProgramBg
        )
    }
    pub fn step(self, value: &str, up: bool) -> Option<String> {
        let (step, min, max) = match self {
            Weight => (100.0, 100., 900.),
            Tracking => (0.5, 0., 6.),
            PadX => (1.0, 0., 64.),
            PadY => (1.0, 0., 64.),
            UiSize => (1.0, 10., 16.),
            TabHeight => (1., 26., 44.),
            TabWidth => (5.0, 90., 360.),
            Radius => (1., 0., 13.),
            Size => (1., 6., 40.),
            Height => (0.05, 1., 2.5),
            _ => return None,
        };
        let now = value.parse::<f64>().ok()?;
        let n = (now + if up { step } else { -step }).clamp(min, max);
        Some(((n * 100.).round() / 100.).to_string())
    }
    fn matches(self, query: &str, group: usize, language: &Language) -> bool {
        if query.trim().is_empty() {
            return self.group() == group;
        }
        let group = GROUPS[self.group()];
        let text = format!(
            "{} {} {} {} {} {} {}",
            language.text(group),
            self.key(),
            language.text(self.title()),
            language.text(self.about()),
            group.english(),
            self.title().english(),
            self.about().english(),
        )
        .to_lowercase();
        query
            .split_whitespace()
            .all(|word| text.contains(&word.to_lowercase()))
    }
}

fn level(level: Level) -> String {
    match level {
        Level::Off => "off",
        Level::Subtle => "subtle",
        Level::Strong => "strong",
    }
    .into()
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    #[default]
    Idle,
    Search,
    Group(usize),
    File,
    Shell(Option<usize>),
    Back,
    Next,
    Skip,
    /// Finishes onboarding from the welcome page, with every choice as it stands.
    Defaults,
    PluginInstall,
    /// Opens the folder installed plugins live in.
    PluginsFolder,
    /// Reloads bundled and disk-installed plugins.
    PluginsRefresh,
    /// Shows or hides a plugin's details, by catalog index.
    Plugin(usize),
    PluginSwitch(usize),
    PluginPermission(usize, blitz_plugins::Permission),
    PluginRemove(usize),
    /// A plugin setting's control, by catalog plugin index and setting index.
    PluginSetting(usize, usize),
    /// Resets one plugin setting to its declared default.
    PluginSettingReset(usize, usize),
    /// Checks for an update on the Updates page, or restarts into the ready one.
    Update,
    Control(Field),
    Reset(Field),
}

pub struct Page {
    pub setup: Option<usize>,
    pub preparing: bool,
    pub preparation_error: Option<String>,
    pub group: usize,
    pub focus: Target,
    pub keyboard_navigation: bool,
    pub query: TextEdit,
    pub draft: Option<(Field, TextEdit)>,
    /// The text being edited for a plugin setting, by plugin and setting index.
    pub plugin_draft: Option<((usize, usize), TextEdit)>,
    /// Where each plugin choice control sits, for anchoring its menu.
    pub plugin_anchors: HashMap<(usize, usize), Rc<Cell<Point<Pixels>>>>,
    pub plugin_repo: TextEdit,
    pub plugin_installing: bool,
    pub plugin_status: Option<(bool, String)>,
    /// Ids of the plugins showing their details.
    pub open_plugins: std::collections::HashSet<String>,
    pub scroll: ScrollHandle,
    pub anchors: [Rc<Cell<Point<Pixels>>>; FIELDS.len()],
    pub category_anchor: Rc<Cell<Option<Point<Pixels>>>>,
    pub error: Option<String>,
    pending: VecDeque<(Field, Option<String>)>,
    pub revision: u64,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            setup: None,
            preparing: false,
            preparation_error: None,
            group: 0,
            focus: Target::Idle,
            keyboard_navigation: false,
            query: TextEdit::new(String::new()),
            draft: None,
            plugin_draft: None,
            plugin_anchors: HashMap::new(),
            plugin_repo: TextEdit::new(String::new()),
            plugin_installing: false,
            plugin_status: None,
            open_plugins: Default::default(),
            scroll: ScrollHandle::new(),
            anchors: std::array::from_fn(|_| Default::default()),
            category_anchor: Default::default(),
            error: None,
            pending: VecDeque::new(),
            revision: 0,
        }
    }
}
impl Page {
    pub fn setup_step(&mut self, index: usize) {
        self.clear_search();
        self.preparation_error = None;
        self.setup = Some(index);
        // Enter walks through onboarding with every default; Tab reaches the choices.
        self.focus = Target::Next;
    }

    pub fn shell_step(&self) -> bool {
        self.setup == Some(SHELL_STEP)
    }

    pub fn select_group(&mut self, group: usize) {
        self.setup = None;
        self.preparation_error = None;
        self.clear_search();
        self.group = group;
        self.focus = Target::Group(group);
    }

    pub fn move_group(&mut self, back: bool) {
        let count = GROUPS.len();
        let step = if back { count - 1 } else { 1 };
        self.select_group((self.group + step) % count);
        self.keyboard_navigation = true;
    }

    /// The rows to show. A match that the current mode hides shows the choice of mode instead.
    pub fn fields<'a>(
        &'a self,
        language: &'a Language,
        settings: &Settings,
    ) -> impl Iterator<Item = Field> + 'a {
        let query = self.query.text.trim();
        let mode = self.value(AiSource, settings);
        let shown = move |f: Field| match f.ai_mode() {
            Some(AiMode::Builtin) => mode == "builtin",
            Some(AiMode::Local) => mode == "local",
            Some(AiMode::OpenRouter) => mode == "openrouter",
            _ => true,
        };
        let exact = FIELDS
            .into_iter()
            .find(|f| f.key().eq_ignore_ascii_case(query));
        let matches = move |f: Field| match (self.setup, exact) {
            (Some(i), _) => STEPS[i].fields.contains(&f),
            (_, Some(field)) => f == field,
            _ => f.matches(query, self.group, language),
        };
        FIELDS.into_iter().filter(move |&f| {
            let hidden_match = || FIELDS.into_iter().any(|c| !shown(c) && matches(c));
            shown(f) && (matches(f) || (f == AiSource && hidden_match()))
        })
    }
    pub fn focus_search(&mut self) {
        self.setup = None;
        self.draft = None;
        self.plugin_draft = None;
        self.focus = Target::Search;
        self.query.move_to(0, false);
        self.query.move_to(self.query.text.len(), true);
    }
    /// Wait for platform text input so shortcuts, dead keys and IME compose correctly.
    pub fn type_to_search(&mut self, text: &str) {
        if self.setup.is_none()
            && self.focus != Target::Search
            && self.focus != Target::PluginInstall
            && self.draft.is_none()
            && self.plugin_draft.is_none()
            && text.chars().any(|c| !c.is_control())
        {
            self.focus_search();
            self.scroll.set_offset(Point::default());
        }
    }

    pub fn clear_search(&mut self) {
        self.query = TextEdit::new(String::new());
        self.focus = Target::Idle;
        self.draft = None;
        self.plugin_draft = None;
        self.scroll.set_offset(Point::default());
    }
    pub fn value(&self, field: Field, s: &Settings) -> String {
        self.pending
            .iter()
            .rev()
            .find(|(f, _)| *f == field)
            .map(|(_, v)| {
                v.clone()
                    .unwrap_or_else(|| field.value(&Settings::default()))
            })
            .unwrap_or_else(|| field.value(s))
    }
    pub fn writing(&self) -> bool {
        !self.pending.is_empty()
    }
}

impl Blitz {
    pub fn commit_setting(&mut self, cx: &mut Context<Self>) {
        self.commit_plugin_draft(cx);
        if let Some((field, edit)) = self.settings.draft.take() {
            let value = edit.text.trim().to_owned();
            if value != self.settings.value(field, &self.config.settings) {
                self.save_setting(field, Some(value), cx);
            }
            cx.notify();
        }
    }
    /// Commits a plugin text setting being edited (Enter or blur); Escape cancels instead
    /// by dropping the draft without calling this.
    pub fn commit_plugin_draft(&mut self, cx: &mut Context<Self>) {
        if let Some(((plugin_index, setting_index), edit)) = self.settings.plugin_draft.take() {
            let value = edit.text.trim().to_owned();
            if let Some((plugin, setting)) = self.plugin_setting_at(plugin_index, setting_index)
                && value != self.plugin_setting_value(&plugin.id, &setting)
            {
                self.save_plugin_setting(&plugin.id, &setting, value, cx);
            }
            cx.notify();
        }
    }
    /// One plugin setting by catalog and setting index, cloned for use across borrows.
    pub fn plugin_setting_at(
        &self,
        plugin_index: usize,
        setting_index: usize,
    ) -> Option<(blitz_plugins::PluginInfo, blitz_plugins::SettingSpec)> {
        let plugin = self.shells.plugins.get(plugin_index)?;
        let setting = plugin.settings.get(setting_index)?;
        Some((plugin.clone(), setting.clone()))
    }
    /// Stores one plugin setting in prefs, off the UI thread like other menu choices.
    /// Storing the declared default removes the stored entry.
    pub fn save_plugin_setting(
        &mut self,
        plugin_id: &str,
        setting: &blitz_plugins::SettingSpec,
        value: String,
        cx: &mut Context<Self>,
    ) {
        self.config
            .prefs
            .set_plugin_setting(plugin_id, &setting.key, &value, &setting.default);
        self.config.save_prefs(cx);
    }
    /// Whether a plugin setting stands away from its declared default (Reset shows then).
    pub fn plugin_setting_changed(
        &self,
        plugin_id: &str,
        setting: &blitz_plugins::SettingSpec,
    ) -> bool {
        self.plugin_setting_value(plugin_id, setting) != setting.default
    }
    pub fn choose_plugin_setting(
        &mut self,
        plugin_index: usize,
        setting_index: usize,
        choice_index: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some((plugin, setting)) = self.plugin_setting_at(plugin_index, setting_index)
            && let Some(choice) = setting.choices.get(choice_index)
            && choice.value != self.plugin_setting_value(&plugin.id, &setting)
        {
            let value = choice.value.clone();
            self.save_plugin_setting(&plugin.id, &setting, value, cx);
        }
        cx.notify();
    }
    pub fn choose_setting(&mut self, field: Field, index: usize, cx: &mut Context<Self>) {
        let options = field.options(self);
        if field == Font && index + 1 == options.len() {
            self.edit_setting(field);
        } else if let Some(value) = options.get(index)
            && *value != self.settings.value(field, &self.config.settings)
        {
            self.save_setting(field, Some(value.clone()), cx);
        }
    }
    /// Whether a row offers Reset.
    pub fn setting_changed(&self, field: Field) -> bool {
        if field == AiKey {
            return self.ai.key == crate::ai::KeyState::Saved;
        }
        self.settings.value(field, &self.config.settings) != field.value(&Settings::default())
    }
    pub fn edit_setting(&mut self, field: Field) {
        let value = self.settings.value(field, &self.config.settings);
        self.settings.draft = Some((field, TextEdit::new(value)));
    }
    pub fn activate_setting(
        &mut self,
        target: Target,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        self.commit_setting(cx);
        self.settings.focus = target;
        match target {
            Target::Idle => return,
            Target::Search => self.settings.focus_search(),
            Target::Group(i) => {
                if let Some(position) = self.settings.category_anchor.get() {
                    self.menu = Some(crate::Menu::categories(
                        position,
                        self.settings.group,
                        &self.language,
                    ));
                } else {
                    self.settings.select_group(i);
                }
            }
            Target::Shell(choice) => {
                if choice.is_none_or(|i| i < self.shells.shells.len()) {
                    self.choose_shell(choice, cx);
                }
            }
            Target::Defaults => self.prepare_setup(window, cx),
            Target::Back | Target::Next | Target::Skip => {
                let Some(i) = self.settings.setup else { return };
                if target == Target::Back {
                    self.settings.setup_step(i.saturating_sub(1));
                } else if target == Target::Next && i + 1 < STEPS.len() {
                    self.settings.setup_step(i + 1);
                } else if target == Target::Next {
                    self.prepare_setup(window, cx);
                } else if !self.gated() {
                    self.settings.setup = None;
                    self.fetch_fonts(cx);
                    self.close(SETTINGS, window);
                }
            }
            Target::File => self.open_settings_file(cx),
            Target::PluginInstall => {}
            Target::PluginsFolder => self.open_plugins_folder(cx),
            Target::PluginsRefresh => self.reload_plugins(cx),
            Target::PluginSetting(plugin_index, setting_index) => {
                let Some((plugin, setting)) = self.plugin_setting_at(plugin_index, setting_index)
                else {
                    return;
                };
                use blitz_plugins::SettingKind;
                match setting.kind {
                    SettingKind::Toggle => {
                        let on = self.plugin_setting_value(&plugin.id, &setting) == "true";
                        let next = (!on).to_string();
                        self.save_plugin_setting(&plugin.id, &setting, next, cx);
                    }
                    SettingKind::Text => {
                        let value = self.plugin_setting_value(&plugin.id, &setting);
                        self.settings.plugin_draft =
                            Some(((plugin_index, setting_index), TextEdit::new(value)));
                    }
                    SettingKind::Choice => {
                        let anchor = self
                            .settings
                            .plugin_anchors
                            .entry((plugin_index, setting_index))
                            .or_default()
                            .get();
                        self.menu = Some(self.plugin_choices(
                            plugin_index,
                            setting_index,
                            &plugin,
                            &setting,
                            anchor,
                        ));
                    }
                }
            }
            Target::PluginSettingReset(plugin_index, setting_index) => {
                self.settings.focus = Target::PluginSetting(plugin_index, setting_index);
                if let Some((plugin, setting)) = self.plugin_setting_at(plugin_index, setting_index)
                {
                    let default = setting.default.clone();
                    self.save_plugin_setting(&plugin.id, &setting, default, cx);
                }
            }
            Target::Plugin(index)
            | Target::PluginSwitch(index)
            | Target::PluginPermission(index, _)
            | Target::PluginRemove(index) => {
                let Some(plugin) = self.shells.plugins.get(index).cloned() else {
                    return;
                };
                match target {
                    Target::PluginSwitch(_) => self.toggle_plugin_enabled(&plugin, cx),
                    Target::PluginPermission(_, permission) => self.toggle_plugin_permission(
                        &plugin.id,
                        permission,
                        plugin.is_bundled(),
                        cx,
                    ),
                    Target::PluginRemove(_) => {
                        self.settings.focus = Target::Idle;
                        self.uninstall_plugin(plugin.id, cx);
                    }
                    _ => {
                        let open = &mut self.settings.open_plugins;
                        if !open.remove(&plugin.id) {
                            open.insert(plugin.id);
                        }
                    }
                }
            }
            Target::Reset(field) => {
                self.settings.focus = Target::Control(field);
                self.save_setting(field, None, cx);
            }
            Target::Update => {
                let updater = cx.global::<crate::update::Updater>().clone();
                if matches!(updater.phase(), crate::update::Phase::Ready { .. }) {
                    cx.defer(crate::update::restart);
                } else {
                    updater.check_now();
                }
            }
            Target::Control(field) => match field {
                _ if field.is_toggle() => {
                    let on = self.settings.value(field, &self.config.settings) == "true";
                    self.save_setting(field, Some((!on).to_string()), cx);
                }
                Radius | Size | Height | UiSize | Weight | Tracking | PadX | PadY | TabWidth
                | TabHeight | Fallbacks | AiUrl | AiKey => self.edit_setting(field),
                AiModel | AiRouterModel => self.choose_model(field, cx),
                _ => {
                    self.menu =
                        Some(self.choices(field, self.settings.anchors[field as usize].get()))
                }
            },
        }
        cx.notify();
    }
    pub fn step_setting(&mut self, field: Field, up: bool, cx: &mut Context<Self>) {
        let value = self
            .settings
            .draft
            .take()
            .filter(|(f, _)| *f == field)
            .map(|(_, e)| e.text)
            .unwrap_or_else(|| self.settings.value(field, &self.config.settings));
        if let Some(next) = field.step(&value, up) {
            self.settings.focus = Target::Control(field);
            self.save_setting(field, Some(next), cx);
        }
        cx.notify();
    }
    /// The plugins worth managing here, with their catalog index: those that run code and those
    /// the user installed. Themes, fonts, shells, sounds and languages that come with Blitz are
    /// chosen in their own settings.
    pub fn managed_plugins(&self) -> Vec<(usize, &blitz_plugins::PluginInfo)> {
        let mut plugins: Vec<_> = self
            .shells
            .plugins
            .iter()
            .enumerate()
            .filter(|(_, plugin)| {
                plugin.is_wasm
                    || plugin.has_tools
                    || !plugin.settings.is_empty()
                    || !plugin.is_bundled()
            })
            .collect();
        plugins.sort_by(|(_, a), (_, b)| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        plugins
    }
    pub fn focus_next_setting(&mut self, back: bool) {
        let mut order = if self.settings.setup.is_some() {
            Vec::new()
        } else {
            vec![
                Target::Search,
                Target::File,
                Target::Group(self.settings.group),
            ]
        };
        let problems = self.problems();
        // The welcome page leads with its buttons; the language sits under them.
        let welcome = self.settings.setup == Some(WELCOME_STEP);
        if welcome {
            order.extend([Target::Next, Target::Defaults]);
        }

        for f in self.settings.fields(&self.language, &self.config.settings) {
            order.push(Target::Control(f));
            // The welcome page shows the language without its row, so without a Reset.
            let changed =
                self.setting_changed(f) || problems.iter().any(|problem| problem.key == f.key());
            if changed && !welcome {
                order.push(Target::Reset(f));
            }
        }
        if self.settings.shell_step() {
            order.push(Target::Shell(None));
            order.extend((0..self.shells.shells.len()).map(|i| Target::Shell(Some(i))));
        }
        if let Some(i) = self.settings.setup {
            if i > 0 {
                order.push(Target::Back);
            }
            if !self.gated() {
                order.push(Target::Skip);
            }
            if !welcome {
                order.push(Target::Next);
            }
        } else if self.settings.group == UPDATES_GROUP && self.settings.query.text.trim().is_empty()
        {
            order.push(Target::Update);
        } else if self.settings.group == PLUGINS_GROUP && self.settings.query.text.trim().is_empty()
        {
            order.extend([
                Target::PluginInstall,
                Target::PluginsFolder,
                Target::PluginsRefresh,
            ]);
            for (index, plugin) in self.managed_plugins() {
                order.extend([Target::Plugin(index), Target::PluginSwitch(index)]);
                if self.settings.open_plugins.contains(&plugin.id) {
                    let permissions = plugin.permissions.iter().filter(|p| p.is_implemented());
                    order.extend(permissions.map(|&p| Target::PluginPermission(index, p)));
                    for (setting_index, setting) in plugin.settings.iter().enumerate() {
                        order.push(Target::PluginSetting(index, setting_index));
                        if self.plugin_setting_changed(&plugin.id, setting) {
                            order.push(Target::PluginSettingReset(index, setting_index));
                        }
                    }
                    if !plugin.is_bundled() {
                        order.push(Target::PluginRemove(index));
                    }
                }
            }
        }
        let i = order
            .iter()
            .position(|&t| t == self.settings.focus)
            .unwrap_or(if back { 0 } else { order.len() - 1 });
        let next = order[if back {
            (i + order.len() - 1) % order.len()
        } else {
            (i + 1) % order.len()
        }];
        if let Target::Control(f) | Target::Reset(f) = next
            && let Some(i) = self
                .settings
                .fields(&self.language, &self.config.settings)
                .position(|field| field == f)
        {
            // The look page puts its preview above the rows.
            let lead = if self.settings.setup == Some(LOOK_STEP) {
                2
            } else {
                1
            };
            self.settings.scroll.scroll_to_item(i + lead);
        }
        // The message comes first in the list, then the install field, then one item per plugin.
        match next {
            // The message comes first, then the system's shell and the others.
            Target::Shell(choice) => self
                .settings
                .scroll
                .scroll_to_item(choice.map_or(1, |i| i + 2)),
            // The message comes first, then the install field, the heading and the plugins.
            Target::PluginInstall => self.settings.scroll.scroll_to_item(1),
            Target::PluginsFolder | Target::PluginsRefresh => {
                self.settings.scroll.scroll_to_item(2)
            }
            // The message comes first, then the Automatic updates row, then the check row.
            Target::Update => self.settings.scroll.scroll_to_item(2),
            Target::Plugin(i)
            | Target::PluginSwitch(i)
            | Target::PluginPermission(i, _)
            | Target::PluginSetting(i, _)
            | Target::PluginSettingReset(i, _)
            | Target::PluginRemove(i) => {
                if let Some(row) = self
                    .managed_plugins()
                    .into_iter()
                    .position(|(index, _)| index == i)
                {
                    self.settings.scroll.scroll_to_item(row + 3);
                }
            }
            _ => {}
        }
        self.settings.focus = next;
        self.settings.keyboard_navigation = true;
        if next == Target::Search {
            self.settings.focus_search()
        }
    }
    // Serialize read-modify-write operations, including rapid repeats on the steppers.
    fn save_setting(&mut self, field: Field, value: Option<String>, cx: &mut Context<Self>) {
        if field == AiKey {
            return self.save_ai_key(value, cx);
        }
        let Some(path) = self.config.settings_path.clone() else {
            self.settings.error = Some(self.tr(Text::NoConfigDir).to_string());
            return;
        };
        self.settings.error = None;
        self.settings.pending.push_back((field, value));
        if self.settings.pending.len() > 1 {
            return;
        }
        cx.spawn(async move |view, cx| {
            loop {
                let Ok(Some((field, input))) =
                    view.read_with(cx, |app, _| app.settings.pending.front().cloned())
                else {
                    break;
                };
                let file = path.clone();
                let result = cx
                    .background_executor()
                    .spawn(
                        async move { blitz_settings::update(&file, field.key(), input.as_deref()) },
                    )
                    .await;
                let more = view.update(cx, |app, cx| {
                    app.settings.pending.pop_front();
                    app.settings.revision += 1;
                    match result {
                        Ok(loaded) => {
                            app.config.apply(Ok(loaded));
                            cx.global::<crate::builtin::Builtin>().configure(
                                &app.config.settings.ai.builtin_model,
                                app.config.settings.ai.reasoning,
                            );
                            app.refresh_language();
                            app.fetch_fonts(cx);
                        }
                        Err(err) => {
                            let setting = app.tr(field.title()).to_string();
                            let error = err.to_string();
                            let message = app.format(
                                Text::CouldNotSave,
                                &[("setting", &setting), ("error", &error)],
                            );
                            app.settings.error = Some(message);
                        }
                    }
                    cx.notify();
                    app.settings.writing()
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Opens the folder installed plugins live in with the system's file manager, creating it
    /// first so the button works before any plugin is installed.
    fn open_plugins_folder(&mut self, cx: &mut Context<Self>) {
        let opened = blitz_plugins::install::plugins_dir()
            .ok_or_else(|| "No data folder was found".to_owned())
            .and_then(|dir| {
                std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
                Ok(dir)
            });
        match opened {
            Ok(dir) => cx.open_with_system(&dir),
            Err(error) => {
                let msg = self.format(Text::PluginsFolderFailed, &[("error", &error)]);
                self.settings.plugin_status = Some((true, msg));
                cx.notify();
            }
        }
    }

    /// Downloads and installs a plugin from a GitHub repository off the UI thread.
    pub fn install_plugin_from_repo(&mut self, cx: &mut Context<Self>) {
        if self.settings.plugin_installing {
            return;
        }
        let repo = self.settings.plugin_repo.text.trim().to_owned();
        if repo.is_empty() {
            return;
        }
        self.settings.plugin_installing = true;
        self.settings.plugin_status = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { blitz_plugins::install::install_github(&repo) })
                .await;
            let _ = view.update(cx, |app, cx| {
                app.settings.plugin_installing = false;
                match result {
                    Ok(installed) => {
                        let msg = app
                            .format(Text::PluginInstalled, &[("name", &installed.manifest.name)]);
                        app.settings.plugin_repo = TextEdit::new(String::new());
                        app.settings.plugin_status = Some((false, msg));
                        // Show what the plugin asks for, ready to allow.
                        app.settings.open_plugins.insert(installed.manifest.id);
                        app.reload_plugins(cx);
                    }
                    Err(err) => {
                        app.settings.plugin_status = Some((true, err.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Uninstalls a user-installed plugin and reloads the plugin catalog.
    fn uninstall_plugin(&mut self, plugin_id: String, cx: &mut Context<Self>) {
        if let Err(err) = blitz_plugins::install::uninstall(&plugin_id) {
            self.settings.plugin_status = Some((true, err.to_string()));
            cx.notify();
            return;
        }
        self.config.prefs.forget_plugin(&plugin_id);
        self.config.save_prefs(cx);
        self.settings.plugin_status = None;
        self.reload_plugins(cx);
    }

    /// Enables or disables a plugin.
    fn toggle_plugin_enabled(
        &mut self,
        plugin: &blitz_plugins::PluginInfo,
        cx: &mut Context<Self>,
    ) {
        let next = !self.config.prefs.plugin_enabled(&plugin.id);
        self.config.prefs.set_plugin_enabled(&plugin.id, next);
        self.config.save_prefs(cx);
        // A switched-on tool downloads now, so the next new tab has it.
        self.prepare_tools(cx);
        if plugin.is_bundled() {
            self.sync_plugin_permissions();
        } else {
            // Its themes and sounds join or leave the catalog.
            let switches = std::mem::take(&mut self.ui.plugin_switches);
            self.reload_plugins(cx);
            self.ui.plugin_switches = switches;
        }
        cx.notify();
    }

    /// Explicitly grants or revokes one permission for a plugin.
    fn toggle_plugin_permission(
        &mut self,
        plugin_id: &str,
        permission: blitz_plugins::Permission,
        bundled: bool,
        cx: &mut Context<Self>,
    ) {
        let next = !self
            .config
            .prefs
            .permission_granted(plugin_id, permission.key(), bundled);
        self.config
            .prefs
            .set_permission(plugin_id, permission.key(), next);
        self.config.save_prefs(cx);
        self.sync_plugin_permissions();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn category_arrows_wrap_clear_search_and_keep_focus_on_the_strip() {
        let mut page = Page::default();
        page.query.text = "font".into();
        page.move_group(true);
        assert_eq!(page.group, GROUPS.len() - 1);
        assert!(page.query.text.is_empty());
        assert_eq!(page.focus, Target::Group(page.group));
        page.move_group(false);
        assert_eq!(page.focus, Target::Group(0));
    }

    #[test]
    fn setup_limits_fields_and_keeps_pending_choices_across_steps() {
        let mut page = Page::default();
        let language = Language::english();
        let settings = Settings::default();
        let visible = |page: &Page| page.fields(&language, &settings).collect::<Vec<_>>();
        page.query.text = "font".into();
        page.setup_step(WELCOME_STEP);
        assert_eq!(visible(&page), [Field::Language]);
        assert_eq!(page.focus, Target::Next);
        page.type_to_search("x");
        assert!(page.query.text.is_empty());
        page.setup_step(SHELL_STEP);
        assert!(visible(&page).is_empty() && page.shell_step());
        page.setup_step(LOOK_STEP);
        assert_eq!(visible(&page), [Theme, Font, Size]);
        page.setup_step(LOOK_STEP + 1);
        assert_eq!(
            visible(&page),
            [BarHistory, History, ClipboardWrite, ClipboardRead]
        );
        page.setup_step(LOOK_STEP + 2);
        assert_eq!(visible(&page), [AiSource]);
        page.pending.push_back((AiSource, Some("local".into())));
        page.setup_step(LOOK_STEP + 1);
        page.setup_step(LOOK_STEP + 2);
        assert_eq!(visible(&page), [AiSource, AiUrl, AiModel]);
        page.select_group(PLUGINS_GROUP);
        assert!(page.setup.is_none());
        assert!(visible(&page).is_empty());
    }

    #[test]
    fn typing_activates_search_without_stealing_edits_or_reselecting_the_query() {
        let mut page = Page::default();
        page.type_to_search("\n");
        assert_eq!(page.focus, Target::Idle);
        page.type_to_search("字");
        assert_eq!(page.focus, Target::Search);
        page.query.text = "字".into();
        page.query.move_to(3, false);
        page.type_to_search("体");
        assert_eq!(page.query.selection, 3..3);
        page.clear_search();
        assert_eq!(page.focus, Target::Idle);
        page.focus = Target::Control(Size);
        page.draft = Some((Size, TextEdit::new("12".into())));
        page.type_to_search("4");
        assert_eq!(page.focus, Target::Control(Size));
        assert!(page.draft.is_some());
    }

    #[test]
    fn repeated_steps_use_the_latest_pending_value_until_the_file_catches_up() {
        let mut page = Page::default();
        let current = Settings::default();
        for _ in 0..3 {
            let next = Size.step(&page.value(Size, &current), true);
            page.pending.push_back((Size, next));
        }
        assert_eq!(page.value(Size, &current), "15");
        page.pending.push_back((Size, None));
        assert_eq!(page.value(Size, &current), "12");
    }

    #[test]
    fn every_control_is_findable_by_its_exact_toml_key() {
        let language = Language::english();
        for f in FIELDS {
            let key = f.key();
            let mut settings = Settings::default();
            settings.ai.mode = f.ai_mode().unwrap_or_default();
            let mut page = Page::default();
            page.query.text = key.into();
            assert_eq!(page.fields(&language, &settings).collect::<Vec<_>>(), [f]);
        }
    }

    #[test]
    fn search_crosses_groups_and_clearing_it_restores_the_category() {
        let language = Language::english();
        let settings = Settings::default();
        let mut page = Page::default();
        page.query.text = "glass".into();
        assert_eq!(
            page.fields(&language, &settings).collect::<Vec<_>>(),
            [Glass]
        );
        page.query.text = "TERMINAL font_size".into();
        assert_eq!(
            page.fields(&language, &settings).collect::<Vec<_>>(),
            [Size]
        );
        page.clear_search();
        assert_eq!(
            page.fields(&language, &settings).collect::<Vec<_>>(),
            [
                Language,
                LastTab,
                Topmost,
                BarHistory,
                History,
                ClipboardWrite,
                ClipboardRead,
                LogLevel
            ]
        );
        page.select_group(UPDATES_GROUP);
        assert_eq!(
            page.fields(&language, &settings).collect::<Vec<_>>(),
            [Updates]
        );
        page.query.text = "automatic updates".into();
        assert_eq!(
            page.fields(&language, &settings).collect::<Vec<_>>(),
            [Updates]
        );
    }
    #[test]
    fn ai_rows_follow_the_mode_and_hidden_ones_lead_to_it() {
        let language = Language::english();
        let mut settings = Settings::default();
        let mut page = Page {
            group: AI_GROUP,
            ..Page::default()
        };
        let fields = |page: &Page, settings: &Settings| -> Vec<Field> {
            page.fields(&language, settings).collect()
        };
        assert_eq!(fields(&page, &settings), [AiSource]);
        settings.ai.mode = AiMode::Builtin;
        assert_eq!(
            fields(&page, &settings),
            [AiSource, AiBuiltinModel, AiReasoning]
        );
        settings.ai.mode = AiMode::Local;
        assert_eq!(fields(&page, &settings), [AiSource, AiUrl, AiModel]);
        settings.ai.mode = AiMode::OpenRouter;
        assert_eq!(fields(&page, &settings), [AiSource, AiKey, AiRouterModel]);
        page.query.text = "ai.local_url".into();
        assert_eq!(fields(&page, &settings), [AiSource]);
    }
    #[test]
    fn step_values_stay_within_limits_and_avoid_float_noise() {
        assert_eq!(Radius.step("0", false).as_deref(), Some("0"));
        assert_eq!(Height.step("1.35", true).as_deref(), Some("1.4"));
        assert_eq!(Size.step("6", false).as_deref(), Some("6"));
    }
}
