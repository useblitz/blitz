use super::{Action, Blitz, Command, Context, Pixels, Point, Window};
use crate::{
    TabId, history,
    line::Input,
    settings::{Field, SETTINGS, Target},
};
use blitz_core::{Key, Launch, Mods};
use gpui::{
    App, Bounds, ClipboardItem, ElementInputHandler, Entity, EntityInputHandler, KeyDownEvent,
    UTF16Selection,
};
use std::{ops::Range, path::PathBuf};
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn install_input(
    bounds: Bounds<Pixels>,
    w: &mut Window,
    cx: &mut App,
    view: Entity<Blitz>,
) {
    let focus = view.read(cx).focus.clone();
    w.handle_input(&focus, ElementInputHandler::new(bounds, view), cx);
}

#[derive(Default)]
pub(super) struct Find {
    pub output: bool,
    pub options: [bool; 3],
    saved: [String; 2],
    sent: Option<(crate::TabId, String)>,
}

impl crate::Blitz {
    pub fn close_search(&mut self) {
        if let Some(q) = self.tab_search.query() {
            self.find.saved[usize::from(self.find.output)] = q.to_owned();
        }
        self.tab_search = TabSearch::Closed;
        self.find.output = false;
        self.sync_find(0);
    }
    pub fn focus_search(&mut self, output: bool) {
        if self.find.output != output {
            self.close_search();
        }
        if output && self.find.output {
            self.find.sent = None;
        }
        self.find.output = output;
        let text = self
            .tab_search
            .query()
            .unwrap_or(&self.find.saved[usize::from(output)])
            .to_owned();
        self.tab_search = TabSearch::Editing(TextEdit::new(text));
    }
    pub fn sync_find(&mut self, step: i8) {
        let target = self
            .strip
            .active()
            .filter(|_| self.find.output && self.session().is_some());
        if let Some((id, _)) = &self.find.sent
            && Some(*id) != target
        {
            if let Some(session) = self.live.get(id).and_then(|t| t.session.as_ref()) {
                session.find(String::new(), 0);
            }
            self.find.sent = None;
        }
        let Some(id) = target else { return };
        let q = self.tab_search.query().unwrap_or_default();
        let [case, word, regex] = self.find.options;
        let mut pattern = if regex {
            q.to_owned()
        } else {
            regex::escape(q)
        };
        if !q.is_empty() {
            if word {
                pattern = format!(r"\b(?:{pattern})\b");
            }
            if !case {
                pattern.insert_str(0, "(?i)");
            }
        }
        if step == 0
            && self
                .find
                .sent
                .as_ref()
                .is_some_and(|(_, old)| *old == pattern)
        {
            return;
        }
        if let Some(session) = self.session() {
            session.find(pattern.clone(), step);
        }
        self.find.sent = Some((id, pattern));
    }
}

#[derive(Default)]
pub(super) enum TabSearch {
    #[default]
    Closed,
    Editing(TextEdit),
    Filtered(String),
}

impl TabSearch {
    pub fn filter(&self, tabs: &mut Vec<crate::Tab>) {
        let Some(query) = self.query().map(str::trim).filter(|q| !q.is_empty()) else {
            return;
        };
        let needle = query.to_lowercase();
        tabs.retain(|tab| tab.title.to_lowercase().contains(&needle));
    }

    pub fn query(&self) -> Option<&str> {
        match self {
            Self::Closed => None,
            Self::Editing(edit) => Some(&edit.text),
            Self::Filtered(text) => Some(text),
        }
    }

    pub fn focused(&self) -> bool {
        matches!(self, Self::Editing(_))
    }

    pub fn focus(&mut self) {
        if !self.focused() {
            let mut edit = TextEdit::new(self.query().unwrap_or_default().into());
            edit.move_to(edit.text.len(), false);
            *self = Self::Editing(edit);
        }
    }

    pub fn blur(&mut self) {
        if let Self::Editing(edit) = self {
            *self = Self::Filtered(std::mem::take(&mut edit.text));
        }
    }
}

pub(super) struct TextEdit {
    pub text: String,
    pub selection: Range<usize>,
    pub cursor: usize,
    marked: Option<Range<usize>>,
}

impl TextEdit {
    pub fn new(text: String) -> Self {
        Self {
            cursor: text.len(),
            selection: 0..text.len(),
            text,
            marked: None,
        }
    }

    pub fn move_to(&mut self, offset: usize, extend: bool) {
        let offset = self.text.floor_char_boundary(offset.min(self.text.len()));
        let anchor = if !extend {
            offset
        } else if self.cursor == self.selection.start {
            self.selection.end
        } else {
            self.selection.start
        };
        self.selection = anchor.min(offset)..anchor.max(offset);
        self.cursor = offset;
        self.marked = None;
    }

