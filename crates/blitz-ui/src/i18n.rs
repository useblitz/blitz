//! Interface strings and their plugin-supplied translations.
//!
//! English is built into the binary. Localization plugins contribute flat message tables under
//! a language tag; lookups fall back to English for missing keys or placeholder mismatches.
//! Every visible interface string goes through [`Text`], so missing translations are caught by
//! compile-time exhaustiveness and tests.

use std::collections::{BTreeMap, BTreeSet};

use blitz_plugins::{Catalog, Locale};
use gpui::SharedString;

use crate::Blitz;

macro_rules! texts {
    ($($variant:ident => ($key:literal, $english:literal $(,)?),)+) => {
        /// A user-facing interface message.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Text {
            $($variant,)+
        }

        impl Text {
            /// Every message, for completeness and placeholder tests.
            pub const ALL: &'static [Text] = &[$(Text::$variant,)+];

            /// The stable key used in localization plugins.
            pub fn key(self) -> &'static str {
                match self {
                    $(Text::$variant => $key,)+
                }
            }

            /// The built-in English text, also the fallback for missing translations.
            pub fn english(self) -> &'static str {
                match self {
                    $(Text::$variant => $english,)+
                }
            }
        }
    };
}

texts! {
    GroupAi => ("ai.group", "AI"),
    AskAi => ("ai.ask_ai", "Ask AI"),
    AskAiSelection => ("ai.ask_ai_selection", "Ask AI about selection"),
    AiAsk => ("ai.ask", "Ask"),
    AiInsert => ("ai.insert", "Insert"),
    AiApply => ("ai.apply", "Apply"),
    AiAskPrompt => ("ai.prompt", "What do you want to do?"),
    AiAskSelection => ("ai.prompt_selection", "Explain this, or ask about it"),
    AiExplain => ("ai.explain", "Explain this output. If it shows an error, give a command that fixes it."),
    AiThinking => ("ai.thinking", "Thinking…"),
    AiSelectionLines => ("ai.selection_lines", "Selection, lines: {count}"),
    AiLineChanged => ("ai.line_changed", "The prompt changed, so nothing was inserted. Copy the command instead."),
    AiFirstModel => ("ai.first_model", "First available model"),
    AiLocal => ("ai.local", "Local"),
    AiBuiltin => ("ai.builtin", "Built-in"),
    AiStarting => ("ai.starting", "Starting {model}…"),
    AiBuiltinFailed => ("ai.builtin_failed", "{model} could not start: {error}"),
    AiNoBuiltin => ("ai.no_builtin", "No built-in model runs on this computer. Choose another source in Settings."),
    AiLoadingModels => ("ai.loading_models", "Loading models…"),
    AiKeySaved => ("ai.key_saved", "Saved"),
    AiModeTitle => ("ai.mode_title", "Ask AI"),
    AiModeAbout => ("ai.mode_about", "Ask for a command or an explanation at the cursor. Off sends nothing. Your question, the line you typed and any attached selection go to the chosen source. Built-in downloads a model of a few gigabytes once and runs it on this computer."),
    AiUrlTitle => ("ai.url_title", "Server address"),
    AiUrlAbout => ("ai.url_about", "An OpenAI-compatible API. Ollama uses port 11434, LM Studio 1234 and llama.cpp 8080."),
    AiModelTitle => ("ai.model_title", "Model"),
    AiModelAbout => ("ai.model_about", "A model installed on your server."),
    AiBuiltinModelAbout => ("ai.builtin_model_about", "Downloaded once and run on this computer. Each model uses a different size and speed."),
    AiReasoningTitle => ("ai.reasoning_title", "Reasoning"),
    AiReasoningAbout => ("ai.reasoning_about", "How long a thinking model reasons before answering. Higher can improve harder answers but responds more slowly."),
    ReasoningLow => ("ai.reasoning_low", "Low"),
    ReasoningMedium => ("ai.reasoning_medium", "Medium"),
    ReasoningHigh => ("ai.reasoning_high", "High"),
    AiRouterModelAbout => ("ai.router_model_about", "Prices differ by model and are billed by OpenRouter."),
    AiKeyTitle => ("ai.key_title", "OpenRouter API key"),
    AiKeyAbout => ("ai.key_about", "Kept in your system's credential store, not in the settings file."),
    AiOffline => ("ai.offline", "OpenRouter could not be reached. Check your connection."),
    AiUnreachable => ("ai.unreachable", "No server answered at {url}. Is it running?"),
    AiTimedOut => ("ai.timed_out", "The model took too long to answer. Try again or choose a faster one."),
    AiBadKey => ("ai.bad_key", "OpenRouter needs a valid API key. Add one in Settings."),
    AiRefused => ("ai.refused", "The server refused access."),
    AiNoCredit => ("ai.no_credit", "Your OpenRouter account is out of credit."),
    AiRateLimited => ("ai.rate_limited", "Too many requests. Wait a moment and try again."),
    AiNoModel => ("ai.no_model", "The server has no model installed."),
    AiServerSaid => ("ai.server_said", "The server said: {message}"),
    AiUnreadable => ("ai.unreadable", "The model's answer could not be read. Try again or choose another model."),
    SourceAutomatic => ("settings.title_automatic", "Automatic"),
    SourceShell => ("settings.title_shell", "Shell"),
    SourceFolder => ("settings.title_folder", "Folder"),
    SourcePath => ("settings.title_path", "Full path"),
    SourceShellfolder => ("settings.title_shell_folder", "Shell and folder"),
    TabHeightTitle => ("settings.tabheight_title", "Tab height"),
    TabHeightAbout => ("settings.tabheight_about", "Height of horizontal and vertical tabs in pixels."),
    ConfirmTitle => ("settings.confirm_title", "Confirm close"),
    ConfirmAbout => ("settings.confirm_about", "Ask before closing a shell with child processes."),
    WeightTitle => ("settings.weight_title", "Font weight"),
    WeightAbout => ("settings.weight_about", "Terminal font weight from 100 to 900."),
    TrackingTitle => ("settings.tracking_title", "Letter spacing"),
    TrackingAbout => ("settings.tracking_about", "Extra pixels between terminal cells."),
    LigaturesTitle => ("settings.ligatures_title", "Ligatures"),
    LigaturesAbout => ("settings.ligatures_about", "Allow the terminal font to combine characters."),
    PadXTitle => ("settings.padx_title", "Horizontal padding"),
    PadXAbout => ("settings.padx_about", "Space on each side of a pane in pixels."),
    PadYTitle => ("settings.pady_title", "Vertical padding"),
    PadYAbout => ("settings.pady_about", "Space above and below a pane in pixels."),
    TitlesTitle => ("settings.titles_title", "Automatic tab title"),
    TitlesAbout => ("settings.titles_about", "Choose the source for tabs without a manual name."),
    UiSizeTitle => ("settings.uisize_title", "Interface font size"),
    UiSizeAbout => ("settings.uisize_about", "Interface text size in pixels."),
    TabWidthTitle => ("settings.tabwidth_title", "Tab width"),
    TabWidthAbout => ("settings.tabwidth_about", "Maximum horizontal tab width in pixels."),
    CompactTitle => ("settings.compact_title", "Compact mode"),
    CompactAbout => ("settings.compact_about", "Reduce padding and reveal tabs near the top or left edge."),
    TopmostTitle => ("settings.topmost_title", "Always on top"),
    TopmostAbout => ("settings.topmost_about", "Keep Blitz above other windows on Windows."),
    CloseRunning => ("settings.close_running", "Close with processes still running?"),
    CloseWarning => ("settings.close_warning", "Closing may interrupt work and discard unsaved changes."),
    KeepOpen => ("settings.keep_open", "Cancel"),
    CloseAnyway => ("settings.close_anyway", "Close anyway"),

    Settings => ("general.settings", "Settings"),
    CommandBar => ("bar.title", "Command Bar"),
    SearchCommands => ("bar.commands", "Search commands"),
    SearchHistory => ("bar.search_history", "Search command history"),
    SearchDirectoryHistory => ("bar.search_directories", "Search directory history"),
    HistoryMode => ("bar.history", "Command history"),
    DirectoryHistoryMode => ("bar.directories", "Directory history"),
    CommandsMode => ("bar.actions", "Commands"),
    RunHint => ("bar.run", "Enter to run"),
    InsertHint => ("bar.insert", "Enter to insert"),
    EmptyHistory => ("bar.empty", "No saved commands found"),
    EmptyDirectoryHistory => ("bar.empty_directories", "No visited directories yet"),
    LoadingHistory => ("bar.loading", "Loading history…"),
    UnavailableHistory => ("bar.unavailable", "History unavailable for this shell"),
    SearchHint => ("bar.search_hint", "Type to search"),
    SearchUnavailable => ("bar.search_unavailable", "Search is unavailable"),
    Search => ("general.search", "Search"),
    SearchSettings => ("general.search_settings", "Search settings"),
    OutputScope => ("general.output_scope", "Terminal"),
    TabScope => ("general.tab_scope", "Tabs"),
    FindOutput => ("general.find_output", "Search output"),
    FindCase => ("general.find_case", "Match case"),
    FindWord => ("general.find_word", "Whole words"),
    FindRegex => ("general.find_regex", "Regular expression"),
    SearchTabs => ("general.search_tabs", "Search tabs"),
    AllCategories => ("general.all_categories", "All categories"),
    Saving => ("general.saving", "Saving…"),
    None => ("general.none", "None"),
    Reset => ("general.reset", "Reset"),
    NoMatchingSettings => (
        "general.no_matching_settings",
        "No matching settings. Press Escape to clear your search.",
    ),
    CustomFont => ("general.custom_font", "Custom font…"),
    TypeTester => ("general.type_tester", "Type tester"),
    TesterFallback => (
        "general.tester_fallback",
        "{name} is not downloaded yet. Shown in {fallback}.",
    ),
    NoConfigDir => ("general.no_config_dir", "No configuration directory available."),
    CouldNotSave => (
        "general.could_not_save",
        "Could not save {setting}. {error}",
    ),
    InvalidSetting => ("general.invalid_setting", "1 invalid setting"),
    InvalidSettings => ("general.invalid_settings", "{count} invalid settings"),
    SettingsNotApplied => ("general.settings_not_applied", "Settings not applied"),
    Downloading => ("general.downloading", "Downloading {names}"),
    UpdateReady => ("general.update_ready", "Restart to update"),
    UpdateReadyAbout => ("general.update_ready_about", "Blitz {version} is ready. Running shells keep going."),
    UpdateEndsShells => ("general.update_ends_shells", "Blitz {version} is ready. Restarting ends running shells; their folders and output come back."),
    UpdateFailed => ("general.update_failed", "Blitz could not replace its programs: {error}. Make sure its folder is writable, then try again."),
    CheckForUpdates => ("menu.check_for_updates", "Check for updates"),
    UpdateChecking => ("general.update_checking", "Checking for updates…"),
    UpdateNotChecked => ("general.update_not_checked", "Not checked for updates yet."),
    UpdateUpToDate => ("general.update_up_to_date", "You have the latest version."),
    UpdateCheckFailed => ("general.update_check_failed", "Blitz could not check for updates: {error}"),
    UpdateUnavailable => ("general.update_unavailable", "This copy of Blitz is updated by its package manager, or is a development build."),
    CurrentVersion => ("settings.current_version", "Blitz {version}"),
    CheckNow => ("settings.check_now", "Check now"),
    Changelog => ("settings.changelog", "Changelog"),
    UpdatesTitle => ("settings.updates_title", "Automatic updates"),
    UpdatesAbout => ("settings.updates_about", "Download new versions of Blitz in the background and offer to restart. Package managers such as Scoop and Homebrew keep updating their own installs."),
    NoMatches => ("general.no_matches", "No matches"),
    Line => ("general.line", "Line {line}"),
    NotApplied => ("general.not_applied", "Not applied: {error}"),

    NewTab => ("menu.new_tab", "New tab"),
    NewAdminShell => ("menu.new_admin_shell", "New admin shell"),
    OpenSettingsFile => ("menu.open_settings_file", "Open settings.toml"),
    CloseTab => ("menu.close_tab", "Close tab"),
    CloseOtherTabs => ("menu.close_other_tabs", "Close other tabs"),
    CloseTabsLeft => ("menu.close_tabs_left", "Close tabs to the left"),
    CloseTabsRight => ("menu.close_tabs_right", "Close tabs to the right"),
    ColorDefault => ("menu.color_default", "Default"),
    ColorRed => ("menu.color_red", "Red"),
    ColorYellow => ("menu.color_yellow", "Yellow"),
    ColorGreen => ("menu.color_green", "Green"),
    ColorCyan => ("menu.color_cyan", "Cyan"),
    ColorBlue => ("menu.color_blue", "Blue"),
    ColorMagenta => ("menu.color_magenta", "Magenta"),
    TabColor => ("menu.tab_color","Tab color"),
    SplitColor => ("menu.split_color","Group color"),
    Restart => ("menu.restart","Restart Blitz"),
    DetachAll => ("menu.detach_all","Quit and keep shells running"),
    PinTab => ("menu.pin_tab", "Pin tab"),
    UnpinTab => ("menu.unpin_tab", "Unpin tab"),
    DuplicateTab => ("menu.duplicate_tab", "Duplicate tab"),
    Group => ("menu.group", "Group"),
    CollapseGroup => ("menu.collapse_group","Collapse tab group"),
    ExpandGroup => ("menu.expand_group","Expand tab group"),
    MoveOutOfSplit => ("menu.move_out_of_split", "Move out of split"),
    SplitWithCurrentTab => ("menu.split_with_current_tab", "Split with current tab"),
    RenameTab => ("menu.rename_tab", "Rename tab"),
    ReopenClosedTab => ("menu.reopen_closed_tab", "Reopen closed tab"),
    SystemDefault => ("menu.system_default", "System default"),
    SystemDefaultAbout => (
        "settings.system_default_about",
        "Whatever shell this computer opens on its own. Nothing to download.",
    ),
    OpenInCurrentPath => ("menu.open_in_current_path", "Open in current path"),
    Copy => ("menu.copy", "Copy"),
    Paste => ("menu.paste", "Paste"),
    SplitRight => ("menu.split_right", "Split right"),
    SplitDown => ("menu.split_down", "Split down"),
    RestorePanes => ("menu.restore_panes", "Restore panes"),
    MaximizePane => ("menu.maximize_pane", "Maximize pane"),
    ClosePane => ("menu.close_pane", "Close pane"),

    HiddenPane => ("panes.hidden_pane", "1 hidden pane"),
    HiddenPanes => ("panes.hidden_panes", "{count} hidden panes"),
    ShellSetupFailed => (
        "panes.shell_setup_failed",
        "Shell setup failed. {error}. Open a new tab to retry.",
    ),
    ServerFolderFailed => (
        "panes.server_folder_failed",
        "Could not find a folder for the session server: {error}",
    ),
    ElevationCancelled => (
        "panes.elevation_cancelled",
        "Elevation was cancelled. Open a new admin shell to try again.",
    ),
    ElevationFailed => (
        "panes.elevation_failed",
        "Could not elevate the session server: {error}",
    ),

    Welcome => ("settings.welcome", "Welcome to Blitz"),
    Privacy => ("settings.privacy", "Privacy"),
    Onboarding => ("settings.onboarding", "Onboarding"),
    SetupBack => ("settings.setup_back", "Back"),
    SetupNext => ("settings.setup_next", "Next"),
    SetupDone => ("settings.setup_done", "Finish"),
    SetupSkip => ("settings.setup_skip", "Skip"),
    StartingModel => ("settings.starting_model", "Starting {name}"),
    SetupStart => ("settings.setup_start", "Get started"),
    SetupDefaults => ("settings.setup_defaults", "Use the defaults"),
    SetupNote => (
        "settings.setup_note",
        "Setup takes a minute. Everything can be changed later in Settings.",
    ),
    SetupShellTitle => ("settings.setup_shell_title", "Pick your shell"),
    SetupShellAbout => (
        "settings.setup_shell_about",
        "The program new tabs run. Switch any time from the new-tab menu.",
    ),
    SetupLookTitle => ("settings.setup_look_title", "Make it yours"),
    SetupLookAbout => (
        "settings.setup_look_about",
        "One theme colors the window, the terminal and your code.",
    ),
    SetupPrivacyAbout => (
        "settings.setup_privacy_about",
        "What Blitz remembers, and what running programs may reach.",
    ),
    SetupAiAbout => (
        "settings.setup_ai_about",
        "Optional command help, off by default. Nothing is sent until you ask.",
    ),
    SetupShortcuts => (
        "settings.setup_shortcuts",
        "A few shortcuts while you wait",
    ),
    GroupGeneral => ("settings.group_general", "General"),
    GroupAppearance => ("settings.group_appearance", "Appearance"),
    GroupTypography => ("settings.group_text", "Text"),
    GroupTerminal => ("settings.group_terminal", "Terminal"),
    GroupPlugins => ("settings.group_plugins", "Plugins"),
    GroupUpdates => ("settings.group_updates", "Updates"),
    PluginInstallAbout => (
        "plugins.install_about",
        "Plugins you install stay inactive until you allow their permissions.",
    ),
    PluginRepoPlaceholder => ("plugins.repo_placeholder", "Install from GitHub: owner/repo or URL"),
    PluginInstall => ("plugins.install", "Install"),
    PluginInstalling => ("plugins.installing", "Installing…"),
    PluginInstalled => ("plugins.installed", "Installed {name}. Allow its permissions below."),
    PluginRemove => ("plugins.remove", "Remove"),
    InstalledPlugins => ("plugins.installed_title", "Installed plugins"),
    PluginsFolder => ("plugins.folder", "Plugins folder"),
    PluginsFolderFailed => ("plugins.folder_failed", "The plugins folder could not be opened. {error}"),
    PluginSettingsNewTabs => (
        "plugins.settings_new_tabs",
        "Changes apply to new tabs.",
    ),
    ToolSetupFailed => (
        "plugins.tool_setup_failed",
        "{name} could not be installed. {error}. Open a new tab to retry.",
    ),
    PluginPermissionRequired => (
        "plugins.permission_required",
        "This plugin tab is disabled or missing the Custom tabs permission. Enable it in Settings → Plugins.",
    ),
    PermCustomTabs => ("plugins.perm_custom_tabs", "Custom tabs"),
    PermCustomTabsAbout => (
        "plugins.perm_custom_tabs_about",
        "Add a row to the new-tab menu and render a non-terminal tab.",
    ),
    PermKeyboard => ("plugins.perm_keyboard", "Keyboard input"),
    PermKeyboardAbout => (
        "plugins.perm_keyboard_about",
        "Receive key presses, typed text and clipboard text while this plugin's tab is focused.",
    ),
    PermMouse => ("plugins.perm_mouse", "Pointer input"),
    PermMouseAbout => (
        "plugins.perm_mouse_about",
        "Receive clicks and wheel events while this plugin's tab is focused.",
    ),
    PermTimers => ("plugins.perm_timers", "Timers"),
    PermTimersAbout => (
        "plugins.perm_timers_about",
        "Run periodic updates while this plugin's tab is active.",
    ),
    PermTerminalRead => ("plugins.perm_terminal_read", "Read terminal output"),
    PermTerminalReadAbout => (
        "plugins.perm_terminal_read_about",
        "Inspect text rendered inside terminal sessions.",
    ),
    PermTerminalWrite => ("plugins.perm_terminal_write", "Write terminal input"),
    PermTerminalWriteAbout => (
        "plugins.perm_terminal_write_about",
        "Send keystrokes or commands to terminal sessions.",
    ),
    PermNetwork => ("plugins.perm_network", "Network access"),
    PermNetworkAbout => (
        "plugins.perm_network_about",
        "Make outbound HTTPS requests.",
    ),
    PermFilesystem => ("plugins.perm_filesystem", "Plugin storage"),
    PermFilesystemAbout => (
        "plugins.perm_filesystem_about",
        "Read and write files inside the plugin's private folder.",
    ),
    PermLocalIpc => ("plugins.perm_local_ipc", "Local IPC"),
    PermLocalIpcAbout => (
        "plugins.perm_local_ipc_about",
        "Send requests to other apps on this computer and read their replies.",
    ),
    ThemeTitle => ("settings.theme_title", "Theme"),
    ThemeAbout => (
        "settings.theme_about",
        "Use one palette for the window, terminal and syntax colors.",
    ),
    LanguageTitle => ("settings.language_title", "Language"),
    LanguageAbout => (
        "settings.language_about",
        "Language for interface text. Language plugins add more choices.",
    ),
    LastTabTitle => ("settings.last_tab_title", "Keep window open"),
    LastTabAbout => (
        "settings.last_tab_about",
        "Open a new terminal tab when you close the last tab in a window."
    ),
    VerticalTitle => ("settings.vertical_title", "Vertical tabs"),
    VerticalAbout => (
        "settings.vertical_about",
        "Move the tab strip to the left side of the window.",
    ),
    RadiusTitle => ("settings.radius_title", "Border radius"),
    RadiusAbout => ("settings.radius_about", "Control corner radius in pixels, from 0 to 13."),
    SmoothTitle => ("settings.smooth_title", "Smooth typing"),
    SmoothAbout => (
        "settings.smooth_about",
        "Glide the cursor and fade in typed characters. Strong also glides across rows.",
    ),
    ScrollingTitle => ("settings.scrolling_title", "Smooth scrolling"),
    ScrollingAbout => (
        "settings.scrolling_about",
        "Glide through terminal output. Full-screen programs scroll themselves.",
    ),
    GlassTitle => ("settings.glass_title","Glass"),
    GlassAbout => ("settings.glass_about","Use a translucent window with the current theme."),
    SoundsTitle => ("settings.sounds_title","Tab sounds"),
    SoundsAbout => ("settings.sounds_about","Play a sound when opening or closing terminal tabs."),
    SoundPackTitle => ("settings.sound_pack_title","Sound plugin"),
    SoundPackAbout => ("settings.sound_pack_about","Choose the plugin for tab sounds."),
    MotionTitle => ("settings.motion_title", "Reduce motion"),
    MotionAbout => (
        "settings.motion_about",
        "Skip animations, including smooth typing and scrolling.",
    ),
    FontTitle => ("settings.font_title", "Terminal font"),
    FontAbout => (
        "settings.font_about",
        "Choose a font or enter an installed family. Plugin fonts download on first use.",
    ),
    SizeTitle => ("settings.size_title", "Font size"),
    SizeAbout => ("settings.size_about", "Text size in pixels, from 6 to 40."),
    HeightTitle => ("settings.height_title", "Line height"),
    HeightAbout => (
        "settings.height_about",
        "Line spacing as a multiple of the font size, from 1 to 2.5.",
    ),
    FallbacksTitle => ("settings.fallbacks_title", "Fallback fonts"),
    FallbacksAbout => (
        "settings.fallbacks_about",
        "Enter font names in order, separated by commas. Use Symbols Nerd Font Mono for icons.",
    ),
    SmoothingTitle => ("settings.smoothing_title", "Text smoothing"),
    SmoothingAbout => (
        "settings.smoothing_about",
        "Subpixel uses color channels where supported. Grayscale keeps edges neutral.",
    ),
    CursorTitle => ("settings.cursor_title", "Cursor shape"),
    CursorAbout => (
        "settings.cursor_about",
        "Choose how the cursor appears in the focused pane.",
    ),
    LogTitle => ("settings.log_title", "Log level"),
    LogAbout => ("settings.log_about", "Private records lifecycle events. Activity adds pipeline checkpoints. Applies when each process starts."),
    HistoryTitle => (
        "settings.history_title",
        "Restore output and folders",
    ),
    HistoryAbout => (
        "settings.history_about",
        "Keep encrypted terminal output until the next launch. Tabs and splits always reopen.",
    ),
    BarHistoryTitle => (
        "settings.bar_history_title",
        "History",
    ),
    BarHistoryAbout => (
        "settings.bar_history_about",
        "Search command and directory history in the Command Bar, and remember visited folders.",
    ),
    ClipboardWriteTitle => (
        "settings.clipboard_write_title",
        "Allow clipboard writes (OSC 52)",
    ),
    ClipboardWriteAbout => (
        "settings.clipboard_write_about",
        "Let running programs (such as SSH, tmux or Neovim) copy text to the system clipboard.",
    ),
    ClipboardReadTitle => (
        "settings.clipboard_read_title",
        "Allow clipboard reads (OSC 52)",
    ),
    ClipboardReadAbout => (
        "settings.clipboard_read_about",
        "Let running programs read the system clipboard. Keep off unless you trust every program.",
    ),
    BannerTitle => ("settings.banner_title", "Shell banner"),
    BannerAbout => (
        "settings.banner_about",
        "Show a compact Blitz logo, version, shell version and a tip when a new terminal opens.",
    ),
    TipOpenFile => (
        "tips.open_file",
        "Use `open {filename}` to open the file in its default application.",
    ),
    TipOpenFolder => ("tips.open_folder", "Use `open .` to show this folder in the file manager."),
    TipMkdir => ("tips.mkdir", "`mkdir <dir>` also moves you into the new folder."),
    TipCommandBar => ("tips.command_bar", "Press {keys} to open the Command Bar."),
    TipHistory => ("tips.history", "Press Tab in the Command Bar to search your history."),
    TipSearch => ("tips.search", "Press {keys} to search the terminal output."),
    TipSplit => ("tips.split", "Press {keys} to split the pane."),
    TipZoom => ("tips.zoom", "Press {keys} to maximize or restore a split pane."),
    TipDragTab => ("tips.drag_tab", "Drag a tab onto the terminal to place it beside another."),
    TipRename => ("tips.rename", "Double-click a tab to rename it."),
    TipReopen => ("tips.reopen", "Press {keys} to reopen a closed tab."),
    TipTabColor => ("tips.tab_color", "Right-click a tab to give it a color."),
    TipLinks => ("tips.links", "Click a file path or address in the output to open it."),
    TipSettings => ("tips.settings", "Press {keys} to open Settings."),
    TipAskAi => ("tips.ask_ai", "Press {keys} to turn a description into a command."),
    TipHideBanner => ("tips.hide_banner", "Turn off Shell banner in Settings to hide this."),
    OpenTitle => ("settings.open_title", "Open command"),
    MkdirCdTitle => ("settings.mkdir_cd_title", "Mkdir enters directory"),
    MkdirCdAbout => (
        "settings.mkdir_cd_about",
        "Adapt mkdir <dir> in new shells to enter the created directory and print a muted note.",
    ),
    ToolRulesetsTitle => ("settings.tool_rulesets_title", "Tool rulesets"),
    ToolRulesetsAbout => (
        "settings.tool_rulesets_about",
        "Apply speed and resilience settings for common tools to new tabs, only for variables you have not already set.",
    ),
    OpenAbout => (
        "settings.open_about",
        "Add the open command to new shells to launch files and folders in their default apps.",
    ),
    ProgramBgTitle => ("settings.program_bg_title", "Program backgrounds"),
    ProgramBgAbout => (
        "settings.program_bg_about",
        "Let full-screen programs use their own background instead of the theme's.",
    ),
    CursorBlock => ("settings.cursor_block", "Block"),
    CursorBar => ("settings.cursor_bar", "Bar"),
    CursorUnderline => ("settings.cursor_underline", "Underline"),
    SmoothingSubpixel => ("settings.smoothing_subpixel", "Subpixel"),
    SmoothingGrayscale => ("settings.smoothing_grayscale", "Grayscale"),
    LevelOff => ("settings.level_off", "Off"),
    LevelSubtle => ("settings.level_subtle", "Subtle"),
    LevelStrong => ("settings.level_strong", "Strong"),

    ProblemUnknownSection => (
        "problems.unknown_section",
        "is not a settings section and was ignored",
    ),
    ProblemNotTable => (
        "problems.not_table",
        "must be a table, written [{section}]; using its defaults",
    ),
    ProblemUnknownKey => ("problems.unknown_key", "is not a setting and was ignored"),
    ProblemInvalid => ("problems.invalid", "{reason}; using {fallback}"),
    ReasonNumberRange => ("problems.number_range", "must be from {min} to {max}"),
    ReasonNumber => ("problems.number", "must be a number"),
    ReasonBool => ("problems.bool", "must be true or false"),
    ReasonChoice => ("problems.choice", "must be {options}"),
    ReasonNotEmpty => ("problems.not_empty", "must not be empty"),
    ReasonNameQuotes => ("problems.name_quotes", "must be a name in quotes"),
    ReasonNamesQuotes => (
        "problems.names_quotes",
        "must list names in quotes, such as [\"A\", \"B\"]",
    ),
    ReasonListBrackets => (
        "problems.list_brackets",
        "must be a list in brackets, such as [\"A\", \"B\"]",
    ),
    Or => ("problems.or", "or"),

    UnknownTheme => ("warnings.unknown_theme", "unknown theme {theme}, using {fallback}"),
    UnknownLanguage => (
        "warnings.unknown_language",
        "unknown language {language}, using {fallback}",
    ),
    FontNotInstalled => (
        "warnings.font_not_installed",
        "\"{family}\" is not installed; {fallback}",
    ),
    FontUnavailable => (
        "warnings.font_unavailable",
        "\"{family}\" is unavailable: {reason}; {fallback}",
    ),
    FontUsing => ("warnings.font_using", "using {font}"),
    FontSkipped => ("warnings.font_skipped", "skipped"),
    FontWrongFamily => (
        "warnings.font_wrong_family",
        "the downloaded files hold a different family",
    ),
    FontLoadFailed => (
        "warnings.font_load_failed",
        "the font files could not be loaded ({error})",
    ),
    FontNoFolder => (
        "warnings.font_no_folder",
        "there is no folder to keep downloads in",
    ),
    ConfigReadFailed => (
        "warnings.config_read_failed",
        "could not read the settings file: {error}",
    ),
    ConfigSyntax => (
        "warnings.config_syntax",
        "line {line}, column {column}: {message}",
    ),
}

