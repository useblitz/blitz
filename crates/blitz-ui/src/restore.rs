//! Keeping a window's tabs across restarts: restoring, saving and closing them.

use crate::{
    Blitz, FrameSource, fonts, i18n, session_client,
    settings::SETTINGS,
    ui,
    workspace::{self, Layout, SavedTab},
};
use blitz_core::{Panes, TabId, TabStrip};
use blitz_ipc::{History, Ready, Session, SessionInfo};
use gpui::{AppContext, Context, Window};
use std::time::{Duration, Instant};

/// How long closing the window waits for the session server to hear that its sessions end.
pub(crate) const FLUSH_TIMEOUT: Duration = Duration::from_millis(500);

/// How long closing the window waits for the server to capture every tab's history.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(3);

/// One saved window waiting for its Blitz window to open.
pub(crate) struct RestoredWindow {
    pub(crate) key: u64,
    pub(crate) layout: Layout,
    pub(crate) history: Vec<Option<String>>,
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

impl Blitz {
    /// Once the session server answers, brings back the saved layout: shells a crashed
    /// frontend left running are shown again, and the others start anew above the history
    /// saved when the window closed. Running sessions the layout does not know get tabs of
    /// their own, and an empty window gets a new tab.
    pub(crate) fn restore(&mut self, ready: Ready, w: &mut Window, cx: &mut Context<Self>) {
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
    pub(crate) fn restore_one(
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
    pub(crate) fn open_restored(&mut self, saved: RestoredWindow, cx: &mut Context<Self>) {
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
    pub(crate) fn rebuild(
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
    pub(crate) fn saved_order(&self) -> Vec<TabId> {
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
    pub(crate) fn layout(&self) -> Layout {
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
    pub(crate) fn persist(&mut self) {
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
    pub(crate) fn end_sessions(&mut self) {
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

    pub(crate) fn save_on_close(&mut self) {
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
}
