//! Moving a tab between windows, or out into a window of its own.

use crate::{Blitz, LiveTab, fonts, i18n, line, session_client, settings::SETTINGS, ui};
use blitz_core::{Frame, Launch, SessionId, TabId};
use blitz_ipc::Session;
use gpui::{AppContext, Bounds, Context, Pixels, Point, Task, Window, WindowBounds, point, size};
use std::{sync::Arc, time::Instant};

/// The state a tab carries between windows, or into a new one.
pub(crate) struct TabSeed {
    pub(crate) id: TabId,
    pub(crate) name: Option<String>,
    pub(crate) launch: Launch,
    pub(crate) tint: Option<u8>,
    pub(crate) pinned: bool,
    pub(crate) loading: bool,
    pub(crate) activity: bool,
    pub(crate) frame: Arc<Frame>,
    pub(crate) grid: (u16, u16),
    /// The running session to attach to in the destination window.
    pub(crate) session: Option<SessionId>,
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

impl Blitz {
    /// Whether this tab can leave its window: application pages, administrator tabs, and
    /// shells that have not reported a session yet cannot be reattached elsewhere.
    pub(crate) fn transferable(&self, id: TabId) -> bool {
        self.live
            .get(&id)
            .is_some_and(|tab| !tab.elevated && tab.session.is_some())
    }

    /// Whether a tab can tear out into a window of its own. A window's only tab already has
    /// a window; moving it would only flicker the same content from one window to another.
    pub(crate) fn tearable(&self, id: TabId) -> bool {
        self.strip.order().len() > 1 && self.transferable(id)
    }

    pub(crate) fn tab_transfer(&self, id: TabId) -> Option<TabSeed> {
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
    pub(crate) fn insert_tab(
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
    pub(crate) fn drag_over_from_other(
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
    pub(crate) fn import_tab(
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
    pub(crate) fn take_tab(&mut self, id: TabId) -> Option<LiveTab> {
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
    pub(crate) fn tear_off(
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
}