/// A problem shown in the settings warning and settings tab, independent of language.
#[derive(Clone, Debug)]
pub struct Notice {
    /// The dotted setting key, or the section for unknown sections.
    pub key: String,
    /// One-based line in the settings file, when known.
    pub line: Option<usize>,
    /// What happened.
    pub kind: NoticeKind,
}

/// The source of a settings or plugin warning.
#[derive(Clone, Debug)]
pub enum NoticeKind {
    /// The settings file failed validation.
    Settings(blitz_settings::ProblemKind),
    /// The selected theme does not exist.
    UnknownTheme {
        /// The requested theme name.
        theme: String,
        /// The theme that applies instead.
        fallback: String,
    },
    /// The selected language has no built-in or plugin translation.
    UnknownLanguage {
        /// The requested language tag.
        language: String,
        /// The language tag that applies instead.
        fallback: String,
    },
    /// A configured font is not usable.
    Font {
        /// The requested font family.
        family: String,
        /// Why it is not usable.
        reason: FontNotice,
        /// The font used for the primary family, or `None` when a fallback is skipped.
        fallback: Option<String>,
    },
}

/// Why a configured font could not be used.
#[derive(Clone, Debug)]
pub enum FontNotice {
    /// Not installed and not supplied by a plugin.
    NotInstalled,
    /// Downloaded files contain another family.
    WrongFamily,
    /// The platform text system rejected the files.
    LoadFailed(String),
    /// Downloads have nowhere to go.
    NoFolder,
    /// A download or verification error supplied by the fetch layer.
    Fetch(String),
}