    fn step(&mut self, back: bool, extend: bool) {
        let next = if !extend && !self.selection.is_empty() {
            if back {
                self.selection.start
            } else {
                self.selection.end
            }
        } else if back {
            self.text[..self.cursor]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        } else {
            self.cursor
                + self.text[self.cursor..]
                    .graphemes(true)
                    .next()
                    .map_or(0, str::len)
        };
        self.move_to(next, extend);
    }

    fn replace(&mut self, range: Option<Range<usize>>, s: &str) -> Range<usize> {
        let range = range
            .map(|r| bytes(&self.text, r))
            .or(self.marked.take())
            .unwrap_or_else(|| self.selection.clone());
        let s: String = s.chars().filter(|c| !c.is_control()).take(256).collect();
        let start = range.start;
        self.text.replace_range(range, &s);
        self.move_to(start + s.len(), false);
        start..self.cursor
    }

    fn delete(&mut self, back: bool) {
        if self.selection.is_empty() {
            self.step(back, true);
        }
        self.replace(None, "");
    }
}

// GPUI's platform text services use UTF-16. The editor and shaped lines use UTF-8 bytes.
fn bytes(text: &str, r: Range<usize>) -> Range<usize> {
    let offset = |n| {
        let mut units = 0;
        for (i, c) in text.char_indices() {
            units += c.len_utf16();
            if units > n {
                return i;
            }
        }
        text.len()
    };
    offset(r.start)..offset(r.end.max(r.start))
}

fn utf16(text: &str, r: Range<usize>) -> Range<usize> {
    text[..r.start].encode_utf16().count()..text[..r.end].encode_utf16().count()
}

fn special(key: &str) -> Option<Key> {
    Some(match key {
        "enter" | "return" => Key::Enter,
        "escape" => Key::Escape,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "insert" => Key::Insert,
        "left" => Key::ArrowLeft,
        "right" => Key::ArrowRight,
        "down" => Key::ArrowDown,
        "up" => Key::ArrowUp,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        _ => return None,
    })
}

/// Pane commands, after Windows Terminal: Alt+Shift+D splits along the pane's longer edge,
/// Alt+Shift+R to the right, Alt+Shift+B below; Alt+Arrow moves focus, Alt+Shift+Arrow moves
/// a divider and Ctrl+Shift+Enter maximizes. On macOS, iTerm's Cmd+D, Cmd+Shift+D,
/// Cmd+Option+Arrow and Cmd+Shift+Enter. Arrows only act within a split, so shells keep
/// Alt+Arrow everywhere else.
fn pane_key(key: &str, m: gpui::Modifiers, split: bool) -> Option<Action> {
    use blitz_core::panes::Side;
    let arrow = match key {
        "left" => Some(Side::Left),
        "right" => Some(Side::Right),
        "up" => Some(Side::Up),
        "down" => Some(Side::Down),
        _ => None,
    };
    if cfg!(target_os = "macos") {
        let only_cmd = m.platform && !m.control && !m.alt;
        return match key {
            "d" if only_cmd => Some(Action::Split(Some(if m.shift {
                Side::Down
            } else {
                Side::Right
            }))),
            "enter" if only_cmd && m.shift && split => Some(Action::Zoom),
            _ if m.platform && m.alt && !m.control && split => arrow.map(if m.shift {
                Action::Nudge
            } else {
                Action::Focus
            }),
            _ => None,
        };
    }
    let alt = m.alt && !m.control && !m.platform;
    match key {
        "d" if alt && m.shift => Some(Action::Split(None)),
        "r" if alt && m.shift => Some(Action::Split(Some(Side::Right))),
        "b" if alt && m.shift => Some(Action::Split(Some(Side::Down))),
        "enter" if m.control && m.shift && !m.alt && split => Some(Action::Zoom),
        _ if alt && split => arrow.map(if m.shift {
            Action::Nudge
        } else {
            Action::Focus
        }),
        _ => None,
    }
}

fn command_bar_key(key: &str, m: gpui::Modifiers, mac: bool) -> bool {
    key == "p"
        && !m.alt
        && if mac {
            m.platform && m.shift && !m.control
        } else {
            m.control && m.shift && !m.platform
        }
}

fn ask_key(key: &str, m: gpui::Modifiers, mac: bool) -> bool {
    key == "i"
        && !m.alt
        && if mac {
            m.platform && !m.control && !m.shift
        } else {
            m.control && m.shift && !m.platform
        }
}

fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text
        .replace("\r\n", "\n")
        .replace(['\x1b', '\0', '\u{9b}'], "");
    if bracketed {
        format!("\x1b[200~{text}\x1b[201~").into_bytes()
    } else {
        text.replace('\n', "\r").into_bytes()
    }
}

