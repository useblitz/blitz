//! The native Blitz application.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod actions;
mod ai;
mod banner;
mod builtin;
mod closing;
mod config;
mod elevate;
mod fonts;
mod history;
mod i18n;
mod input;
mod launch;
mod line;
mod menu;
mod onboarding;
mod plugin_tabs;
mod restore;
mod selection;
mod settings;
mod title;
mod tools;
mod transfer;
mod ui;
mod update;
mod watch;
mod workspace;
use gpui::AppContext;

use actions::{Action, Dock};
use blitz_core::{Frame, Launch, Panes, TabId, TabStrip};
use blitz_ipc::{Client, Ready, Session};
use blitz_plugins::{Catalog, Skip, wasm};
use gpui::{Context, FocusHandle, IntoElement, Pixels, Point, QuitMode, Render, Task, Window};
use i18n::Text;
use input::{TabSearch, TextEdit, install_input};
use launch::FrameSource;
use menu::{Command, Menu};
use plugin_tabs::PluginTabRuntime;
use restore::RestoredWindow;
use selection::Selection;
use settings::SETTINGS;
use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};
use transfer::TabSeed;
use workspace::{Layout, SharedWorkspace};

/// Tab IDs are unique across every window of this frontend, so a transferred tab never meets
/// another tab with its ID.
static NEXT_TAB: AtomicU64 = AtomicU64::new(0);

fn next_tab_id() -> TabId {
    TabId(NEXT_TAB.fetch_add(1, Ordering::Relaxed) + 1)
}

struct LiveTab {
    group_tint: Option<u8>,
    // A managed tab owns no session until its executable passes verification.
    session: Option<Session>,
    loading: bool,
    /// When the pane started waiting, so its loading mark can wait out a short startup.
    opened: Instant,
    frame: Arc<Frame>,
    /// What the tab runs, so duplicating or reopening it starts the same shell.
    launch: Launch,
    /// Whether this tab runs with administrator rights. Sustained elevation ends with the
    /// frontend, so these tabs are not saved as running sessions.
    elevated: bool,
    name: Option<String>,
    tint: Option<u8>,
    pinned: bool,
    activity: bool,
    /// The grid size the session was last given.
    grid: (u16, u16),
    /// Output from before a restart, for a managed shell that starts once it is verified.
    history: Option<String>,
    /// Where the line typed at the prompt starts.
    line: line::Line,
    _updates: Task<()>,
}

struct Tab {
    collapsed: bool,
    group_tint: Option<u8>,
    id: TabId,
    loading: bool,
    title: String,
    icon: Option<Cow<'static, [u8]>>,
    tint: Option<u8>,
    pinned: bool,
    /// The focused pane: the selected tab.
    active: bool,
    /// Shown beside the focused pane.
    shown: bool,
    /// The first tab of the split this tab belongs to, if any.
    group: Option<TabId>,
    activity: bool,
    /// Whether this tab runs with administrator rights.
    elevated: bool,
}

/// Keep focus reachable and surface background activity even on hidden tabs.
fn collapse_tabs(tabs: &mut Vec<Tab>, members: &[TabId], recent: &[TabId], label: &str) {
    let Some(first) = tabs.iter().find(|t| members.contains(&t.id)) else {
        return;
    };
    let keep = tabs
        .iter()
        .find(|t| t.active && members.contains(&t.id))
        .map(|t| t.id)
        .or_else(|| recent.iter().copied().find(|id| members.contains(id)))
        .unwrap_or(first.id);
    let activity = tabs.iter().any(|t| members.contains(&t.id) && t.activity);
    tabs.retain_mut(|tab| {
        if tab.id == keep {
            tab.activity = activity;
            tab.collapsed = true;
            label.clone_into(&mut tab.title);
        }
        tab.id == keep || !members.contains(&tab.id)
    });
}

