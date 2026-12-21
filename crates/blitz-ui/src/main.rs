//! The native Blitz application.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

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
mod line;
mod menu;
mod onboarding;
mod selection;
mod settings;
mod title;
mod tools;
mod ui;
mod update;
mod watch;
mod workspace;
use gpui::AppContext;

use blitz_core::{
    Cell, Frame, Launch, Panes, SessionId, TabId, TabStrip,
    panes::{Path, Side},
};
use blitz_ipc::{Client, Frames, History, Ready, Session, SessionInfo};
use blitz_plugins::{Catalog, ManagedProgram, Permission, PluginTab, Skip, wasm};
use gpui::{
    Bounds, Context, FocusHandle, IntoElement, Pixels, Point, QuitMode, Render, Task, Window,
    WindowBounds, point, size,
};
use i18n::Text;
use input::{TabSearch, TextEdit, install_input};
use menu::{Command, Menu};
use selection::{Selection, Unit};
use settings::SETTINGS;
use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use workspace::{Layout, SavedTab, SharedWorkspace};

/// How long closing the window waits for the session server to hear that its sessions end.
const FLUSH_TIMEOUT: Duration = Duration::from_millis(500);

/// How long closing the window waits for the server to capture every tab's history.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(3);

enum FrameSource {
    Connected(Frames),
    /// A managed shell to verify before it starts.
    Install(ManagedProgram),
    /// Starts the shell on the elevated session server, once the user consents.
    Elevate(Option<ManagedProgram>),
}

/// The state a tab carries between windows, or into a new one.
struct TabSeed {
    id: TabId,
    name: Option<String>,
    launch: Launch,
    tint: Option<u8>,
    pinned: bool,
    loading: bool,
    activity: bool,
    frame: Arc<Frame>,
    grid: (u16, u16),
    /// The running session to attach to in the destination window.
    session: Option<SessionId>,
}

/// One saved window waiting for its Blitz window to open.
struct RestoredWindow {
    key: u64,
    layout: Layout,
    history: Vec<Option<String>>,
}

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

/// Runtime state for a custom non-terminal tab backed by a sandboxed WebAssembly plugin.
struct PluginTabRuntime {
    plugin_id: String,
    /// Catalog id such as `blitz.sqlite-browser/sqlite-browser`, used for layout restore.
    tab_id: String,
    bundled: bool,
    declared_permissions: Vec<Permission>,
    title: String,
    icon: Option<Cow<'static, [u8]>>,
    host: Option<wasm::WasmTabHost>,
    error: Option<String>,
    /// Last painted bounds and character grid, for translating pointer positions.
    area: Option<Bounds<Pixels>>,
    grid: (usize, usize),
    picking: bool,
    _ticker: Option<Task<()>>,
}

impl PluginTabRuntime {
    fn resize(&mut self, cols: usize, rows: usize) {
        if let Some(host) = &mut self.host
            && let Err(err) = host.resize(cols, rows)
        {
            self.error = Some(err.to_string());
        }
    }

    fn key(&mut self, key: wasm::PluginKey) -> bool {
        let Some(host) = &mut self.host else {
            return false;
        };
        match host.key(key) {
            Ok(handled) => handled,
            Err(err) => {
                self.error = Some(err.to_string());
                true
            }
        }
    }

    fn text(&mut self, text: &str) -> bool {
        let Some(host) = &mut self.host else {
            return false;
        };
        match host.text(text) {
            Ok(handled) => handled,
            Err(err) => {
                self.error = Some(err.to_string());
                true
            }
        }
    }

    fn paste(&mut self, text: &str) -> bool {
        let Some(host) = &mut self.host else {
            return false;
        };
        match host.paste(text) {
            Ok(handled) => handled,
            Err(err) => {
                self.error = Some(err.to_string());
                true
            }
        }
    }

    fn mouse(&mut self, kind: i32, x: i32, y: i32, button: i32) -> bool {
        let Some(host) = &mut self.host else {
            return false;
        };
        match host.mouse(kind, x, y, button) {
            Ok(handled) => handled,
            Err(err) => {
                self.error = Some(err.to_string());
                true
            }
        }
    }

    fn tick(&mut self, elapsed_ms: u32) -> bool {
        let Some(host) = &mut self.host else {
            return false;
        };
        match host.tick(elapsed_ms) {
            Ok(updated) => updated,
            Err(err) => {
                self.error = Some(err.to_string());
                true
            }
        }
    }

    fn sync_permissions(&mut self, granted: &[Permission]) {
        if let Some(host) = &mut self.host {
            host.set_permissions(granted);
            if !host.has_permission(Permission::CustomTabs) {
                self.host = None;
            }
        }
    }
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

/// Where a tab dragged over the terminal lands.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Dock {
    /// On one side of a pane, taking half of it.
    Pane(TabId, Side),
    /// Along a whole edge of the shown split, which has this member.
    Edge(TabId, Side),
}

enum Action {
    /// Opens Ask AI, asking a question right away if given.
    Ask(Option<String>),
    CommandBar(menu::BarMode),
    /// Opens a plugin's Command Bar search (an index into the catalog).
    BarSearch(usize),
    SearchTabs,
    SearchOutput,
    ToggleGroupTabs(TabId),
    ClearTabSearch,
    New,
    NewAdmin,
    Select(TabId),
    Close(TabId),
    Exited(TabId),
    Move(TabId, usize),
    Rename(TabId),
    Caret(usize, bool),
    Commit,
    Cancel,
    Menu(TabId, Point<Pixels>),
    /// The pane menu, which focuses the pane first.
    TerminalMenu(TabId, Point<Pixels>),
    /// Splits the focused pane with a new one running the same shell, on a side or, without
    /// one, along its longer edge.
    Split(Option<Side>),
    /// Moves focus to the nearest pane toward a side.
    Focus(Side),
    /// Moves the focused pane's nearest divider toward a side.
    Nudge(Side),
    /// Maximizes the focused pane within its split, or restores the split.
    Zoom,
    /// Shows a tab in the visible split.
    Dock(TabId, Dock),
    /// Takes a pane out of its split into a tab of its own.
    Unsplit(TabId),
    /// Moves the divider of the split at a path to a window coordinate along its direction.
    Divider(Path, f32),
    /// Shares a split's space equally among its panes.
    Balance(Path),
    /// Opens the top-left Blitz application menu popover.
    AppMenu,
    /// Opens the new-tab popover under the split button; from the keyboard, the chosen shell
    /// is focused.
    NewTabMenu(bool),
    /// Lists settings that could not be applied, under the ribbon's warning.
    SettingsMenu(Point<Pixels>),
    /// Opens the ready update's details below the ribbon button.
    UpdateMenu(Point<Pixels>),
    Hover(usize),
    Choose(usize),
    /// Lines toward older output, and the column and row under the pointer for a wheel.
    Scroll(TabId, i32, Option<(u16, u16)>),
    Resize(TabId, u16, u16, (u16, u16)),
    /// Starts a text selection at a cell of a pane, or extends the current one.
    SelectText(TabId, Cell, Unit, bool),
    ExtendText(Cell),
    /// Ends a selection gesture; a press that never moved selects nothing.
    FinishText,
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

/// How many closed tabs can be reopened.
const REOPEN_LIMIT: usize = 16;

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