/// What dropping `paths` on a shell types: each path quoted, then a space. A path holding
/// control characters is left out, as a line break among them would run what precedes it.
fn dropped_text(launch: &Launch, paths: &[PathBuf]) -> String {
    paths
        .iter()
        .filter_map(|path| path.to_str())
        .filter(|path| !path.chars().any(char::is_control))
        .map(|path| history::quote_path(launch, path) + " ")
        .collect()
}
fn cycle_match(tabs: &[crate::Tab], back: bool) -> Option<crate::TabId> {
    let n = tabs.len();
    if n == 0 {
        return None;
    }
    let current = tabs.iter().position(|tab| tab.active);
    let next = if back {
        (current.unwrap_or(0) + n - 1) % n
    } else {
        current.map_or(0, |i| (i + 1) % n)
    };
    Some(tabs[next].id)
}

impl Blitz {
    fn editing_settings(&self) -> bool {
        self.strip.active() == Some(SETTINGS)
            && self.rename.is_none()
            && !self.tab_search.focused()
            && self.ask().is_none()
    }

    pub fn editor(&self) -> Option<&TextEdit> {
        if let Some(menu) = self.menu.as_ref().filter(|menu| menu.typing()) {
            return menu.tester.as_ref().map(|tester| &tester.edit);
        }
        if let Some(query) = self.menu.as_ref().and_then(|menu| menu.query.as_ref()) {
            return Some(query);
        }
        if let Some(ask) = self.ask() {
            return Some(&ask.query);
        }
        if let TabSearch::Editing(edit) = &self.tab_search {
            return Some(edit);
        }
        if !self.editing_settings() {
            return self.rename.as_ref().map(|(_, edit)| edit);
        }
        if self.settings.focus == Target::Search {
            Some(&self.settings.query)
        } else if self.settings.focus == Target::PluginInstall {
            Some(&self.settings.plugin_repo)
        } else if let Some((_, edit)) = self.settings.draft.as_ref() {
            Some(edit)
        } else {
            self.settings.plugin_draft.as_ref().map(|(_, edit)| edit)
        }
    }
    pub fn editor_mut(&mut self) -> Option<&mut TextEdit> {
        let settings = self.editing_settings();
        let asking = self.ask().is_some();
        if self.menu.as_ref().is_some_and(crate::menu::Menu::typing) {
            return self
                .menu
                .as_mut()
                .and_then(|menu| menu.tester.as_mut())
                .map(|tester| &mut tester.edit);
        }
        if let Some(query) = self.menu.as_mut().and_then(|menu| menu.query.as_mut()) {
            return Some(query);
        }
        if asking {
            return self.ai.ask.as_mut().map(|ask| &mut ask.query);
        }
        if let TabSearch::Editing(edit) = &mut self.tab_search {
            return Some(edit);
        }
        if !settings {
            return self.rename.as_mut().map(|(_, edit)| edit);
        }
        if self.settings.focus == Target::Search {
            Some(&mut self.settings.query)
        } else if self.settings.focus == Target::PluginInstall {
            Some(&mut self.settings.plugin_repo)
        } else if let Some((_, edit)) = self.settings.draft.as_mut() {
            Some(edit)
        } else {
            self.settings.plugin_draft.as_mut().map(|(_, edit)| edit)
        }
    }
    /// Writes to the active shell. Input moves the view to the prompt, so it clears the
    /// selection.
    fn send(&mut self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        self.track_line(Input::bytes(&bytes));
        if let Some(session) = self.session() {
            session.input(bytes);
            self.selection = None;
        }
    }

    pub fn paste_text(&mut self, text: &str) {
        self.send(paste_bytes(text, self.frame().bracketed))
    }

    /// Files or folders dropped on a pane: focuses it and pastes their paths, so nothing
    /// runs until Enter.
    pub fn drop_paths(
        &mut self,
        id: TabId,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(launch) = self.live.get(&id).map(|tab| tab.launch.clone()) else {
            return;
        };
        window.activate_window();
        self.dispatch(Action::Select(id), window, cx);
        self.paste_text(&dropped_text(&launch, paths));
        cx.notify();
    }

    pub fn key_down(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.handle_key(e, w, cx) {
            w.prevent_default();
            cx.stop_propagation();
            self.persist();
            cx.notify();
        }
    }