struct Blitz {
    ai: ai::Ai,
    settings: settings::Page,
    ui: ui::UiState,
    focus: FocusHandle,
    strip: TabStrip,
    /// Which tabs are split together, and how.
    panes: Panes,
    /// Tabs by when they were last focused, most recent first.
    recent: Vec<TabId>,
    // Window-local, keyed by split membership rather than a particular focused tab.
    collapsed: Vec<Vec<TabId>>,
    live: HashMap<TabId, LiveTab>,
    /// Open non-terminal tabs contributed by WebAssembly plugins.
    plugin_tabs: HashMap<TabId, PluginTabRuntime>,
    /// Compiled Command Bar search programs by search id, rebuilt on reload.
    search_programs: HashMap<String, wasm::BarSearchProgram>,
    /// The grid of a pane alone in the window, which new tabs start at.
    grid: (u16, u16),
    rename: Option<(TabId, TextEdit)>,
    tab_search: TabSearch,
    find: input::Find,
    menu: Option<Menu>,
    selection: Option<(TabId, Selection)>,
    closed: Vec<(Option<String>, Launch)>,
    composition: String,
    /// Installed and downloadable shells from compatible plugins.
    shells: Catalog,
    /// Each shell's decoded logo, by index into `shells`.
    logos: Vec<Option<Arc<gpui::Image>>>,
    /// The shell new tabs start: an index into `shells`, or `None` for the system default.
    shell: Option<usize>,
    config: config::Config,
    /// The active interface language and its plugin translations.
    language: i18n::Language,
    /// Terminal fonts and their downloads.
    fonts: fonts::Fonts,
    /// Directory holding the `open` command shim, when this platform needs one.
    open_bin: Option<std::path::PathBuf>,
    /// The connection to the session server, which owns every shell.
    client: Client,
    /// The tab waiting for a consent prompt for the elevated session server, so a second
    /// click cannot open another.
    prompting: Option<TabId>,
    /// Where the layout and history are kept across restarts, shared with other windows.
    workspace: SharedWorkspace,
    /// This window's key in the shared workspace.
    window_key: u64,
    /// The layout last written, so unchanged layouts are not written again.
    saved: Option<Layout>,
    /// Whether the saved layout has been read. Until then, saving would overwrite it.
    restored: bool,
    checking_close: bool,
    /// Managed shells being verified or downloaded, by tab and shell name.
    installing: Vec<(TabId, String)>,
    /// Plugin tools being verified or downloaded, by name.
    tool_downloads: Vec<String>,
    /// Tools verified, or being verified, in this window, by id.
    tools_checked: std::collections::HashSet<String>,
    /// Whether the idle check for the built-in model has been started.
    watching_idle: bool,
    /// Which tip the next new shell's banner shows.
    tip: std::cell::Cell<usize>,
}

impl Blitz {
    fn new(
        assets: (
            config::Config,
            Catalog,
            fonts::Fonts,
            Option<std::path::PathBuf>,
        ),
        (client, ready): (Client, Ready),
        workspace: SharedWorkspace,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut app = Self::with_assets(assets, client, workspace, None, cx);
        app.setup(w, cx);
        app.restore(ready, w, cx);
        app
    }

    /// A window restored from a saved layout in the shared workspace.
    fn restored(
        assets: (
            config::Config,
            Catalog,
            fonts::Fonts,
            Option<std::path::PathBuf>,
        ),
        (client, ready): (Client, Ready),
        workspace: SharedWorkspace,
        saved: RestoredWindow,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut app = Self::with_assets(assets, client, workspace, Some(saved.key), cx);
        app.setup(w, cx);
        app.restore_one(ready, saved.layout, saved.history, w, cx);
        app
    }

    /// A window opened for a torn-out tab, with no saved layout of its own.
    fn seeded(
        assets: (
            config::Config,
            Catalog,
            fonts::Fonts,
            Option<std::path::PathBuf>,
        ),
        client: Client,
        workspace: SharedWorkspace,
        seed: TabSeed,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut app = Self::with_assets(assets, client, workspace, None, cx);
        app.setup(w, cx);
        app.restored = true;
        app.insert_tab(seed, Some(0), w, cx);
        app
    }