/// The active interface language and its loaded message table.
#[derive(Clone)]
pub struct Language {
    strings: BTreeMap<String, SharedString>,
}

impl Language {
    /// Built-in English, with no plugin table.
    pub fn english() -> Self {
        Self {
            strings: BTreeMap::new(),
        }
    }

    /// Resolves a language tag against the plugin catalog, falling back to English.
    pub fn resolve(catalog: &Catalog, locale: &str) -> Self {
        let code = locale.trim();
        if code.is_empty() || code.eq_ignore_ascii_case(blitz_settings::DEFAULT_LANGUAGE) {
            return Self::english();
        }
        catalog
            .locale(code)
            .map_or_else(Self::english, Self::from_locale)
    }

    fn from_locale(locale: &Locale) -> Self {
        Self::from_strings(&locale.strings)
    }

    /// Loads only translations whose placeholders match the English message.
    fn from_strings(strings: &BTreeMap<String, String>) -> Self {
        let known: BTreeMap<&str, &str> = Text::ALL
            .iter()
            .map(|text| (text.key(), text.english()))
            .collect();
        let mut loaded = BTreeMap::new();
        for (key, value) in strings {
            let Some(english) = known.get(key.as_str()) else {
                continue;
            };
            if placeholders(value) != placeholders(english) || value.trim().is_empty() {
                continue;
            }
            loaded.insert(key.clone(), SharedString::from(value.clone()));
        }
        Self { strings: loaded }
    }