    fn handle_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let cmd = cfg!(target_os = "macos") && m.platform;
        if self.settings.preparing {
            return true;
        }
        if command_bar_key(key, m, cfg!(target_os = "macos"))
            && self.composition.is_empty()
            && self.editor().is_none_or(|edit| edit.marked.is_none())
        {
            if self.menu.as_ref().is_some_and(|menu| menu.bar.is_some()) {
                self.menu = None;
            } else {
                self.dispatch(Action::CommandBar(crate::menu::BarMode::Commands), w, cx);
            }
            return true;
        }
        if ask_key(key, m, cfg!(target_os = "macos"))
            && self.composition.is_empty()
            && self.editor().is_none_or(|edit| edit.marked.is_none())
            && self.can_ask()
        {
            if self.ask().is_some() {
                self.close_ask(w, cx);
            } else {
                self.dispatch(Action::Ask(None), w, cx);
            }
            return true;
        }
        if self.menu.is_none()
            && let Some(ask) = self.ask()
        {
            if ask.query.marked.is_some() {
                return false;
            }
            match key {
                "escape" => self.close_ask(w, cx),
                "enter" | "return" => self.accept_ask(cx),
                "tab" => {}
                "c" if m.shift && (m.control || cmd) => self.copy_answer(cx),
                _ => return self.edit_key(e, w, cx),
            }
            return true;
        }
        if let Some(menu) = &mut self.menu
            && let Some(tester) = menu.tester.as_mut().filter(|tester| tester.typing)
        {
            if tester.edit.marked.is_some() {
                return false;
            }
            match key {
                // Escape and Tab hand the keys back to the menu; the specimen stays open.
                "escape" | "tab" => tester.typing = false,
                "enter" => {
                    tester.edit.replace(None, "\n");
                    w.notify_text_input_changed(&self.focus);
                }
                "up" | "down" => {}
                _ => return self.edit_key(e, w, cx),
            }
            return true;
        }
        if let Some(menu) = &mut self.menu {
            if let Some(query) = &menu.query {
                if query.marked.is_some() {
                    return false;
                }
                if menu.bar.is_some() {
                    match key {
                        "escape" if !query.text.is_empty() => {
                            menu.query = Some(TextEdit::new(String::new()));
                            menu.filter();
                            w.notify_text_input_changed(&self.focus);
                            return true;
                        }
                        "tab" => {
                            if let Some(current) = menu.bar_mode()
                                && (self.can_cycle_bar()
                                    || current == crate::menu::BarMode::PluginSearch)
                            {
                                let next = if m.shift {
                                    current.prev()
                                } else {
                                    current.next()
                                };
                                self.dispatch(Action::CommandBar(next), w, cx);
                            }
                            return true;
                        }
                        _ => {}
                    }
                }
                if !matches!(
                    key,
                    "escape" | "tab" | "up" | "down" | "enter" | "home" | "end"
                ) {
                    let handled = self.edit_key(e, w, cx);
                    if handled
                        && matches!(key, "delete" | "backspace" | "x" | "v")
                        && let Some(menu) = &mut self.menu
                    {
                        menu.filter();
                    }
                    if handled {
                        self.bar_query_changed(cx);
                    }
                    return handled;
                }
            }
            match key {
                "escape" if menu.expanded.is_some() => {
                    menu.toggle_section(menu.expanded.unwrap_or_default())
                }
                "tab" if menu.setting_choices() => {
                    self.menu = None;
                    self.focus_next_setting(m.shift);
                }
                "escape" | "tab" => self.menu = None,
                "up" | "down" | "home" | "end" => {
                    menu.navigate(matches!(key, "up" | "end"), matches!(key, "home" | "end"))
                }
                "enter" | "space" => {
                    if let Some(i) = menu.selected {
                        self.dispatch(Action::Choose(i), w, cx)
                    }
                }
                _ => {}
            }
            return true;
        }
        if e.prefer_character_input || !self.composition.is_empty() {
            return false;
        }
        if key == "f"
            && !m.shift
            && !m.alt
            && (if cfg!(target_os = "macos") {
                cmd
            } else {
                m.control
            })
            && self.strip.active() != Some(SETTINGS)
        {
            self.dispatch(Action::SearchOutput, w, cx);
            return true;
        }
        if key == "f" && m.shift && (m.control || cmd) && !m.alt {
            self.dispatch(Action::SearchTabs, w, cx);
            return true;
        }
        if self.tab_search.focused() {
            if self.editor().is_some_and(|edit| edit.marked.is_some()) {
                return false;
            }
            match key {
                "escape" => {
                    self.dispatch(Action::ClearTabSearch, w, cx);
                    return true;
                }
                "enter" if self.find.output => self.sync_find(if m.shift { -1 } else { 1 }),
                "down" if m.alt => self.menu = Some(self.search_menu(w.mouse_position())),
                "tab" if !m.control => self.tab_search.blur(),
                "enter" => {
                    if let Some(tab) = self.tabs().first() {
                        self.tab_search.blur();
                        self.dispatch(Action::Select(tab.id), w, cx);
                    }
                }
                "tab" | "pageup" | "pagedown" if m.control => {
                    self.tab_search.blur();
                    return self.tab_key(e, w, cx);
                }
                _ => return self.edit_key(e, w, cx),
            }
            w.notify_text_input_changed(&self.focus);
            return true;
        }
        let settings = self.editing_settings();
        let global = settings
            && ((m.control && matches!(key, "tab" | "pageup" | "pagedown" | ","))
                || ((m.control && m.shift) || cmd)
                    && matches!(key, "t" | "w" | "space" | "r" | "," | "left" | "right"));
        if settings && self.editor().is_some_and(|edit| edit.marked.is_some()) {
            return false;
        }
        if self.gated() && (global || ((m.control || cmd) && key == "f")) {
            return true;
        }
        if settings && global {
            self.commit_setting(cx);
        }
        if settings && !global {
            let focus = self.settings.focus;
            match key {
                "f" if m.control || cmd => {
                    self.commit_setting(cx);
                    self.settings.focus_search();
                }
                "tab" => {
                    self.commit_setting(cx);
                    self.focus_next_setting(m.shift);
                }
                "escape" => {
                    if self.settings.plugin_draft.take().is_some() {
                        // Cancelling a plugin text edit keeps its previous value.
                    } else if self.settings.draft.take().is_none() {
                        if self.gated() {
                            return true;
                        } else if self.settings.setup.is_some() {
                            self.activate_setting(Target::Skip, w, cx);
                        } else {
                            self.settings.clear_search();
                        }
                    }
                }
                "enter"
                    if self.settings.draft.is_some() || self.settings.plugin_draft.is_some() =>
                {
                    self.commit_setting(cx)
                }
                "enter" if focus == Target::PluginInstall => self.install_plugin_from_repo(cx),
                "left" | "right" if matches!(focus, Target::Group(_)) => {
                    self.settings.move_group(key == "left");
                }
                "enter" | "down" if focus == Target::Search => {
                    let first = self
                        .settings
                        .fields(&self.language, &self.config.settings)
                        .next();
                    if let Some(field) = first {
                        self.settings.focus = Target::Control(field);
                        self.settings.keyboard_navigation = true;
                        self.settings.scroll.scroll_to_item(1);
                    }
                }
                "up" | "down"
                    if matches!(
                        focus,
                        Target::Control(
                            Field::Radius
                                | Field::Size
                                | Field::Height
                                | Field::UiSize
                                | Field::Weight
                                | Field::Tracking
                                | Field::PadX
                                | Field::PadY
                                | Field::TabWidth
                                | Field::TabHeight
                        )
                    ) =>
                {
                    if let Target::Control(field) = focus {
                        self.step_setting(field, key == "up", cx);
                    }
                }
                "enter" | "space" if self.editor().is_none() => self.activate_setting(focus, w, cx),
                "up" | "down" if self.editor().is_none() => self.focus_next_setting(key == "up"),
                // Let the platform deliver printable text to the input handler.
                _ if self.editor().is_none() => return false,
                _ => return self.edit_key(e, w, cx),
            }
            w.notify_text_input_changed(&self.focus);
            return true;
        }
        if self.rename.is_some() {
            return self.edit_key(e, w, cx);
        }
        self.tab_key(e, w, cx)
    }

    fn edit_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let cmd = cfg!(target_os = "macos") && m.platform;
        if let Some(edit) = self.editor_mut() {
            if edit.marked.is_some() {
                return false;
            }
            match key {
                "escape" => self.dispatch(Action::Cancel, w, cx),
                "enter" | "tab" => self.dispatch(Action::Commit, w, cx),
                "home" => edit.move_to(0, m.shift),
                "end" => edit.move_to(edit.text.len(), m.shift),
                "left" | "right" => edit.step(key == "left", m.shift),
                "backspace" | "delete" => edit.delete(key == "backspace"),
                "a" if m.control || cmd => {
                    edit.selection = 0..edit.text.len();
                    edit.cursor = edit.text.len();
                }
                "c" | "x" if m.control || cmd => {
                    if !edit.selection.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            edit.text[edit.selection.clone()].into(),
                        ));
                        if key == "x" {
                            edit.delete(true);
                        }
                    }
                }
                "v" if m.control || cmd => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        edit.replace(None, &text);
                    }
                }
                _ => return false,
            }
            if self.strip.active() == Some(SETTINGS) && self.settings.focus == Target::Search {
                self.settings.scroll.set_offset(Point::default());
            }
            w.notify_text_input_changed(&self.focus);
            return true;
        }
        false
    }

    fn tab_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let cmd = cfg!(target_os = "macos") && m.platform;
        let Some(id) = self.strip.active() else {
            return false;
        };
        let order = self.strip.order();
        let index = order
            .iter()
            .position(|&i| i == id)
            .expect("active tab is in the strip");
        let shortcut = (m.control && m.shift) || cmd;
        if self.plugin_tabs.contains_key(&id) {
            let chord = m.control || cmd;
            if key == "v" && chord && !m.alt {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.plugin_paste(id, &text, cx);
                }
                return true;
            }
            if key == "c" && chord && !m.alt {
                self.plugin_key(id, blitz_plugins::wasm::PluginKey::Copy, cx);
                return true;
            }
        }
        if key == "g"
            && m.shift
            && !m.alt
            && (if cfg!(target_os = "macos") {
                cmd
            } else {
                m.control
            })
            && self.panes.grouped(id)
        {
            self.dispatch(Action::ToggleGroupTabs(id), w, cx);
            return true;
        }
        if id != SETTINGS
            && let Some(action) = pane_key(key, m, self.panes.grouped(id))
        {
            self.dispatch(action, w, cx);
            return true;
        }
        match key {
            "t" if shortcut => self.dispatch(Action::New, w, cx),
            // Windows Terminal's settings shortcut: Ctrl+, without Shift, or Cmd+, on macOS.
            "," if (m.control && !m.shift && !m.alt) || cmd => {
                self.execute(Command::OpenSettings, w, cx)
            }
            // Windows Terminal's binding for its new-tab dropdown.
            "space" if shortcut => self.dispatch(Action::NewTabMenu(true), w, cx),
            "w" if shortcut => self.dispatch(Action::Close(id), w, cx),
            "r" if shortcut => self.execute(Command::Reopen, w, cx),
            "v" if shortcut => self.execute(Command::Paste, w, cx),
            "c" if shortcut => self.execute(Command::Copy, w, cx),
            "f2" => self.dispatch(Action::Rename(id), w, cx),
            "f10" if m.shift => {
                let anchor = super::ui::tab_anchor(self, id);
                self.dispatch(Action::Menu(id, anchor), w, cx);
                if let Some(menu) = &mut self.menu {
                    menu.navigate(false, true);
                }
            }
            // Windows Terminal: Ctrl+C copies while text is selected, then interrupts.
            "c" if m.control && !m.shift && !m.alt && !cfg!(target_os = "macos") => {
                if !self.copy_selection(cx) {
                    self.send(vec![3]);
                    return true;
                }
                self.selection = None;
            }
            "tab" | "pageup" | "pagedown" if m.control => {
                let prev = key == "pageup" || (key == "tab" && m.shift);
                if !self.find.output
                    && self
                        .tab_search
                        .query()
                        .is_some_and(|q| !q.trim().is_empty())
                {
                    let tabs = self.tabs();
                    if let Some(next) = cycle_match(&tabs, prev) {
                        self.dispatch(Action::Select(next), w, cx);
                    }
                    return true;
                }
                let next = if prev {
                    index + order.len() - 1
                } else {
                    index + 1
                };
                self.dispatch(Action::Select(order[next % order.len()]), w, cx);
            }
            // A split moves as one, so the keyboard never breaks it apart.
            "left" | "right" if m.control && m.shift && self.panes.grouped(id) => {
                self.move_split(id, key == "left");
            }
            "left" | "right" if m.control && m.shift => {
                let new = if key == "left" {
                    index.saturating_sub(1)
                } else {
                    index + 1
                };
                self.dispatch(Action::Move(id, new), w, cx);
            }
            "pageup" | "pagedown" if m.shift => {
                if let Some(tab) = self.live.get(&id) {
                    let page = i32::from(tab.grid.1);
                    self.dispatch(
                        Action::Scroll(id, if key == "pageup" { page } else { -page }, None),
                        w,
                        cx,
                    );
                }
            }
            _ if self.plugin_tabs.contains_key(&id) && !m.control && !m.alt && !m.platform => {
                use blitz_plugins::wasm::PluginKey;
                let plugin_key = match key {
                    "up" => Some(PluginKey::Up),
                    "down" => Some(PluginKey::Down),
                    "left" => Some(PluginKey::Left),
                    "right" => Some(PluginKey::Right),
                    "enter" | "return" => Some(PluginKey::Enter),
                    "escape" => Some(PluginKey::Escape),
                    "backspace" => Some(PluginKey::Backspace),
                    "delete" => Some(PluginKey::Delete),
                    "tab" => Some(PluginKey::Tab),
                    "home" => Some(PluginKey::Home),
                    "end" => Some(PluginKey::End),
                    "pageup" => Some(PluginKey::PageUp),
                    "pagedown" => Some(PluginKey::PageDown),
                    _ => None,
                };
                if let Some(plugin_key) = plugin_key {
                    self.plugin_key(id, plugin_key, cx);
                    return true;
                }
                return false;
            }
            _ if m.platform => return false,
            _ if let Some(special) = special(key) => {
                let mods = Mods {
                    shift: m.shift,
                    ctrl: m.control,
                    alt: m.alt,
                };
                self.track_line(Input::key(special, mods));
                if let Some(session) = self.session() {
                    session.key(special, mods);
                }
                self.selection = None;
            }
            _ if m.control && !m.alt => {
                let byte = match key {
                    "space" | "@" => b'@',
                    _ if key.len() == 1 => key.as_bytes()[0].to_ascii_uppercase(),
                    _ => return false,
                };
                if !(b'@'..=b'_').contains(&byte) {
                    return false;
                }
                self.send(vec![byte & 31]);
            }
            _ if m.alt && !m.control && !cfg!(target_os = "macos") && key.len() == 1 => {
                self.send(vec![27, key.as_bytes()[0]]);
            }
            _ => return false,
        }
        true
    }
}