    fn with_assets(
        (config, shells, fonts, open_bin): (
            config::Config,
            Catalog,
            fonts::Fonts,
            Option<std::path::PathBuf>,
        ),
        client: Client,
        workspace: SharedWorkspace,
        key: Option<u64>,
        cx: &mut Context<Self>,
    ) -> Self {
        let window_key = key.unwrap_or_else(|| workspace.register_empty());
        for (plugin, skip) in &shells.skipped {
            if let Skip::Invalid(err) = skip {
                eprintln!("blitz: plugin {plugin} not loaded: {err}");
            }
        }
        // A remembered shell that is no longer installed falls back to the system default.
        let shell = config
            .prefs
            .shell
            .as_deref()
            .and_then(|id| shells.shells.iter().position(|shell| shell.id == id));
        let language = i18n::Language::resolve(&shells, &config.settings.ui.language);
        Self {
            ai: ai::Ai::default(),
            settings: settings::Page::default(),
            ui: ui::UiState::default(),
            focus: cx.focus_handle(),
            strip: TabStrip::default(),
            panes: Panes::default(),
            recent: Vec::new(),
            collapsed: Vec::new(),
            live: HashMap::new(),
            plugin_tabs: HashMap::new(),
            search_programs: HashMap::new(),
            grid: (100, 30),
            rename: None,
            tab_search: TabSearch::default(),
            find: Default::default(),
            menu: None,
            selection: None,
            closed: Vec::new(),
            composition: String::new(),
            logos: shells
                .shells
                .iter()
                .map(|shell| shell.icon.map(menu::logo))
                .collect(),
            shells,
            shell,
            config,
            language,
            fonts,
            open_bin,
            client,
            prompting: None,
            workspace,
            window_key,
            saved: None,
            restored: false,
            checking_close: false,
            installing: Vec::new(),
            tool_downloads: Vec::new(),
            tools_checked: Default::default(),
            watching_idle: false,
            // Start somewhere else each launch, so the first tab is not always the same tip.
            tip: std::cell::Cell::new(
                std::time::UNIX_EPOCH
                    .elapsed()
                    .map_or(0, |since| since.subsec_micros() as usize),
            ),
        }
    }