    /// The text for `text` in this language, or English when unavailable.
    pub fn text(&self, text: Text) -> SharedString {
        self.strings
            .get(text.key())
            .cloned()
            .unwrap_or_else(|| SharedString::new_static(text.english()))
    }

    /// Replaces `{name}` placeholders with the supplied values.
    pub fn format(&self, text: Text, args: &[(&str, &str)]) -> String {
        let template = self.text(text);
        let mut out = String::with_capacity(template.len());
        let mut rest: &str = &template;
        while let Some(start) = rest.find('{') {
            out.push_str(&rest[..start]);
            rest = &rest[start + 1..];
            let Some(end) = rest.find('}') else {
                out.push('{');
                out.push_str(rest);
                return out;
            };
            let name = &rest[..end];
            match args.iter().find(|(key, _)| *key == name) {
                Some((_, value)) => out.push_str(value),
                None => {
                    out.push('{');
                    out.push_str(name);
                    out.push('}');
                }
            }
            rest = &rest[end + 1..];
        }
        out.push_str(rest);
        out
    }

    /// A localized warning or settings problem.
    pub fn notice(&self, notice: &Notice) -> String {
        match &notice.kind {
            NoticeKind::Settings(kind) => self.setting_notice(kind),
            NoticeKind::UnknownTheme { theme, fallback } => self.format(
                Text::UnknownTheme,
                &[("theme", theme), ("fallback", fallback)],
            ),
            NoticeKind::UnknownLanguage { language, fallback } => self.format(
                Text::UnknownLanguage,
                &[("language", language), ("fallback", fallback)],
            ),
            NoticeKind::Font {
                family,
                reason,
                fallback,
            } => {
                let using = match fallback {
                    Some(font) => self.format(Text::FontUsing, &[("font", font)]),
                    None => self.text(Text::FontSkipped).to_string(),
                };
                match reason {
                    FontNotice::NotInstalled => self.format(
                        Text::FontNotInstalled,
                        &[("family", family), ("fallback", &using)],
                    ),
                    FontNotice::WrongFamily => {
                        let reason = self.text(Text::FontWrongFamily);
                        self.format(
                            Text::FontUnavailable,
                            &[
                                ("family", family),
                                ("reason", reason.as_ref()),
                                ("fallback", &using),
                            ],
                        )
                    }
                    FontNotice::LoadFailed(error) => {
                        let reason = self.format(Text::FontLoadFailed, &[("error", error)]);
                        self.format(
                            Text::FontUnavailable,
                            &[
                                ("family", family),
                                ("reason", &reason),
                                ("fallback", &using),
                            ],
                        )
                    }
                    FontNotice::NoFolder => {
                        let reason = self.text(Text::FontNoFolder);
                        self.format(
                            Text::FontUnavailable,
                            &[
                                ("family", family),
                                ("reason", reason.as_ref()),
                                ("fallback", &using),
                            ],
                        )
                    }
                    FontNotice::Fetch(error) => self.format(
                        Text::FontUnavailable,
                        &[("family", family), ("reason", error), ("fallback", &using)],
                    ),
                }
            }
        }
    }