impl EntityInputHandler for Blitz {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.editor().map_or(&self.composition, |edit| &edit.text);
        let r = bytes(text, range);
        *adjusted = Some(utf16(text, r.clone()));
        Some(text[r].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        if self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.query.is_none() && !menu.typing())
        {
            return None;
        }
        let (range, reversed) = if let Some(edit) = self.editor() {
            (
                utf16(&edit.text, edit.selection.clone()),
                edit.cursor == edit.selection.start && !edit.selection.is_empty(),
            )
        } else {
            let end = self.composition.encode_utf16().count();
            (end..end, false)
        };
        Some(UTF16Selection { range, reversed })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        if let Some(edit) = self.editor() {
            return edit.marked.clone().map(|r| utf16(&edit.text, r));
        }
        (!self.composition.is_empty()).then(|| 0..self.composition.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(edit) = self.editor_mut() {
            edit.marked = None
        } else if !self.composition.is_empty() {
            let text = std::mem::take(&mut self.composition);
            if let Some(id) = self
                .strip
                .active()
                .filter(|id| self.plugin_tabs.contains_key(id))
            {
                self.deliver_plugin_text(id, &text, cx);
            } else {
                self.ui.typing.typed();
                self.send(text.into_bytes());
            }
        }
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        s: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.query.is_none() && !menu.typing())
        {
            return;
        }
        self.composition.clear();
        if self.menu.is_none() && self.editing_settings() {
            if self.settings.setup.is_some() && self.editor().is_none() {
                return;
            }
            self.settings.type_to_search(s);
        }
        if let Some(edit) = self.editor_mut() {
            edit.replace(range, s);
            if let Some(menu) = &mut self.menu {
                menu.filter();
            }
            if self.strip.active() == Some(SETTINGS) && self.settings.focus == Target::Search {
                self.settings.scroll.set_offset(Point::default());
            }
            self.bar_query_changed(cx);
            cx.notify();
        } else if let Some(id) = self
            .strip
            .active()
            .filter(|id| self.plugin_tabs.contains_key(id))
        {
            self.deliver_plugin_text(id, s, cx);
        } else {
            self.ui.typing.typed();
            self.send(s.as_bytes().to_vec());
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        s: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.query.is_none() && !menu.typing())
        {
            return;
        }
        if self.menu.is_none() && self.editing_settings() {
            if self.settings.setup.is_some() && self.editor().is_none() {
                return;
            }
            self.settings.type_to_search(s);
        }
        if let Some(edit) = self.editor_mut() {
            let r = edit.replace(range, s);
            if let Some(selected) = selected {
                let b = bytes(&edit.text[r.clone()], selected);
                edit.selection = r.start + b.start..r.start + b.end;
                edit.cursor = edit.selection.end;
            }
            edit.marked = (!r.is_empty()).then_some(r);
            if let Some(menu) = &mut self.menu {
                menu.filter();
            }
            self.bar_query_changed(cx);
        } else {
            if self.strip.active() != Some(SETTINGS) {
                self.composition = s.into();
            }
        }
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_bar_keeps_control_k_for_the_shell() {
        let ctrl = gpui::Modifiers {
            control: true,
            ..Default::default()
        };
        let cmd = gpui::Modifiers {
            platform: true,
            ..Default::default()
        };
        let cmd_shift = gpui::Modifiers { shift: true, ..cmd };
        let ctrl_shift = gpui::Modifiers {
            shift: true,
            ..ctrl
        };
        assert!(command_bar_key("p", cmd_shift, true));
        assert!(command_bar_key("p", ctrl_shift, false));
        for mac in [false, true] {
            assert!(!command_bar_key("k", ctrl, mac));
            assert!(!command_bar_key("p", ctrl, mac));
            assert!(!command_bar_key("k", ctrl_shift, mac));
            // Ctrl+I is Tab to a shell.
            assert!(!ask_key("i", ctrl, mac));
        }
        assert!(ask_key("i", cmd, true) && ask_key("i", ctrl_shift, false));
    }