    /// Once the session server answers, brings back the saved layout: shells a crashed
    /// frontend left running are shown again, and the others start anew above the history
    /// saved when the window closed. Running sessions the layout does not know get tabs of
    /// their own, and an empty window gets a new tab.
    fn restore(&mut self, ready: Ready, w: &mut Window, cx: &mut Context<Self>) {
        let workspace = self.workspace.clone();
        let keep_history = self.config.settings.terminal.restore_history;
        cx.spawn_in(w, async move |view, cx| {
            // Without a server, the new tab shows why.
            let mut sessions = ready
                .recv()
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            // A session shown elsewhere means another process owns the saved windows.
            let shared = sessions.iter().any(|session| session.attached);
            sessions.retain(|session| !session.attached);
            let saved = cx
                .background_spawn(async move {
                    if shared {
                        return Vec::new();
                    }
                    workspace.load_saved(keep_history)
                })
                .await;
            let _ = view.update_in(cx, |app, w, cx| {
                let mut saved = saved.into_iter();
                let mut extra = Vec::new();
                if let Some((layout, history)) = saved.next() {
                    app.workspace.place_layout(app.window_key, &layout);
                    app.rebuild(layout, history, &mut sessions, w, cx);
                }
                for (layout, history) in saved {
                    let key = app.workspace.reserve(&layout);
                    extra.push(RestoredWindow {
                        key,
                        layout,
                        history,
                    });
                }
                for info in sessions {
                    let (session, updates) = app.client.attach(info.id);
                    session.resize(app.grid.0, app.grid.1);
                    let id = app.add(
                        None,
                        (info.launch, app.grid),
                        Some(session),
                        FrameSource::Connected(updates),
                        w,
                        cx,
                    );
                    app.select(id);
                }
                if app.strip.order().is_empty() {
                    if app.config.first_run {
                        app.select(SETTINGS);
                        app.settings.setup_step(0);
                    } else {
                        app.new_terminal_tab(w, cx);
                    }
                }
                ui::begin_restore(app);
                app.restored = true;
                app.persist();
                for saved in extra {
                    app.open_restored(saved, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Restores one saved window from the shared workspace.
    fn restore_one(
        &mut self,
        ready: Ready,
        layout: Layout,
        history: Vec<Option<String>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(w, async move |view, cx| {
            let mut sessions = ready
                .recv()
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
            let _ = view.update_in(cx, |app, w, cx| {
                app.rebuild(layout, history, &mut sessions, w, cx);
                ui::begin_restore(app);
                app.restored = true;
                app.persist();
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens a window for another saved layout from the workspace.
    fn open_restored(&mut self, saved: RestoredWindow, cx: &mut Context<Self>) {
        let key = saved.key;
        let config = self.config.clone();
        let shells = self.shells.clone();
        let open_bin = self.open_bin.clone();
        let workspace = self.workspace.clone();
        let app_ctx: &mut gpui::App = std::borrow::BorrowMut::borrow_mut(cx);
        let options = ui::options(app_ctx);
        let task = app_ctx.open_window(options, move |w, cx| {
            w.set_window_title("Blitz");
            let language = i18n::Language::resolve(&shells, &config.settings.ui.language);
            let (client, ready) = session_client(&language);
            let fonts = fonts::Fonts::new(shells.fonts.clone(), &config.settings, cx);
            let app = cx.new(|cx| {
                Blitz::restored(
                    (config, shells, fonts, open_bin),
                    (client, ready),
                    workspace,
                    saved,
                    w,
                    cx,
                )
            });
            w.focus(&app.read(cx).focus.clone(), cx);
            app
        });
        let workspace = self.workspace.clone();
        cx.spawn(async move |_, _| {
            if let Err(err) = task.await {
                eprintln!("blitz: could not restore a window: {err}");
                workspace.discard(key);
            }
        })
        .detach();
    }

    /// Opens the tabs of a saved layout, reattaching the running sessions it names, and
    /// splits and focuses them as saved.
    fn rebuild(
        &mut self,
        layout: Layout,
        mut history: Vec<Option<String>>,
        running: &mut Vec<SessionInfo>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        history.resize(layout.tabs.len(), None);
        let mut ids = Vec::new();
        for (saved, history) in layout.tabs.into_iter().zip(history) {
            if let Some(tab_id) = saved.plugin {
                let spec = self
                    .shells
                    .tabs
                    .iter()
                    .find(|tab| tab.id == tab_id && self.plugin_tab_available(tab))
                    .cloned();
                let id = match spec {
                    Some(spec) => {
                        let id = self.open_plugin_spec(spec, w, cx);
                        if let Some(tab) = self.plugin_tabs.get_mut(&id)
                            && let Some(name) = saved.name
                        {
                            tab.title = name;
                        }
                        self.strip.open(id);
                        id
                    }
                    None => self.open_with(saved.name, self.launch(), self.grid, None, w, cx),
                };
                ids.push(id);
                continue;
            }
            let launch = saved.launch.unwrap_or_else(|| self.launch());
            let live = saved
                .session
                .and_then(|id| running.iter().position(|info| info.id == id))
                .map(|i| running.remove(i));
            let id = match live {
                Some(info) => {
                    let (session, updates) = self.client.attach(info.id);
                    session.resize(self.grid.0, self.grid.1);
                    let source = FrameSource::Connected(updates);
                    let launch = (launch, self.grid);
                    self.add(saved.name, launch, Some(session), source, w, cx)
                }
                None => self.open_with(saved.name, launch, self.grid, history, w, cx),
            };
            if let Some(tab) = self.live.get_mut(&id) {
                tab.group_tint = saved.group_tint.filter(|i| (1..=6).contains(i));
                tab.tint = saved.tint.filter(|i| *i < 28);
                tab.pinned = saved.pinned;
            }
            ids.push(id);
        }
        for split in &layout.splits {
            if let Some(tree) = split.load(&ids) {
                self.panes.insert(tree);
            }
        }
        self.arrange(ids.clone());
        let active = layout.active.and_then(|i| ids.get(i)).or(ids.first());
        if let Some(&id) = active {
            self.select(id);
        }
    }

    /// Tabs that survive restart: terminal sessions and plugin tabs, not the Settings page.
    fn saved_order(&self) -> Vec<TabId> {
        self.strip
            .order()
            .iter()
            .copied()
            .filter(|id| {
                *id != SETTINGS && (self.live.contains_key(id) || self.plugin_tabs.contains_key(id))
            })
            .collect()
    }

    /// The window as it would be saved now.
    fn layout(&self) -> Layout {
        let order = self.saved_order();
        Layout {
            tabs: order
                .iter()
                .map(|id| {
                    if let Some(plugin) = self.plugin_tabs.get(id) {
                        return SavedTab {
                            session: None,
                            launch: None,
                            plugin: Some(plugin.tab_id.clone()),
                            name: Some(plugin.title.clone()),
                            group_tint: None,
                            tint: None,
                            pinned: false,
                        };
                    }
                    let tab = &self.live[id];
                    SavedTab {
                        session: if tab.elevated {
                            None
                        } else {
                            tab.session.as_ref().map(Session::id)
                        },
                        launch: Some(tab.launch.clone()),
                        plugin: None,
                        name: tab.name.clone(),
                        group_tint: self.panes.grouped(*id).then_some(tab.group_tint).flatten(),
                        tint: tab.tint,
                        pinned: tab.pinned,
                    }
                })
                .collect(),
            splits: workspace::save_splits(&self.panes, &order),
            active: self
                .recent
                .first()
                .and_then(|active| order.iter().position(|id| id == active)),
        }
    }

    /// Saves the layout if it changed, so even a crash keeps it. The workspace writes it off
    /// the UI thread.
    fn persist(&mut self) {
        if !self.restored {
            return;
        }
        let layout = self.layout();
        if self.saved.as_ref() == Some(&layout) {
            return;
        }
        self.workspace.save_layout(self.window_key, &layout);
        self.saved = Some(layout);
    }

    /// Ends every shell in this window and waits briefly for the server to hear it. Each
    /// tab's folder is saved first, and its output too when `terminal.restore_history` is on.
    fn end_sessions(&mut self) {
        if self.restored {
            self.save_on_close();
        }
        self.strip = TabStrip::default();
        self.panes = Panes::default();
        for (_, tab) in self.live.drain() {
            if let Some(session) = tab.session {
                session.close();
            }
        }
        self.client.flush(FLUSH_TIMEOUT);
    }

    /// Stops treating `id` as waiting for a consent prompt.
    fn end_prompt(&mut self, id: TabId) {
        if self.prompting == Some(id) {
            self.prompting = None;
        }
    }

    /// Shows why a tab could not start, in the tab itself.
    fn fail(&mut self, id: TabId, message: String, cx: &mut Context<Self>) {
        blitz_diagnostics::event(blitz_diagnostics::Event::LaunchFailed);
        if let Some(tab) = self.live.get_mut(&id) {
            tab.loading = false;
            tab.frame = Arc::new(Frame {
                error: Some(message),
                ..Default::default()
            });
        }
        cx.notify();
    }

    fn save_on_close(&mut self) {
        let order = self.saved_order();
        let pending: Vec<_> = order
            .iter()
            .map(|id| {
                self.live
                    .get(id)
                    .and_then(|tab| tab.session.as_ref())
                    .map(Session::export)
            })
            .collect();
        let deadline = Instant::now() + EXPORT_TIMEOUT;
        let exports: Vec<Option<History>> = pending
            .into_iter()
            .map(|export| wait(export?, deadline))
            .collect();
        let mut layout = self.layout();
        for (tab, export) in layout.tabs.iter_mut().zip(&exports) {
            // The sessions end now; the next start begins new ones where these left off.
            tab.session = None;
            if let (Some(launch), Some(cwd)) = (
                tab.launch.as_mut(),
                export.as_ref().and_then(|export| export.cwd.clone()),
            ) {
                launch.cwd = Some(cwd);
            }
        }
        let history: Vec<Option<String>> = exports
            .into_iter()
            .zip(&order)
            .map(|(export, id)| {
                // A managed shell still installing keeps the history it was restored with.
                let text = export.map(|export| export.text);
                let fallback = self.live.get(id).and_then(|tab| tab.history.clone());
                text.or(fallback).filter(|text| !text.is_empty())
            })
            .collect();
        let keep =
            self.config.settings.terminal.restore_history && history.iter().any(Option::is_some);
        if let Err(err) = self
            .workspace
            .save_close(self.window_key, &layout, &history, keep)
        {
            eprintln!("blitz: could not save the window layout: {err}");
        }
    }

    /// Chooses the shell for new tabs and remembers it for the next launch.
    fn choose_shell(&mut self, choice: Option<usize>, cx: &mut Context<Self>) {
        self.shell = choice;
        self.config.prefs.shell = choice.map(|i| self.shells.shells[i].id.clone());
        self.config.save_prefs(cx);
    }

    /// Opens the settings file in the system's editor for TOML files.
    fn open_settings_file(&self, cx: &mut Context<Self>) {
        if let Some(path) = &self.config.settings_path {
            cx.open_with_system(path);
        }
    }

    /// What a new tab runs: the chosen shell, or the system default, starting in the focused
    /// tab's working directory when that preference is on.
    fn launch(&self) -> Launch {
        let mut launch = self
            .shell
            .and_then(|i| self.shells.shells.get(i))
            .map_or_else(blitz_plugins::system_default, |shell| shell.launch.clone());
        if self.config.prefs.current_directory
            && let Some(cwd) = self.frame().cwd.clone()
        {
            launch.cwd = Some(cwd);
        }
        launch
    }

    /// Applies launch-time shell helpers enabled by current settings, and plugin tools.
    fn spawn_launch(&self, base: &Launch) -> Launch {
        let mut launch = base.clone();
        if self.config.settings.terminal.open_command {
            blitz_plugins::open_command::apply(&mut launch, self.open_bin.as_deref());
        }
        self.apply_tools(&mut launch);
        blitz_plugins::rulesets::apply(&mut launch, self.config.settings.terminal.tool_rulesets);
        launch
    }

    fn open(
        &mut self,
        name: Option<String>,
        launch: Launch,
        grid: (u16, u16),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        let id = self.open_with(name, launch, grid, None, w, cx);
        if self.restored {
            self.tab_sound();
        }
        id
    }

    /// Opens a tab whose new shell starts above `history` from an earlier session.
    fn open_with(
        &mut self,
        name: Option<String>,
        launch: Launch,
        grid: (u16, u16),
        history: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        // Retries a tool whose download failed; tools already checked cost nothing.
        self.prepare_tools(cx);
        // Duplicated and reopened tabs keep their own launch even after the menu choice changes.
        let managed = self
            .shells
            .shells
            .iter()
            .find(|shell| shell.launch.program == launch.program && shell.managed.is_some())
            .and_then(|shell| shell.managed.clone());
        let Some(program) = managed else {
            return self.open_prepared(name, launch, grid, history, w, cx);
        };
        let id = self.add(
            name,
            (launch, grid),
            None,
            FrameSource::Install(program),
            w,
            cx,
        );
        if let Some(tab) = self.live.get_mut(&id) {
            tab.history = history;
            tab.line = ai::fresh_line();
        }
        id
    }

    /// The launch is a system shell or its managed package has already been verified.
    fn open_prepared(
        &mut self,
        name: Option<String>,
        launch: Launch,
        grid: (u16, u16),
        history: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        let spawn = self.spawn_launch(&launch);
        let (session, updates) = self.client.restore(spawn, grid, history);
        let id = self.add(
            name,
            (launch, grid),
            Some(session),
            FrameSource::Connected(updates),
            w,
            cx,
        );
        if let Some(tab) = self.live.get_mut(&id) {
            tab.line = ai::fresh_line();
        }
        id
    }

    /// Opens one administrator shell: the system launcher in front of the shell on Unix, or
    /// the shell on the elevated session server on Windows. Neither changes the chosen shell.
    fn admin(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(method) = elevate::method() else {
            return;
        };
        let shell = self.launch();
        let id = match &method {
            elevate::Method::Launcher(_) => {
                let launch = elevate::launch(&method, &shell);
                self.open(None, launch, self.grid, w, cx)
            }
            elevate::Method::Server => {
                if self.prompting.is_some() {
                    return;
                }
                let id = self.open_elevated(shell, w, cx);
                self.tab_sound();
                self.prompting = Some(id);
                id
            }
        };
        if let Some(tab) = self.live.get_mut(&id) {
            tab.elevated = true;
        }
        self.select(id);
    }

    /// Opens a tab whose shell starts on the elevated session server, asking for consent
    /// first when no server of this frontend is running.
    fn open_elevated(&mut self, launch: Launch, w: &mut Window, cx: &mut Context<Self>) -> TabId {
        let managed = self
            .shells
            .shells
            .iter()
            .find(|shell| shell.launch.program == launch.program && shell.managed.is_some())
            .and_then(|shell| shell.managed.clone());
        self.add(
            None,
            (launch, self.grid),
            None,
            FrameSource::Elevate(managed),
            w,
            cx,
        )
    }

    /// Shows a session in a new tab.
    fn add(
        &mut self,
        name: Option<String>,
        (launch, grid): (Launch, (u16, u16)),
        session: Option<Session>,
        source: FrameSource,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        let id = next_tab_id();
        let elevated = matches!(&source, FrameSource::Elevate(_));
        if matches!(
            &source,
            FrameSource::Install(_) | FrameSource::Elevate(Some(_))
        ) {
            let name = self
                .shells
                .shells
                .iter()
                .find(|shell| shell.launch.program == launch.program)
                .map(|shell| shell.name.clone())
                .unwrap_or_default();
            self.installing.push((id, name));
        }
        let task = cx.spawn_in(w, async move |view, cx| {
            let updates = match source {
                FrameSource::Connected(frames) => frames,
                FrameSource::Install(program) => {
                    let result = cx
                        .background_executor()
                        .spawn(async move { program.prepare() })
                        .await;
                    let Ok(Some(frames)) = view.update_in(cx, |app, _, cx| {
                        app.installing.retain(|(tab, _)| *tab != id);
                        if let Err(err) = result {
                            let error = err.to_string();
                            let message = app.format(Text::ShellSetupFailed, &[("error", &error)]);
                            app.fail(id, message, cx);
                            return None;
                        }
                        let tab = app.live.get_mut(&id)?;
                        let (base, grid, history) =
                            (tab.launch.clone(), tab.grid, tab.history.take());
                        let spawn = app.spawn_launch(&base);
                        let (session, frames) = app.client.restore(spawn, grid, history);
                        let tab = app.live.get_mut(&id)?;
                        tab.session = Some(session);
                        app.persist();
                        cx.notify();
                        Some(frames)
                    }) else {
                        return;
                    };
                    frames
                }
                FrameSource::Elevate(managed) => {
                    if let Some(program) = managed {
                        let result = cx
                            .background_executor()
                            .spawn(async move { program.prepare() })
                            .await;
                        let _ = view.update(cx, |app, cx| {
                            app.installing.retain(|(tab, _)| *tab != id);
                            cx.notify();
                        });
                        if let Err(err) = result {
                            let error = err.to_string();
                            let _ = view.update_in(cx, |app, _, cx| {
                                app.end_prompt(id);
                                let message =
                                    app.format(Text::ShellSetupFailed, &[("error", &error)]);
                                app.fail(id, message, cx);
                            });
                            return;
                        }
                    }
                    let result = cx
                        .background_executor()
                        .spawn(async move { elevation_client().await })
                        .await;
                    let client = match result {
                        Ok(client) => client,
                        Err(err) => {
                            let _ = view.update_in(cx, |app, _, cx| {
                                app.end_prompt(id);
                                let message = match err {
                                    blitz_ipc::ElevateError::Cancelled => {
                                        app.tr(Text::ElevationCancelled).to_string()
                                    }
                                    blitz_ipc::ElevateError::Failed(error) => {
                                        app.format(Text::ElevationFailed, &[("error", &error)])
                                    }
                                };
                                app.fail(id, message, cx);
                            });
                            return;
                        }
                    };
                    let Ok(Some(frames)) = view.update_in(cx, |app, _, cx| {
                        app.end_prompt(id);
                        let tab = app.live.get_mut(&id)?;
                        let (base, grid, history) =
                            (tab.launch.clone(), tab.grid, tab.history.take());
                        let spawn = app.spawn_launch(&base);
                        let (session, frames) = client.restore(spawn, grid, history);
                        let tab = app.live.get_mut(&id)?;
                        tab.session = Some(session);
                        app.persist();
                        cx.notify();
                        Some(frames)
                    }) else {
                        return;
                    };
                    frames
                }
            };
            while let Ok(frame) = updates.recv().await {
                let update = view.update_in(cx, |app, w, cx| app.receive(id, frame, w, cx));
                if update.is_err() {
                    break;
                }
            }
        });
        self.live.insert(
            id,
            LiveTab {
                loading: session.is_none(),
                opened: Instant::now(),
                session,
                frame: Arc::default(),
                launch,
                elevated,
                name,
                group_tint: None,
                tint: None,
                pinned: false,
                activity: false,
                grid,
                history: None,
                line: line::Line::default(),
                _updates: task,
            },
        );
        self.strip.open(id);
        id
    }

    /// Streams a session's frames into this window until the channel closes.
    fn watch_frames(
        id: TabId,
        updates: Frames,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn_in(w, async move |view, cx| {
            while let Ok(frame) = updates.recv().await {
                if view
                    .update_in(cx, |app, w, cx| app.receive(id, frame, w, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
    }

    /// Whether this tab can leave its window: application pages, administrator tabs, and
    /// shells that have not reported a session yet cannot be reattached elsewhere.
    fn transferable(&self, id: TabId) -> bool {
        self.live
            .get(&id)
            .is_some_and(|tab| !tab.elevated && tab.session.is_some())
    }

    /// Whether a tab can tear out into a window of its own. A window's only tab already has
    /// a window; moving it would only flicker the same content from one window to another.
    fn tearable(&self, id: TabId) -> bool {
        self.strip.order().len() > 1 && self.transferable(id)
    }

    fn tab_transfer(&self, id: TabId) -> Option<TabSeed> {
        let tab = self.live.get(&id)?;
        if tab.elevated {
            return None;
        }
        Some(TabSeed {
            id,
            name: tab.name.clone(),
            launch: tab.launch.clone(),
            tint: tab.tint,
            pinned: tab.pinned,
            loading: tab.loading,
            activity: tab.activity,
            frame: tab.frame.clone(),
            grid: tab.grid,
            session: tab.session.as_ref().map(Session::id),
        })
    }

    /// Adds a transferred tab, attaching its session on this window's connection.
    fn insert_tab(
        &mut self,
        seed: TabSeed,
        index: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let TabSeed {
            id,
            name,
            launch,
            tint,
            pinned,
            loading,
            activity,
            frame,
            grid,
            session,
        } = seed;
        if id == SETTINGS || self.live.contains_key(&id) {
            return false;
        }
        let (session, updates) = match session {
            Some(session_id) => {
                let (session, updates) = self.client.attach(session_id);
                session.resize(grid.0, grid.1);
                (Some(session), Some(updates))
            }
            None => (None, None),
        };
        let updates = updates.map_or_else(
            || Task::ready(()),
            |updates| Self::watch_frames(id, updates, w, cx),
        );
        self.live.insert(
            id,
            LiveTab {
                session,
                loading,
                opened: Instant::now(),
                frame,
                launch,
                elevated: false,
                name,
                group_tint: None,
                tint,
                pinned,
                activity,
                grid,
                history: None,
                line: line::Line::default(),
                _updates: updates,
            },
        );
        self.strip.open(id);
        if let Some(index) = index {
            let mut order = self.strip.order().to_vec();
            order.retain(|&tab| tab != id);
            let at = index.min(order.len());
            order.insert(at, id);
            self.arrange(order);
        }
        self.select(id);
        true
    }

    /// Shows where a tab dragged from another window would land: a split of the shown
    /// panes over the terminal, or a gap in the strip.
    fn drag_over_from_other(
        &mut self,
        id: TabId,
        pinned: bool,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let active = self.strip.active();
        if active != Some(SETTINGS) && ui::drag_over(self, id, active, position) {
            ui::clear_incoming(self);
            cx.notify();
            return;
        }
        ui::clear_drop(self);
        ui::preview_incoming(self, id, pinned, position);
        cx.notify();
    }

    /// Takes a tab dropped from another window, at the strip gap or split it was shown over.
    fn import_tab(
        &mut self,
        seed: TabSeed,
        position: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let id = seed.id;
        if id == SETTINGS || self.live.contains_key(&id) {
            return false;
        }
        let active = self.strip.active();
        let dock = if active != Some(SETTINGS) && ui::drag_over(self, id, active, position) {
            ui::take_dock(self)
        } else {
            ui::clear_drop(self);
            None
        };
        let index = if dock.is_some() {
            ui::clear_incoming(self);
            self.strip.order().len()
        } else {
            ui::preview_incoming(self, id, seed.pinned, position);
            ui::take_incoming(self).unwrap_or(self.strip.order().len())
        };
        if !self.insert_tab(seed, Some(index), w, cx) {
            return false;
        }
        if let Some(dock) = dock {
            self.dock(id, dock);
        }
        self.persist();
        cx.notify();
        true
    }

    /// Removes a tab as it moves to another window, detaching its session without closing it.
    fn take_tab(&mut self, id: TabId) -> Option<LiveTab> {
        if id == SETTINGS {
            return None;
        }
        let live = self.live.remove(&id)?;
        self.end_prompt(id);
        let focused = self.strip.active() == Some(id);
        let siblings: Vec<TabId> = self
            .panes
            .members(id)
            .into_iter()
            .filter(|&member| member != id)
            .collect();
        self.panes.remove(id);
        self.recent.retain(|&tab| tab != id);
        self.strip.remove(id);
        if self.selection.as_ref().is_some_and(|(tab, _)| *tab == id) {
            self.selection = None;
        }
        if self.rename.as_ref().is_some_and(|(tab, _)| *tab == id) {
            self.rename = None;
        }
        if focused {
            let last = self.recent.iter().find(|tab| siblings.contains(tab));
            if let Some(next) = last.or(siblings.first()).copied().or(self.strip.active()) {
                self.select(next);
            }
        }
        Some(live)
    }

    /// Starts a new window holding this window's tab, placed at the pointer.
    fn tear_off(
        &mut self,
        id: TabId,
        position: Point<Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(seed) = self.tab_transfer(id) else {
            return false;
        };
        let Some(source_handle) = window.window_handle().downcast::<Blitz>() else {
            return false;
        };
        let config = self.config.clone();
        let shells = self.shells.clone();
        let open_bin = self.open_bin.clone();
        let workspace = self.workspace.clone();
        let bounds = {
            let app: &mut gpui::App = std::borrow::BorrowMut::borrow_mut(cx);
            torn_window_bounds(app, window, position)
        };
        let app_ctx: &mut gpui::App = std::borrow::BorrowMut::borrow_mut(cx);
        let mut options = ui::options(app_ctx);
        options.window_bounds = Some(WindowBounds::Windowed(bounds));
        let task = app_ctx.open_window(options, move |w, cx| {
            w.set_window_title("Blitz");
            let language = i18n::Language::resolve(&shells, &config.settings.ui.language);
            let (client, _ready) = session_client(&language);
            let fonts = fonts::Fonts::new(shells.fonts.clone(), &config.settings, cx);
            let app = cx.new(|cx| {
                Blitz::seeded(
                    (config, shells, fonts, open_bin),
                    client,
                    workspace,
                    seed,
                    w,
                    cx,
                )
            });
            w.focus(&app.read(cx).focus.clone(), cx);
            app
        });
        cx.spawn(async move |_, cx| match task.await {
            Ok(new_window) => {
                // The new window owns the session now; detach this window's old view before
                // writing either layout, so the tab appears in exactly one of them.
                let _ = source_handle.update(cx, |app, window, cx| {
                    let _ = app.take_tab(id);
                    app.persist();
                    cx.notify();
                    if app.strip.order().is_empty() {
                        window.remove_window();
                    }
                });
                let _ = new_window.update(cx, |app, _, cx| {
                    app.persist();
                    cx.notify();
                });
            }
            Err(err) => {
                eprintln!("blitz: could not open a window for the tab: {err}");
                let _ = source_handle.update(cx, |_, _, cx| cx.notify());
            }
        })
        .detach();
        true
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

    /// Whether a plugin's custom tab should appear in the new-tab popover.
    pub(crate) fn plugin_tab_available(&self, tab: &PluginTab) -> bool {
        self.config.prefs.plugin_enabled(&tab.plugin_id)
            && self.config.prefs.permission_granted(
                &tab.plugin_id,
                Permission::CustomTabs.key(),
                tab.bundled,
            )
    }

    /// Permissions currently granted to a plugin.
    pub(crate) fn granted_permissions(
        &self,
        plugin_id: &str,
        declared: &[Permission],
        bundled: bool,
    ) -> Vec<Permission> {
        if !self.config.prefs.plugin_enabled(plugin_id) {
            return Vec::new();
        }
        declared
            .iter()
            .copied()
            .filter(|perm| {
                self.config
                    .prefs
                    .permission_granted(plugin_id, perm.key(), bundled)
            })
            .collect()
    }

    /// Opens a custom non-terminal tab contributed by an enabled WebAssembly plugin.
    pub(crate) fn open_plugin_tab(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(spec) = self.shells.tabs.get(index) else {
            return;
        };
        if !self.plugin_tab_available(spec) {
            return;
        }
        let id = self.open_plugin_spec(spec.clone(), w, cx);
        self.strip.open(id);
        self.select(id);
    }

    /// Creates a plugin tab runtime without placing it in the strip, so restore can order it.
    fn open_plugin_spec(
        &mut self,
        spec: PluginTab,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        let granted = self.granted_permissions(&spec.plugin_id, &spec.permissions, spec.bundled);
        let id = next_tab_id();
        let tab_id = spec.id.clone();
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |d| d.as_nanos() as i64);
        let data_dir = wasm::plugin_data_dir(&spec.plugin_id).unwrap_or_else(|| {
            std::env::temp_dir()
                .join("blitz-plugin-data")
                .join(&spec.plugin_id)
        });
        let (host, error) = match wasm::WasmTabHost::new(
            &spec.wasm,
            60,
            24,
            seed,
            &granted,
            &spec.plugin_id,
            &data_dir,
        ) {
            Ok(host) => (Some(host), None),
            Err(wasm::WasmError::PermissionDenied(_)) => (None, None),
            Err(err) => (None, Some(err.to_string())),
        };
        let icon = spec
            .icon
            .as_ref()
            .and_then(|ic| (ic.format == blitz_plugins::IconFormat::Svg).then(|| ic.bytes.clone()));
        let ticker = spec.tick_ms.map(|ms| {
            let interval = Duration::from_millis(u64::from(ms));
            cx.spawn_in(w, async move |view, cx| {
                loop {
                    cx.background_executor().timer(interval).await;
                    let keep = view.update_in(cx, |app, _w, cx| {
                        let active = app.strip.active() == Some(id);
                        let changed = match app.plugin_tabs.get_mut(&id) {
                            Some(tab) => active && tab.tick(ms),
                            None => return false,
                        };
                        if active {
                            app.flush_plugin_actions(id, cx);
                        }
                        if changed {
                            cx.notify();
                        }
                        true
                    });
                    if !matches!(keep, Ok(true)) {
                        break;
                    }
                }
            })
        });
        self.plugin_tabs.insert(
            id,
            PluginTabRuntime {
                plugin_id: spec.plugin_id,
                tab_id,
                bundled: spec.bundled,
                declared_permissions: spec.permissions,
                title: spec.name,
                icon,
                host,
                error,
                area: None,
                grid: (60, 24),
                picking: false,
                _ticker: ticker,
            },
        );
        id
    }

    /// Delivers a key to a focused plugin tab and performs any clipboard or dialog requests.
    pub(crate) fn plugin_key(
        &mut self,
        id: TabId,
        key: wasm::PluginKey,
        cx: &mut Context<Self>,
    ) -> bool {
        let handled = self
            .plugin_tabs
            .get_mut(&id)
            .is_some_and(|tab| tab.key(key));
        if handled {
            self.flush_plugin_actions(id, cx);
            cx.notify();
        }
        handled
    }

    /// Delivers typed text to a focused plugin tab.
    pub(crate) fn plugin_text(&mut self, id: TabId, text: &str, cx: &mut Context<Self>) -> bool {
        let handled = self
            .plugin_tabs
            .get_mut(&id)
            .is_some_and(|tab| tab.text(text));
        if handled {
            self.flush_plugin_actions(id, cx);
            cx.notify();
        }
        handled
    }

    /// Delivers typed text to a focused plugin tab, falling back to `PluginKey` for plugins
    /// that only implement `blitz_key`.
    pub(crate) fn deliver_plugin_text(&mut self, id: TabId, text: &str, cx: &mut Context<Self>) {
        if self.plugin_text(id, text, cx) {
            return;
        }
        let key = if text == " " {
            Some(wasm::PluginKey::Space)
        } else if text.len() == 1 && text.is_ascii() {
            Some(wasm::PluginKey::Ascii(
                text.as_bytes()[0].to_ascii_lowercase(),
            ))
        } else {
            None
        };
        if let Some(key) = key {
            self.plugin_key(id, key, cx);
        }
    }

    /// Delivers pasted clipboard text to a focused plugin tab.
    pub(crate) fn plugin_paste(&mut self, id: TabId, text: &str, cx: &mut Context<Self>) -> bool {
        let handled = self
            .plugin_tabs
            .get_mut(&id)
            .is_some_and(|tab| tab.paste(text));
        if handled {
            self.flush_plugin_actions(id, cx);
            cx.notify();
        }
        handled
    }

    /// Delivers a pointer click or wheel event to a plugin tab.
    pub(crate) fn plugin_pointer(
        &mut self,
        id: TabId,
        kind: i32,
        position: Point<Pixels>,
        button: i32,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.plugin_tabs.get_mut(&id) else {
            return;
        };
        let Some(area) = tab.area else {
            return;
        };
        let (cols, rows) = tab.grid;
        if cols == 0 || rows == 0 {
            return;
        }
        let cell = f32::from(area.size.width) / cols as f32;
        let line = f32::from(area.size.height) / rows as f32;
        if cell <= 0. || line <= 0. {
            return;
        }
        let x = ((f32::from(position.x) - f32::from(area.origin.x)) / cell).floor() as i32;
        let y = ((f32::from(position.y) - f32::from(area.origin.y)) / line).floor() as i32;
        let handled = tab.mouse(kind, x, y, button);
        if handled {
            self.flush_plugin_actions(id, cx);
            cx.notify();
        }
    }

    /// Performs host requests queued by a plugin callback.
    pub(crate) fn flush_plugin_actions(&mut self, id: TabId, cx: &mut Context<Self>) {
        let actions = self
            .plugin_tabs
            .get_mut(&id)
            .and_then(|tab| tab.host.as_mut())
            .map(|host| host.take_actions())
            .unwrap_or_default();
        for action in actions {
            match action {
                wasm::PluginAction::CopyText(text) => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                }
                wasm::PluginAction::PickFile { .. } => self.pick_plugin_file(id, cx),
            }
        }
    }

    /// Shows the native file dialog and hands the chosen file to the plugin.
    fn pick_plugin_file(&mut self, id: TabId, cx: &mut Context<Self>) {
        let Some(tab) = self.plugin_tabs.get_mut(&id) else {
            return;
        };
        if tab.picking || tab.host.is_none() {
            return;
        }
        tab.picking = true;
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open a file".into()),
        });
        cx.spawn(async move |view, cx| {
            let picked = match receiver.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let Some(path) = picked else {
                let _ = view.update(cx, |app, cx| {
                    if let Some(tab) = app.plugin_tabs.get_mut(&id) {
                        tab.picking = false;
                    }
                    cx.notify();
                });
                return;
            };
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("file")
                .to_owned();
            let read = cx
                .background_spawn(async move {
                    const MAX_PICKED_BYTES: u64 = 8 * 1024 * 1024;
                    let meta = std::fs::metadata(&path).map_err(|err| err.to_string())?;
                    if meta.len() > MAX_PICKED_BYTES {
                        return Err("the file is larger than 8 MiB".to_owned());
                    }
                    std::fs::read(&path).map_err(|err| err.to_string())
                })
                .await;
            let _ = view.update(cx, |app, cx| {
                if let Some(tab) = app.plugin_tabs.get_mut(&id) {
                    tab.picking = false;
                    if let Some(host) = &mut tab.host {
                        // Deliver empty bytes on read/size failure so the plugin can show a
                        // recoverable error in its own UI instead of replacing the whole tab.
                        let bytes = read.unwrap_or_default();
                        if let Err(err) = host.open_file(&name, &bytes) {
                            tab.error = Some(err.to_string());
                        }
                    }
                }
                app.flush_plugin_actions(id, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Synchronizes live WASM plugin tabs after enable/disable or permission toggles.
    pub(crate) fn sync_plugin_permissions(&mut self) {
        let updates: Vec<(TabId, Vec<Permission>)> = self
            .plugin_tabs
            .iter()
            .map(|(&id, tab)| {
                let granted = self.granted_permissions(
                    &tab.plugin_id,
                    &tab.declared_permissions,
                    tab.bundled,
                );
                (id, granted)
            })
            .collect();
        for (id, granted) in updates {
            if let Some(tab) = self.plugin_tabs.get_mut(&id) {
                tab.sync_permissions(&granted);
            }
        }
    }

    /// Reloads bundled and disk-installed plugins and updates logos/language/permissions.
    pub(crate) fn reload_plugins(&mut self, cx: &mut Context<Self>) {
        let catalog = Catalog::load_all(|id| self.config.prefs.plugin_enabled(id));
        self.ui.plugin_switches.clear();
        self.search_programs.clear();
        self.logos = catalog
            .shells
            .iter()
            .map(|shell| shell.icon.map(menu::logo))
            .collect();
        self.shell = self
            .config
            .prefs
            .shell
            .as_deref()
            .and_then(|id| catalog.shells.iter().position(|shell| shell.id == id));
        self.shells = catalog;
        self.refresh_language();
        self.sync_plugin_permissions();
        cx.notify();
    }

    fn new_terminal_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let id = self.open(None, self.launch(), self.grid, w, cx);
        self.select(id);
    }

    fn close_tabs(&mut self, ids: impl IntoIterator<Item = TabId>, w: &mut Window) {
        let before = self.live.len();
        for id in ids {
            self.close(id, w);
        }
        if self.live.len() < before {
            self.tab_sound();
        }
    }

    fn close(&mut self, id: TabId, w: &mut Window) {
        if id == SETTINGS || self.plugin_tabs.remove(&id).is_some() {
            let focused = self.strip.active() == Some(id);
            if !self.strip.remove(id) {
                return;
            }
            if id == SETTINGS {
                self.settings.setup = None;
                self.settings.clear_search();
            }
            if focused {
                if let Some(next) = self.recent.first().copied().or(self.strip.active()) {
                    self.select(next);
                } else {
                    w.remove_window();
                }
            }
            return;
        }
        let Some(LiveTab {
            session,
            name,
            launch,
            ..
        }) = self.live.remove(&id)
        else {
            return;
        };
        self.end_prompt(id);
        if let Some(session) = session {
            session.close();
        }
        self.closed.push((name, launch));
        if self.closed.len() > REOPEN_LIMIT {
            self.closed.remove(0);
        }
        let focused = self.strip.active() == Some(id);
        let siblings: Vec<TabId> = self
            .panes
            .members(id)
            .into_iter()
            .filter(|&member| member != id)
            .collect();
        self.panes.remove(id);
        self.recent.retain(|&tab| tab != id);
        self.strip.remove(id);
        if self.selection.as_ref().is_some_and(|(tab, _)| *tab == id) {
            self.selection = None;
        }
        if self.rename.as_ref().is_some_and(|(tab, _)| *tab == id) {
            self.rename = None;
        }
        // Closing a pane keeps focus in its split, on the pane used last.
        let next = focused
            .then(|| {
                let last = self.recent.iter().find(|tab| siblings.contains(tab));
                last.or(siblings.first()).copied()
            })
            .flatten();
        if let Some(id) = next.or(self.strip.active()) {
            self.select(id)
        } else {
            self.persist();
            self.client.flush(FLUSH_TIMEOUT);
            w.remove_window()
        }
    }

    /// Focuses a tab, showing its split. Every pane that comes into view counts as seen.
    fn select(&mut self, id: TabId) {
        if id == SETTINGS || self.plugin_tabs.contains_key(&id) {
            self.strip.open(id);
            return;
        }
        if !self.live.contains_key(&id) {
            return;
        }
        self.strip.open(id);
        self.panes.focus(id);
        self.recent.retain(|&tab| tab != id);
        self.recent.insert(0, id);
        for member in self.visible() {
            if let Some(tab) = self.live.get_mut(&member) {
                tab.activity = false;
            }
        }
    }

    /// Opens a copy of a tab right after it, with the same shell and manual name.
    fn duplicate(&mut self, id: TabId, w: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.live.get(&id) else {
            return;
        };
        let (name, launch) = (source.name.clone(), source.launch.clone());
        let copy = self.open(name, launch, self.grid, w, cx);
        self.place_after(copy, id);
        self.select(copy);
    }

    fn pinned_count(&self) -> usize {
        self.live.values().filter(|tab| tab.pinned).count()
    }

    /// Puts tabs in `order`, keeping each split's tabs together and pinned tabs first.
    fn arrange(&mut self, order: Vec<TabId>) {
        let (mut pinned, rest): (Vec<TabId>, Vec<TabId>) = self
            .panes
            .arrange(&order)
            .into_iter()
            .partition(|id| self.live.get(id).is_some_and(|tab| tab.pinned));
        pinned.extend(rest);
        self.strip.rearrange(pinned);
    }

    /// Moves `id` right after `anchor` in the strip.
    fn place_after(&mut self, id: TabId, anchor: TabId) {
        let mut order: Vec<TabId> = self
            .strip
            .order()
            .iter()
            .copied()
            .filter(|&tab| tab != id)
            .collect();
        let at = order
            .iter()
            .position(|&tab| tab == anchor)
            .map_or(order.len(), |i| i + 1);
        order.insert(at, id);
        self.arrange(order);
    }

    /// Moves a tab to an index in the strip. Order within a split means nothing on screen,
    /// so moving a pane's tab takes it out of its split, where it was put.
    fn move_tab(&mut self, id: TabId, index: usize) {
        let mut order = self.strip.order().to_vec();
        let Some(from) = order.iter().position(|&tab| tab == id) else {
            return;
        };
        order.remove(from);
        self.panes.remove(id);
        order.insert(index.min(order.len()), id);
        self.arrange(order);
    }

    /// Moves the tabs of `id`'s split one place along the strip, past their neighbor.
    fn move_split(&mut self, id: TabId, back: bool) {
        let members = self.panes.members(id);
        let mut order = self.strip.order().to_vec();
        let run: Vec<usize> = (0..order.len())
            .filter(|&i| members.contains(&order[i]))
            .collect();
        let (Some(&first), Some(&last)) = (run.first(), run.last()) else {
            return;
        };
        if back && first > 0 {
            let neighbor = order.remove(first - 1);
            order.insert(last, neighbor);
        } else if !back && last + 1 < order.len() {
            let neighbor = order.remove(last + 1);
            order.insert(first, neighbor);
        }
        self.arrange(order);
    }

    /// Splits the focused pane with a new one running the same shell.
    fn split(&mut self, side: Option<Side>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(target) = self.strip.active() else {
            return;
        };
        let Some(tab) = self.live.get(&target) else {
            return;
        };
        let (launch, (cols, rows), pinned) = (tab.launch.clone(), tab.grid, tab.pinned);
        let side = side.unwrap_or_else(|| {
            ui::pane_size(self, target).map_or(Side::Right, |(w, h)| Side::auto(w, h))
        });
        // Roughly half; the first paint sets the exact size.
        let grid = match side.dir() {
            blitz_core::panes::Dir::Row => ((cols / 2).max(1), rows),
            blitz_core::panes::Dir::Column => (cols, (rows / 2).max(1)),
        };
        let group_tint = if self.panes.grouped(target) {
            self.live[&target].group_tint
        } else {
            None
        };
        let id = self.open(None, launch, grid, w, cx);
        if let Some(tab) = self.live.get_mut(&id) {
            tab.pinned = pinned;
        }
        self.panes.split(target, id, side);
        self.assign_group_tint(target, group_tint);
        self.place_after(id, target);
        self.select(id);
    }

    /// Shows a tab in the visible split, where it was dropped.
    fn dock(&mut self, id: TabId, dock: Dock) {
        if id == SETTINGS
            || self.plugin_tabs.contains_key(&id)
            || matches!(dock, Dock::Pane(SETTINGS, _) | Dock::Edge(SETTINGS, _))
            || matches!(dock, Dock::Pane(t, _) | Dock::Edge(t, _) if self.plugin_tabs.contains_key(&t))
        {
            return;
        }
        let target = match dock {
            Dock::Pane(id, _) | Dock::Edge(id, _) => id,
        };
        let group_tint = if self.panes.grouped(target) {
            self.live.get(&target).and_then(|tab| tab.group_tint)
        } else {
            None
        };
        let (anchor, done) = match dock {
            Dock::Pane(target, side) => (target, self.panes.split(target, id, side)),
            Dock::Edge(member, side) => (member, self.panes.split_edge(member, id, side)),
        };
        let Some(pinned) = self.live.get(&anchor).map(|tab| tab.pinned) else {
            return;
        };
        if !done {
            return;
        }
        if let Some(tab) = self.live.get_mut(&id) {
            tab.pinned = pinned;
        }
        self.assign_group_tint(anchor, group_tint);
        self.place_after(id, anchor);
        self.select(id);
    }

    fn assign_group_tint(&mut self, anchor: TabId, tint: Option<u8>) {
        for member in self.panes.members(anchor) {
            if let Some(tab) = self.live.get_mut(&member) {
                tab.group_tint = tint;
            }
        }
    }

    /// Takes a pane out of its split into a tab right after the split's tabs.
    fn unsplit(&mut self, id: TabId) {
        let members = self.panes.members(id);
        if !self.panes.remove(id) {
            return;
        }
        let last = self
            .strip
            .order()
            .iter()
            .rev()
            .find(|tab| **tab != id && members.contains(tab))
            .copied();
        if let Some(last) = last {
            self.place_after(id, last);
        }
        self.select(id);
    }

    fn finish_rename(&mut self) {
        if let Some((id, edit)) = self.rename.take()
            && let Some(tab) = self.live.get_mut(&id)
        {
            let title = edit.text.trim();
            tab.name = (!title.is_empty()).then(|| title.to_owned());
        }
    }

    fn dispatch(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        if self.gated()
            && !matches!(
                action,
                Action::Hover(_)
                    | Action::Choose(_)
                    | Action::Cancel
                    | Action::Commit
                    | Action::Exited(_)
                    | Action::Resize(..)
            )
        {
            return;
        }
        // A divider drag saves once its panes take their new size, not on every move.
        let quiet = matches!(
            action,
            Action::Divider(..) | Action::Hover(_) | Action::Caret(..) | Action::ExtendText(_)
        );
        match action {
            Action::Resize(id, cols, rows, cell) => {
                let alone = self.visible() == [id];
                if let Some(tab) = self.live.get_mut(&id) {
                    let session = tab.session.as_ref().map(blitz_ipc::Session::id);
                    let regrid = tab.grid != (cols, rows);
                    // A managed shell still installing starts at this size.
                    let applied = tab
                        .session
                        .as_ref()
                        .is_none_or(|session| session.resize_with_cell(cols, rows, cell));
                    if applied {
                        self.ui.cell_sizes.insert(id, (session, cell));
                        tab.grid = (cols, rows);
                        if regrid && self.selection.as_ref().is_some_and(|(tab, _)| *tab == id) {
                            self.selection = None;
                        }
                    }
                }
                // New tabs start at the size of a pane that has the window to itself.
                if alone {
                    self.grid = (cols, rows);
                }
                self.persist();
                return;
            }
            Action::Scroll(id, lines, at) => {
                if self.menu.is_none()
                    && let Some(session) = self.live.get(&id).and_then(|tab| tab.session.as_ref())
                {
                    session.scroll(lines, at);
                    // Without a history to count rows in, the text moves from under it.
                    if self.live[&id].frame.view.is_none()
                        && self.selection.as_ref().is_some_and(|(tab, _)| *tab == id)
                    {
                        self.selection = None;
                    }
                }
                return;
            }
            Action::Divider(path, at) => {
                if let Some(id) = self.shown() {
                    let area = ui::area(self);
                    self.panes.drag(id, &path, at, area, ui::GAP, ui::MIN_PANE);
                }
            }
            Action::CommandBar(mode) => {
                self.ai.dismiss();
                self.finish_rename();
                self.composition.clear();
                self.open_bar(mode, None, w, cx);
            }
            Action::BarSearch(provider) => {
                self.ai.dismiss();
                self.finish_rename();
                self.composition.clear();
                self.open_bar(menu::BarMode::PluginSearch, Some(provider), w, cx);
            }
            Action::Hover(i) => {
                if let Some(menu) = &mut self.menu {
                    menu.hover(i);
                }
            }
            Action::Caret(offset, extend) => {
                if let Some(edit) = self.editor_mut() {
                    edit.move_to(offset, extend);
                }
            }
            Action::Cancel => {
                self.menu = None;
                self.rename = None;
            }
            Action::Choose(index) => {
                if let Some(menu) = &self.menu
                    && let Some(command) = menu.command(index)
                {
                    // Choosing a shell keeps the popover open, as in Element and Affect UI.
                    if !menu.items[index].keep_open {
                        self.menu = None;
                    }
                    self.execute(command, w, cx);
                }
            }
            Action::ExtendText(cell) => {
                let frame = self.frame();
                if let Some((_, selection)) = &mut self.selection {
                    selection.extend(&frame, cell);
                }
            }
            Action::FinishText => {
                if self.selection().is_some_and(|s| s.range().is_none()) {
                    self.selection = None;
                }
            }
            action => {
                // A background shell may end while a question is open.
                if !matches!(action, Action::Exited(_)) {
                    self.ai.dismiss();
                }
                self.menu = None;
                self.finish_rename();
                self.composition.clear();
                match action {
                    Action::SearchTabs | Action::SearchOutput => {
                        self.commit_setting(cx);
                        self.settings.focus = settings::Target::Idle;
                        self.focus_search(matches!(action, Action::SearchOutput));
                        w.notify_text_input_changed(&self.focus);
                    }
                    Action::ClearTabSearch => {
                        self.close_search();
                        w.notify_text_input_changed(&self.focus);
                    }
                    Action::ToggleGroupTabs(id) => {
                        if self.group_collapsed(id) {
                            self.collapsed.retain(|group| !group.contains(&id));
                        } else if self.panes.grouped(id) {
                            self.collapsed.push(self.panes.members(id));
                        }
                    }
                    Action::Ask(question) => self.open_ask(question, w, cx),
                    Action::New => self.new_terminal_tab(w, cx),
                    Action::NewAdmin => self.admin(w, cx),
                    Action::AppMenu => {
                        let anchor = ui::app_menu_anchor(self);
                        self.menu = Some(self.app_menu(anchor, cx));
                    }
                    Action::NewTabMenu(keyboard) => {
                        let anchor = ui::new_tab_anchor(self);
                        self.menu = Some(self.new_tab_menu(anchor, keyboard));
                    }
                    Action::SettingsMenu(position) => {
                        self.menu = Some(self.settings_menu(position));
                    }
                    Action::UpdateMenu(position) => {
                        self.menu = self.update_menu(position, cx);
                    }
                    Action::Select(id) => self.select(id),
                    Action::Close(id) => self.request_close(vec![id], false, w, cx),
                    Action::Exited(id) => self.close(id, w),
                    Action::Move(id, index) => self.move_tab(id, index),
                    Action::Rename(id)
                        if self.live.contains_key(&id)
                            && (self.tab_search.query().is_none()
                                || self.tabs().iter().any(|tab| tab.id == id)) =>
                    {
                        self.select(id);
                        self.rename = Some((id, TextEdit::new(self.title(id))));
                    }
                    Action::Menu(id, position) if self.strip.order().contains(&id) => {
                        self.menu = Some(self.tab_menu(id, position));
                    }
                    Action::TerminalMenu(id, position) => {
                        self.select(id);
                        self.menu = Some(self.terminal_menu(position, cx))
                    }
                    Action::SelectText(id, cell, unit, extend) => {
                        self.select(id);
                        let frame = self.frame();
                        match &mut self.selection {
                            Some((tab, selection)) if extend && *tab == id => {
                                selection.extend(&frame, cell)
                            }
                            _ => self.selection = Some((id, Selection::new(&frame, cell, unit))),
                        }
                    }
                    Action::Split(side) => self.split(side, w, cx),
                    Action::Focus(side) => {
                        if let Some(id) = self.strip.active() {
                            let area = ui::area(self);
                            let next = self.panes.neighbour(id, side, area, ui::GAP, &self.recent);
                            if let Some(next) = next {
                                self.select(next);
                            }
                        }
                    }
                    Action::Nudge(side) => {
                        if let Some(id) = self.strip.active() {
                            let (area, step) = (ui::area(self), ui::nudge_step(self, side));
                            self.panes
                                .nudge(id, side, step, area, ui::GAP, ui::MIN_PANE);
                        }
                    }
                    Action::Zoom => {
                        if let Some(id) = self.strip.active() {
                            self.panes.toggle_zoom(id);
                        }
                    }
                    Action::Dock(id, dock) => self.dock(id, dock),
                    Action::Unsplit(id) => self.unsplit(id),
                    Action::Balance(path) => {
                        if let Some(id) = self.shown() {
                            self.panes.balance(id, &path);
                        }
                    }
                    _ => {}
                }
            }
        }
        if !quiet {
            self.persist();
        }
        cx.notify();
    }
}

/// Bounds for a window torn out of `window` at `position`: the source size, moved so the
/// pointer sits near the first tab, kept inside the visible part of its display.
fn torn_window_bounds(
    cx: &mut gpui::App,
    window: &Window,
    position: Point<Pixels>,
) -> Bounds<Pixels> {
    let source = window.bounds();
    let pointer = point(source.origin.x + position.x, source.origin.y + position.y);
    let viewport = window.viewport_size();
    let mut width = f32::from(viewport.width).max(360.);
    let mut height = f32::from(viewport.height).max(200.);
    let mut x = f32::from(pointer.x) - 60.;
    let mut y = f32::from(pointer.y) - 16.;
    let display = cx
        .displays()
        .into_iter()
        .find(|display| display.bounds().contains(&pointer))
        .or_else(|| cx.primary_display());
    if let Some(display) = display {
        let visible = display.visible_bounds();
        let left = f32::from(visible.origin.x);
        let top = f32::from(visible.origin.y);
        let right = left + f32::from(visible.size.width);
        let bottom = top + f32::from(visible.size.height);
        width = width.min((right - left).max(360.));
        height = height.min((bottom - top).max(200.));
        x = x.max(left).min((right - width).max(left));
        y = y.max(top).min((bottom - height).max(top));
    }
    Bounds::new(
        point(gpui::px(x), gpui::px(y)),
        size(gpui::px(width), gpui::px(height)),
    )
}

/// The value a session sends, or None once it ends or the deadline passes. The client thread
/// fills the channel, so waiting here does not stall it.
fn wait<T>(receiver: async_channel::Receiver<T>, deadline: Instant) -> Option<T> {
    loop {
        match receiver.try_recv() {
            Ok(value) => return Some(value),
            Err(async_channel::TryRecvError::Closed) => return None,
            Err(async_channel::TryRecvError::Empty) if Instant::now() >= deadline => return None,
            Err(async_channel::TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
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

/// How long to wait for an elevated server that should already be running before prompting.
const ELEVATION_PROBE: Duration = Duration::from_millis(300);

/// How long the elevated server may take to answer once the user consented.
const ELEVATION_TIMEOUT: Duration = Duration::from_secs(5);

/// A connection to the elevated session server: an existing one for this frontend, or a new
/// one started through the consent prompt. Blocks while the prompt is open, so call it off
/// the UI thread.
async fn elevation_client() -> Result<Client, blitz_ipc::ElevateError> {
    let failed = blitz_ipc::ElevateError::Failed;
    let nonce = elevation_nonce();
    let endpoint = blitz_ipc::Endpoint::locate()
        .and_then(|endpoint| endpoint.elevated())
        .map(|endpoint| endpoint.with_pipe_nonce(nonce))
        .map_err(|err| failed(err.to_string()))?;
    // Another window of this frontend may have started the server already.
    if let Ok((client, _)) = reach(endpoint.clone(), ELEVATION_PROBE).await {
        return Ok(client);
    }
    let server = std::env::current_exe()
        .map(|exe| exe.with_file_name(format!("blitz-server{}", std::env::consts::EXE_SUFFIX)))
        .map_err(|err| failed(err.to_string()))?;
    blitz_ipc::elevate::start_server(&server, endpoint.dir(), std::process::id(), nonce)?;
    reach(endpoint, ELEVATION_TIMEOUT)
        .await
        .map(|(client, _)| client)
        .map_err(|reason| failed(format!("the elevated server did not answer: {reason}")))
}

/// A random value kept for the lifetime of this frontend, so the elevated pipe's name is
/// not predictable before the consent prompt.
fn elevation_nonce() -> &'static str {
    static NONCE: OnceLock<String> = OnceLock::new();
    NONCE.get_or_init(|| {
        let mut bytes = [0u8; 16];
        if getrandom::fill(&mut bytes).is_err() {
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos() as u64)
                ^ (u64::from(std::process::id()) << 32);
            bytes[..8].copy_from_slice(&seed.to_le_bytes());
            bytes[8..].copy_from_slice(&seed.rotate_left(32).to_le_bytes());
        }
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    })
}

/// Connects to a server that should already be running, never starting one.
async fn reach(
    endpoint: blitz_ipc::Endpoint,
    timeout: Duration,
) -> Result<(Client, Vec<SessionInfo>), String> {
    let (client, ready) = Client::start(blitz_ipc::Options {
        endpoint,
        server: None,
        timeout,
    });
    match ready.recv().await {
        Ok(Ok(sessions)) => Ok((client, sessions)),
        Ok(Err(reason)) => Err(reason),
        Err(_) => Err("the client stopped".into()),
    }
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
