//! What keys, menus and pointers ask of a window: opening, closing and arranging its tabs.

use crate::{
    Blitz, LiveTab,
    input::TextEdit,
    menu,
    restore::FLUSH_TIMEOUT,
    selection::{Selection, Unit},
    settings::{self, SETTINGS},
    ui,
};
use blitz_core::{
    Cell, TabId,
    panes::{Path, Side},
};
use gpui::{Context, Pixels, Point, Window};

/// Where a tab dragged over the terminal lands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Dock {
    /// On one side of a pane, taking half of it.
    Pane(TabId, Side),
    /// Along a whole edge of the shown split, which has this member.
    Edge(TabId, Side),
}

pub(crate) enum Action {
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

/// How many closed tabs can be reopened.
const REOPEN_LIMIT: usize = 16;

impl Blitz {
    pub(crate) fn dispatch(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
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

    pub(crate) fn new_terminal_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let id = self.open(None, self.launch(), self.grid, w, cx);
        self.select(id);
    }

    pub(crate) fn close_tabs(&mut self, ids: impl IntoIterator<Item = TabId>, w: &mut Window) {
        let before = self.live.len();
        for id in ids {
            self.close(id, w);
        }
        if self.live.len() < before {
            self.tab_sound();
        }
    }

    pub(crate) fn close(&mut self, id: TabId, w: &mut Window) {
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
    pub(crate) fn select(&mut self, id: TabId) {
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
    pub(crate) fn duplicate(&mut self, id: TabId, w: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.live.get(&id) else {
            return;
        };
        let (name, launch) = (source.name.clone(), source.launch.clone());
        let copy = self.open(name, launch, self.grid, w, cx);
        self.place_after(copy, id);
        self.select(copy);
    }

    pub(crate) fn pinned_count(&self) -> usize {
        self.live.values().filter(|tab| tab.pinned).count()
    }

    /// Puts tabs in `order`, keeping each split's tabs together and pinned tabs first.
    pub(crate) fn arrange(&mut self, order: Vec<TabId>) {
        let (mut pinned, rest): (Vec<TabId>, Vec<TabId>) = self
            .panes
            .arrange(&order)
            .into_iter()
            .partition(|id| self.live.get(id).is_some_and(|tab| tab.pinned));
        pinned.extend(rest);
        self.strip.rearrange(pinned);
    }

    /// Moves `id` right after `anchor` in the strip.
    pub(crate) fn place_after(&mut self, id: TabId, anchor: TabId) {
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
    pub(crate) fn move_tab(&mut self, id: TabId, index: usize) {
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
    pub(crate) fn move_split(&mut self, id: TabId, back: bool) {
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
    pub(crate) fn split(&mut self, side: Option<Side>, w: &mut Window, cx: &mut Context<Self>) {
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
    pub(crate) fn dock(&mut self, id: TabId, dock: Dock) {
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

    pub(crate) fn assign_group_tint(&mut self, anchor: TabId, tint: Option<u8>) {
        for member in self.panes.members(anchor) {
            if let Some(tab) = self.live.get_mut(&member) {
                tab.group_tint = tint;
            }
        }
    }

    /// Takes a pane out of its split into a tab right after the split's tabs.
    pub(crate) fn unsplit(&mut self, id: TabId) {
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

    pub(crate) fn finish_rename(&mut self) {
        if let Some((id, edit)) = self.rename.take()
            && let Some(tab) = self.live.get_mut(&id)
        {
            let title = edit.text.trim();
            tab.name = (!title.is_empty()).then(|| title.to_owned());
        }
    }
}