    #[test]
    fn tab_search_keeps_matches_on_blur_and_restores_all_tabs_on_close() {
        let tabs = || {
            ["Shell", "BÜILD", "build logs", "Büild logs"]
                .into_iter()
                .enumerate()
                .map(|(i, title)| crate::Tab {
                    id: crate::TabId(i as u64),
                    title: title.into(),
                    icon: None,
                    active: i == 0,
                    shown: i == 0,
                    loading: false,
                    pinned: false,
                    activity: false,
                    group_tint: None,
                    tint: None,
                    group: None,
                    collapsed: false,
                    elevated: false,
                })
                .collect::<Vec<_>>()
        };
        let mut search = TabSearch::default();
        search.focus();
        let TabSearch::Editing(edit) = &mut search else {
            unreachable!()
        };
        edit.replace(None, " büild ");
        let mut visible = tabs();
        search.filter(&mut visible);
        assert_eq!(visible.len(), 2);
        assert_eq!(cycle_match(&visible, false), Some(crate::TabId(1)));
        assert_eq!(cycle_match(&visible, true), Some(crate::TabId(3)));
        search.blur();
        assert!(!search.focused());
        let mut visible = tabs();
        search.filter(&mut visible);
        assert_eq!(visible.len(), 2);
        visible[1].active = true;
        assert_eq!(cycle_match(&visible, false), Some(crate::TabId(1)));
        search.focus();
        let TabSearch::Editing(edit) = &mut search else {
            unreachable!()
        };
        assert_eq!(edit.cursor, " büild ".len());
        edit.replace(None, "missing");
        search.filter(&mut visible);
        assert!(visible.is_empty());
        assert_eq!(cycle_match(&visible, true), None);
        search = TabSearch::Closed;
        let mut visible = tabs();
        search.filter(&mut visible);
        assert_eq!(visible.len(), 4);
    }