    fn watch_session_events(&mut self, cx: &mut Context<Self>) {
        let events = self.client.side_events();
        cx.spawn(async move |view, cx| {
            while let Ok(event) = events.recv().await {
                let updated = view.update(cx, |app, cx| match event {
                    blitz_ipc::SessionEvent::ClipboardWrite { text, .. } => {
                        if app.config.settings.terminal.clipboard_write {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                        }
                    }
                    blitz_ipc::SessionEvent::ClipboardRead { id, selection } => {
                        if app.config.settings.terminal.clipboard_read {
                            let text = cx
                                .read_from_clipboard()
                                .and_then(|item| item.text())
                                .unwrap_or_default();
                            let reply = encode_osc52_reply(&selection, &text);
                            if let Some(session) = app
                                .live
                                .values()
                                .find_map(|tab| tab.session.as_ref().filter(|s| s.id() == id))
                            {
                                session.input(reply);
                            }
                        }
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn setup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.watch_settings(w, cx);
        self.watch_session_events(cx);
        self.fetch_fonts(cx);
        self.prepare_tools(cx);
        // Focus loss interrupts a drag before its mouse-up arrives.
        cx.observe_window_activation(w, |app, window, cx| {
            if !window.is_window_active() && ui::pressing_tab(app) {
                ui::cancel_drag(app, cx);
            }
        })
        .detach();
        // Closing the window ends its shells. A frontend that crashes leaves them running,
        // and the next one picks them up.
        let view = cx.entity().downgrade();
        w.on_window_should_close(cx, move |w, cx| {
            let Some(view) = view.upgrade() else {
                return true;
            };
            view.update(cx, |app, cx| {
                app.request_close(app.strip.order().to_vec(), true, w, cx);
            });
            false
        });
    }

    /// Takes a new frame from a session. A shell that exits cleanly closes its tab, as in
    /// Windows Terminal; a failure stays open to show its exit code.
    fn receive(&mut self, id: TabId, frame: Arc<Frame>, w: &mut Window, cx: &mut Context<Self>) {
        if frame.ended && frame.exit_code == Some(0) {
            self.dispatch(Action::Exited(id), w, cx);
            return;
        }
        let visible = self.visible().contains(&id);
        let Some(tab) = self.live.get_mut(&id) else {
            return;
        };
        if let Some(session) = &tab.session {
            blitz_diagnostics::stage(session.id(), blitz_diagnostics::Stage::UiUpdated);
        }
        let cwd_changed = tab.frame.cwd != frame.cwd;
        let record_cwd = self.config.settings.terminal.history
            && !tab.elevated
            && cwd_changed.then(|| frame.cwd.clone()).flatten().is_some();
        // ConPTY can send a title and an empty grid before a shell is interactive.
        // Once the first output arrives, clearing the screen must not restart the spinner.
        let loading = tab.loading && !frame_ends_loading(&frame);
        let changed = tab.frame.title != frame.title
            || cwd_changed
            || tab.frame.error != frame.error
            || tab.loading != loading;
        tab.loading = loading;
        let activity = tab_activity(visible, loading);
        let changed = changed || tab.activity != activity;
        tab.activity = activity;
        if visible || changed {
            cx.notify();
        }
        // Rows keep their place in the history until it is cleared, or drops its oldest part.
        let moved = match (tab.frame.view, frame.view) {
            (Some(old), Some(new)) => new.total < old.total,
            (old, new) => old != new,
        };
        tab.frame = frame;
        if record_cwd && let Some(cwd) = tab.frame.cwd.clone() {
            self.record_directory(&cwd, cx);
        }
        if moved && self.selection.as_ref().is_some_and(|(tab, _)| *tab == id) {
            self.selection = None;
        }
        ui::follow_drag(self, id);
    }

    fn record_directory(&self, cwd: &std::path::Path, cx: &mut Context<Self>) {
        if let Some((path, entries)) = cx.global::<history::Directories>().record(cwd) {
            cx.background_spawn(async move {
                if let Err(err) = history::Directories::save(&path, &entries) {
                    eprintln!("blitz: could not save {}: {err}", path.display());
                }
            })
            .detach();
        }
    }

    fn title(&self, id: TabId) -> String {
        let tab = &self.live[&id];
        if let Some(name) = &tab.name {
            return name.clone();
        }
        title::automatic(
            self.config.settings.ui.tab_title,
            &tab.frame.title,
            &tab.launch.program,
            tab.frame.cwd.as_deref(),
        )
    }

    fn group_collapsed(&self, id: TabId) -> bool {
        self.collapsed.iter().any(|group| group.contains(&id))
    }

    fn tabs(&self) -> Vec<Tab> {
        let shown = self
            .shown()
            .map(|id| self.panes.members(id))
            .unwrap_or_default();
        let active = self.strip.active();
        let mut tabs = self
            .strip
            .order()
            .iter()
            .map(|&id| {
                if id == SETTINGS {
                    return Tab {
                        collapsed: false,
                        id,
                        title: self
                            .tr(if self.settings.setup.is_some() {
                                Text::Onboarding
                            } else {
                                Text::Settings
                            })
                            .to_string(),
                        icon: self.settings.setup.map(|_| Cow::Borrowed(ui::icons::LOGO)),
                        loading: false,
                        group_tint: None,
                        tint: None,
                        pinned: false,
                        active: active == Some(id),
                        shown: active == Some(id),
                        group: None,
                        activity: false,
                        elevated: false,
                    };
                }
                if let Some(plugin) = self.plugin_tabs.get(&id) {
                    let title = plugin
                        .host
                        .as_ref()
                        .and_then(|h| h.surface().title.clone())
                        .unwrap_or_else(|| plugin.title.clone());
                    return Tab {
                        collapsed: false,
                        id,
                        title,
                        icon: plugin.icon.clone(),
                        loading: false,
                        group_tint: None,
                        tint: None,
                        pinned: false,
                        active: active == Some(id),
                        shown: active == Some(id),
                        group: None,
                        activity: false,
                        elevated: false,
                    };
                }
                let members = self.panes.members(id);
                Tab {
                    collapsed: false,
                    id,
                    loading: self.live[&id].loading,
                    title: self.title(id),
                    icon: None,
                    group_tint: self.live[&id].group_tint,
                    tint: self.live[&id].tint,
                    pinned: self.live[&id].pinned,
                    active: active == Some(id),
                    shown: shown.contains(&id),
                    group: (members.len() > 1)
                        .then(|| members.iter().copied().min_by_key(|tab| tab.0))
                        .flatten(),
                    activity: self.live[&id].activity,
                    elevated: self.live[&id].elevated,
                }
            })
            .collect();
        if !self.find.output
            && self
                .tab_search
                .query()
                .is_some_and(|q| !q.trim().is_empty())
        {
            self.tab_search.filter(&mut tabs);
        } else {
            for members in &self.collapsed {
                collapse_tabs(&mut tabs, members, &self.recent, &self.tr(Text::Group));
            }
        }
        tabs
    }

    /// A pane of the split the terminal shows: the focused one, unless a tab dragged over the
    /// terminal is looking at the split it would join.
    fn shown(&self) -> Option<TabId> {
        ui::peek(self)
            .or(self.strip.active())
            .filter(|id| *id != SETTINGS && !self.plugin_tabs.contains_key(id))
    }

    /// The panes on screen: the shown split's, or only its maximized pane.
    fn visible(&self) -> Vec<TabId> {
        let Some(id) = self.shown() else {
            return Vec::new();
        };
        match self.panes.zoomed(id) {
            Some(zoom) => vec![zoom],
            None => self.panes.members(id),
        }
    }

    fn active(&self) -> Option<&LiveTab> {
        self.strip.active().and_then(|id| self.live.get(&id))
    }

    fn frame(&self) -> Arc<Frame> {
        self.active().map(|t| t.frame.clone()).unwrap_or_default()
    }

    fn session(&self) -> Option<&Session> {
        self.active()?.session.as_ref()
    }

    /// The selection in the focused pane.
    fn selection(&self) -> Option<&Selection> {
        self.selection
            .as_ref()
            .filter(|(id, _)| self.strip.active() == Some(*id))
            .map(|(_, selection)| selection)
    }

    /// Copies the selection in the focused pane, if there is one. Text scrolled out of view
    /// comes from the session and reaches the clipboard a moment later.
    fn copy_selection(&self, cx: &mut Context<Self>) -> bool {
        use selection::Copied;
        let (start, end) = match self.selection().and_then(|s| s.text(&self.frame())) {
            Some(Copied::Visible(text)) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                return true;
            }
            Some(Copied::Beyond(start, end)) => (start, end),
            None => return false,
        };
        let Some(session) = self.session() else {
            return false;
        };
        let text = session.text(start, end);
        cx.spawn(async move |view, cx| {
            if let Ok(text) = text.recv().await
                && !text.is_empty()
            {
                let _ = view.update(cx, |_, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                });
            }
        })
        .detach();
        true
    }
}

/// Maximum clipboard text bytes sent in response to an approved OSC 52 read query.
const MAX_CLIPBOARD_BYTES: usize = 1 << 20;

/// Encodes an OSC 52 response payload for an approved clipboard read request.
fn encode_osc52_reply(selection: &str, text: &str) -> Vec<u8> {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let sel: String = selection
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(16)
        .collect();
    let sel = if sel.is_empty() { "c" } else { &sel };
    let truncated = &text[..text.floor_char_boundary(text.len().min(MAX_CLIPBOARD_BYTES))];
    let bytes = truncated.as_bytes();
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        encoded.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        encoded.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        encoded.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        encoded.push(if chunk.len() > 2 {
            TABLE[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    format!("\x1b]52;{sel};{encoded}\x07").into_bytes()
}

impl Render for Blitz {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Reveal newly added panes and discard groups that no longer exist.
        self.collapsed
            .retain(|members| self.panes.members(members[0]) == *members);
        self.sync_find(0);
        if !self.watching_idle
            && self.restored
            && self.settings.setup.is_none()
            && (self.config.settings.ai.mode == blitz_settings::AiMode::Builtin
                || cx.global::<builtin::Builtin>().phase() != builtin::Phase::Idle)
        {
            self.watching_idle = true;
            self.watch_idle(cx);
        }
        ui::render(self, w, cx)
    }
}

/// Whether `frame` ends the startup spinner.
fn frame_ends_loading(frame: &Frame) -> bool {
    frame.ended || frame.error.is_some() || frame.rows.iter().any(|row| !row.is_empty())
}

/// Whether a background tab shows unseen activity.
fn tab_activity(visible: bool, loading: bool) -> bool {
    !visible && !loading
}

/// Connects to the session server, starting the one installed beside this executable when
/// none is running. The connection is made while the window opens.
fn session_client(language: &i18n::Language) -> (Client, Ready) {
    let endpoint = match blitz_ipc::Endpoint::locate() {
        Ok(endpoint) => endpoint,
        Err(err) => {
            let error = err.to_string();
            return Client::unavailable(
                language.format(Text::ServerFolderFailed, &[("error", &error)]),
            );
        }
    };
    let server = std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name(format!("blitz-server{}", std::env::consts::EXE_SUFFIX)));
    Client::start(blitz_ipc::Options::new(endpoint, server))
}

/// Ends the whole window on a panic in any thread. The session server keeps the shells and the
/// next start shows them again, which beats a window left running without one of its threads.
fn abort_on_panic() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        std::process::abort();
    }));
}

fn main() {
    abort_on_panic();
    let _diagnostics = blitz_diagnostics::start(
        blitz_diagnostics::Role::Frontend,
        blitz_ipc::protocol::VERSION,
    );
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(|cx| {
            #[cfg(target_os = "macos")]
            ui::app_icon::set_dock_icon();
            let config = config::Config::load();
            if config.error.is_some() || !config.problems.is_empty() {
                blitz_diagnostics::event(blitz_diagnostics::Event::SettingsWarning);
            }
            let catalog = Catalog::load_all(|id| config.prefs.plugin_enabled(id));
            // One model server for every window, stopped when Blitz quits. On Windows it also
            // ends with a crashed Blitz.
            let builtin = builtin::Builtin::new(&catalog);
            builtin.configure(
                &config.settings.ai.builtin_model,
                config.settings.ai.reasoning,
            );
            cx.set_global(builtin);
            cx.on_app_quit(|cx| {
                cx.global::<builtin::Builtin>().stop();
                async {}
            })
            .detach();
            // Updates download in the background and wait for the user to restart.
            cx.set_global(update::Updater::new());
            update::watch(cx);
            cx.set_global(history::Directories::load());
            let language = i18n::Language::resolve(&catalog, &config.settings.ui.language);
            let client = session_client(&language);
            // Before the window opens, so the first frame already uses the chosen font.
            let fonts = fonts::Fonts::new(catalog.fonts.clone(), &config.settings, cx);
            let open_bin = match blitz_plugins::open_command::prepare_bin_dir() {
                Ok(dir) => dir,
                Err(err) => {
                    eprintln!("blitz: could not prepare the open command: {err}");
                    None
                }
            };
            let workspace = SharedWorkspace::locate();
            let unsaved = workspace.clone();
            cx.on_app_quit(move |_| {
                if let Err(err) = unsaved.flush() {
                    eprintln!("blitz: could not save the window layout: {err}");
                }
                async {}
            })
            .detach();
            let options = ui::options(cx);
            let window = cx.open_window(options, |w, cx| {
                w.set_window_title("Blitz");
                let app = cx.new(|cx| {
                    Blitz::new((config, catalog, fonts, open_bin), client, workspace, w, cx)
                });
                w.focus(&app.read(cx).focus.clone(), cx);
                app
            });
            cx.spawn(async move |_| {
                window.await.expect("open Blitz");
            })
            .detach();
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loading_ends_on_output_error_or_exit_not_on_an_empty_grid() {
        assert!(!frame_ends_loading(&Frame::default()));
        let titled = Frame {
            title: "shell".into(),
            ..Frame::default()
        };
        assert!(!frame_ends_loading(&titled));
        let failed = Frame {
            error: Some("failed".into()),
            ..Frame::default()
        };
        assert!(frame_ends_loading(&failed));
        let ended = Frame {
            ended: true,
            ..Frame::default()
        };
        assert!(frame_ends_loading(&ended));
        let mut output = Frame {
            rows: vec![Default::default()],
            ..Frame::default()
        };
        assert!(!frame_ends_loading(&output));
        output.rows = vec![
            [blitz_core::Run {
                width: 1,
                text: "x".into(),
                ..blitz_core::Run::default()
            }]
            .into(),
        ];
        assert!(frame_ends_loading(&output));
    }

    #[test]
    fn hidden_tabs_only_show_activity_once_loading_finishes() {
        assert!(!tab_activity(false, true));
        assert!(tab_activity(false, false));
        assert!(!tab_activity(true, false));
        assert!(!tab_activity(true, true));
    }
}