    fn setting_notice(&self, kind: &blitz_settings::ProblemKind) -> String {
        use blitz_settings::{Fallback, InvalidReason, ProblemKind};
        match kind {
            ProblemKind::UnknownSection => self.text(Text::ProblemUnknownSection).to_string(),
            ProblemKind::NotTable { section } => {
                self.format(Text::ProblemNotTable, &[("section", section)])
            }
            ProblemKind::UnknownKey => self.text(Text::ProblemUnknownKey).to_string(),
            ProblemKind::Invalid { reason, fallback } => {
                let reason = match reason {
                    InvalidReason::NumberRange { min, max } => {
                        self.format(Text::ReasonNumberRange, &[("min", min), ("max", max)])
                    }
                    InvalidReason::Number => self.text(Text::ReasonNumber).to_string(),
                    InvalidReason::Bool => self.text(Text::ReasonBool).to_string(),
                    InvalidReason::Choice { options } => {
                        let joined = self.join_or(options);
                        self.format(Text::ReasonChoice, &[("options", &joined)])
                    }
                    InvalidReason::NotEmpty => self.text(Text::ReasonNotEmpty).to_string(),
                    InvalidReason::NameInQuotes => self.text(Text::ReasonNameQuotes).to_string(),
                    InvalidReason::NamesInQuotes => self.text(Text::ReasonNamesQuotes).to_string(),
                    InvalidReason::ListInBrackets => {
                        self.text(Text::ReasonListBrackets).to_string()
                    }
                };
                let fallback = match fallback {
                    Fallback::Number(n) => n.clone(),
                    Fallback::Bool(b) => b.to_string(),
                    Fallback::Text(s) => s.clone(),
                    Fallback::List(items) => items.join(", "),
                    Fallback::EmptyList => self.text(Text::None).to_string(),
                };
                self.format(
                    Text::ProblemInvalid,
                    &[("reason", &reason), ("fallback", &fallback)],
                )
            }
        }
    }