    #[test]
    fn edit_unicode_without_splitting_clusters() {
        let mut edit = TextEdit::new("Old".into());
        edit.replace(None, "A🌍e\u{301}");
        edit.delete(true);
        assert_eq!(edit.text, "A🌍");
        edit.step(true, true);
        assert_eq!(utf16(&edit.text, edit.selection.clone()), 1..3);
        edit.replace(Some(1..3), "bc\n");
        assert_eq!(edit.text, "Abc");
    }
    #[test]
    fn pane_keys_leave_arrows_to_the_shell_outside_a_split() {
        use blitz_core::panes::Side;
        let mods = |alt, shift, control| gpui::Modifiers {
            alt,
            shift,
            control,
            ..Default::default()
        };
        if cfg!(target_os = "macos") {
            return;
        }
        assert!(matches!(
            pane_key("r", mods(true, true, false), false),
            Some(Action::Split(Some(Side::Right)))
        ));
        assert!(matches!(
            pane_key("d", mods(true, true, false), false),
            Some(Action::Split(None))
        ));
        assert!(pane_key("left", mods(true, false, false), false).is_none());
        assert!(matches!(
            pane_key("left", mods(true, false, false), true),
            Some(Action::Focus(Side::Left))
        ));
        assert!(matches!(
            pane_key("up", mods(true, true, false), true),
            Some(Action::Nudge(Side::Up))
        ));
        assert!(matches!(
            pane_key("enter", mods(false, true, true), true),
            Some(Action::Zoom)
        ));
        assert!(pane_key("enter", mods(false, true, true), false).is_none());
    }

    #[test]
    fn dropped_paths_are_quoted_for_the_shell_and_never_run() {
        let paths = ["C:\\a.txt", "C:\\My Docs", "C:\\bad\nname"].map(PathBuf::from);
        assert_eq!(
            dropped_text(&Launch::new("pwsh.exe"), &paths),
            "C:\\a.txt 'C:\\My Docs' "
        );
        assert_eq!(dropped_text(&Launch::new("pwsh.exe"), &paths[2..]), "");
    }
    #[test]
    fn paste_respects_shell_mode() {
        assert_eq!(paste_bytes("echo\r\nx", false), b"echo\rx");
        assert_eq!(
            paste_bytes("a\x1b[201~b", true),
            b"\x1b[200~a[201~b\x1b[201~"
        );
    }
}