    fn join_or(&self, options: &[String]) -> String {
        match options.split_last() {
            Some((last, rest)) if !rest.is_empty() => {
                format!("{} {} {last}", rest.join(", "), self.text(Text::Or))
            }
            _ => options.concat(),
        }
    }

    /// A localized settings file load failure.
    pub fn config_error(&self, error: &crate::config::ConfigError) -> String {
        match error {
            crate::config::ConfigError::Io(message) => {
                self.format(Text::ConfigReadFailed, &[("error", message)])
            }
            crate::config::ConfigError::Syntax {
                line,
                column,
                message,
            } => {
                let line = line.to_string();
                let column = column.to_string();
                self.format(
                    Text::ConfigSyntax,
                    &[("line", &line), ("column", &column), ("message", message)],
                )
            }
        }
    }
}

impl std::fmt::Display for FontNotice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotInstalled => f.write_str("is not installed"),
            Self::WrongFamily => f.write_str("the downloaded files hold a different family"),
            Self::LoadFailed(error) => write!(f, "the font files could not be loaded ({error})"),
            Self::NoFolder => f.write_str("there is no folder to keep downloads in"),
            Self::Fetch(error) => f.write_str(error),
        }
    }
}

impl Default for Language {
    fn default() -> Self {
        Self::english()
    }
}

/// The `{name}` placeholders in a message.
fn placeholders(text: &str) -> BTreeSet<&str> {
    let mut names = BTreeSet::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        rest = &rest[start + 1..];
        let Some(end) = rest.find('}') else {
            break;
        };
        names.insert(&rest[..end]);
        rest = &rest[end + 1..];
    }
    names
}

impl Blitz {
    /// Resolves the active language from the settings and plugin catalog.
    pub(crate) fn refresh_language(&mut self) {
        self.language = Language::resolve(&self.shells, &self.config.settings.ui.language);
    }

    /// A localized interface string.
    pub(crate) fn tr(&self, text: Text) -> SharedString {
        self.language.text(text)
    }

    /// A localized message with `{name}` placeholders filled in.
    pub(crate) fn format(&self, text: Text, args: &[(&str, &str)]) -> String {
        self.language.format(text, args)
    }

    /// A localized settings or plugin warning.
    pub(crate) fn notice(&self, notice: &Notice) -> String {
        self.language.notice(notice)
    }

    /// The localized settings file load failure, when the file was rejected.
    pub(crate) fn config_error(&self) -> Option<String> {
        self.config
            .error
            .as_ref()
            .map(|error| self.language.config_error(error))
    }

    /// The display name for a language tag, preferring the plugin's own name.
    pub(crate) fn language_name(&self, code: &str) -> String {
        if code.eq_ignore_ascii_case(blitz_settings::DEFAULT_LANGUAGE) {
            "English".into()
        } else {
            self.shells
                .locale(code)
                .map_or_else(|| code.to_owned(), |locale| locale.name.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_keys_and_placeholders_are_consistent() {
        let mut keys = BTreeSet::new();
        for text in Text::ALL {
            assert!(keys.insert(text.key()), "duplicate key {}", text.key());
            assert!(!text.english().trim().is_empty());
            assert!(
                !text.english().contains("{}"),
                "empty placeholder in {}",
                text.key()
            );
        }
    }

    #[test]
    fn german_translates_every_message_with_matching_placeholders() {
        let catalog = Catalog::bundled();
        let german = catalog.locale("de").expect("German plugin");
        let mut expected = BTreeSet::new();
        for text in Text::ALL {
            let key = text.key();
            expected.insert(key.to_owned());
            let translated = german
                .strings
                .get(key)
                .unwrap_or_else(|| panic!("missing German translation for {key}"));
            assert!(!translated.trim().is_empty(), "{key}");
            assert_eq!(
                placeholders(translated),
                placeholders(text.english()),
                "placeholder mismatch for {key}"
            );
        }
        let actual: BTreeSet<_> = german.strings.keys().cloned().collect();
        assert_eq!(actual, expected, "German table has stale or unknown keys");
        let language = Language::resolve(&catalog, "de");
        assert_eq!(language.text(Text::Settings).as_ref(), "Einstellungen");
        assert_eq!(
            language.text(Text::OpenInCurrentPath).as_ref(),
            "Im aktuellen Pfad öffnen"
        );
        assert_eq!(
            language.format(Text::HiddenPanes, &[("count", "3")]),
            "3 ausgeblendete Bereiche"
        );
    }

    #[test]
    fn unknown_and_incomplete_translations_fall_back_to_english() {
        let mut strings = BTreeMap::new();
        strings.insert("general.settings".into(), "Paramètres".into());
        strings.insert("general.line".into(), "ligne {wrong}".into());
        strings.insert("general.not_a_key".into(), "extra".into());
        let language = Language::from_strings(&strings);
        assert_eq!(language.text(Text::Settings).as_ref(), "Paramètres");
        assert_eq!(language.text(Text::Line).as_ref(), "Line {line}");
        assert_eq!(language.text(Text::Search).as_ref(), "Search");
        let missing = Language::resolve(&Catalog::bundled(), "zz");
        assert_eq!(missing.text(Text::Settings).as_ref(), "Settings");
    }

    #[test]
    fn formatter_replaces_known_placeholders_and_keeps_unknown_ones() {
        let language = Language::english();
        assert_eq!(language.format(Text::Line, &[("line", "7")]), "Line 7");
        assert_eq!(
            language.format(Text::NotApplied, &[("other", "x")]),
            "Not applied: {error}"
        );
    }

    #[test]
    fn settings_problems_are_localized_from_structured_kinds() {
        use blitz_settings::{Fallback, InvalidReason, ProblemKind};
        let language = Language::resolve(&Catalog::bundled(), "de");
        let notice = Notice {
            key: "terminal.font_size".into(),
            line: Some(2),
            kind: NoticeKind::Settings(ProblemKind::Invalid {
                reason: InvalidReason::NumberRange {
                    min: "6".into(),
                    max: "40".into(),
                },
                fallback: Fallback::Number("12".into()),
            }),
        };
        assert_eq!(
            language.notice(&notice),
            "muss von 6 bis 40 liegen; verwendet 12"
        );
        let choice = Notice {
            key: "terminal.cursor_style".into(),
            line: Some(3),
            kind: NoticeKind::Settings(ProblemKind::Invalid {
                reason: InvalidReason::Choice {
                    options: vec!["block".into(), "underline".into(), "bar".into()],
                },
                fallback: Fallback::Text("block".into()),
            }),
        };
        assert_eq!(
            language.notice(&choice),
            "muss block, underline oder bar sein; verwendet block"
        );
    }
}
