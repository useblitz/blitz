//! A searchable projection of the current window's menus. Reuse action eligibility,
//! localized labels, shortcut hints and the normal confirmation path.
use super::{Blitz, Command, Context, Glyph, Item, Menu, Text, Window, settings_item};
use crate::{SETTINGS, TabId, TextEdit, ui::icons};
use blitz_core::panes::Side;
use blitz_plugins::{IconFormat, Permission};
use gpui::{AppContext, Image, Task};
use std::{borrow::Cow, io, sync::Arc, time::Duration};

/// Which view the Command Bar is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarMode {
    Commands,
    CommandHistory,
    DirectoryHistory,
    /// A plugin's search. Reached from its Commands entry, not from the
    /// Tab cycle, which stays on the built-in modes.
    PluginSearch,
}

impl BarMode {
    pub fn next(self) -> Self {
        match self {
            Self::Commands => Self::CommandHistory,
            Self::CommandHistory => Self::DirectoryHistory,
            Self::DirectoryHistory | Self::PluginSearch => Self::Commands,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Commands => Self::DirectoryHistory,
            Self::CommandHistory => Self::Commands,
            Self::DirectoryHistory => Self::CommandHistory,
            Self::PluginSearch => Self::Commands,
        }
    }
}

pub(crate) enum Bar {
    Commands,
    CommandHistory {
        empty: Text,
        // Closing the bar drops the task, so late results can't populate a new picker.
        _load: Option<Task<()>>,
    },
    DirectoryHistory {
        empty: Text,
    },
    Search {
        provider: usize,
        id: TabId,
        empty: Text,
        // Closing the bar drops the task, and a newer keystroke bumps the
        // generation, so late results can't populate a stale picker.
        generation: u64,
        _load: Option<Task<()>>,
    },
}

pub(super) const SHORTCUT: &str = if cfg!(target_os = "macos") {
    "Cmd+Shift+P"
} else {
    "Ctrl+Shift+P"
};

fn rank(label: &str, query: &str) -> Option<usize> {
    let label = label.to_lowercase();
    if label == query {
        return Some(0);
    }
    if label.starts_with(query) {
        return Some(1);
    }
    if label.contains(query) {
        return Some(2);
    }
    // Prefer compact matches near the start. "ntb" should pick New tab before
    // Reopen closed tab even if those actions arrive in the opposite order.
    let mut chars = label.chars().enumerate();
    let mut end = 0;
    for c in query.chars() {
        end = chars.find(|(_, x)| *x == c)?.0;
    }
    Some(3 + end)
}

/// How well a name matches all words of a lowercase query, in any order: lower is closer, and
/// shorter names win ties. Separators may be left out, so "gpt4o" finds "gpt-4o", and so may
/// letters, as long as the rest stays close together.
pub(super) fn closeness(name: &str, query: &str) -> Option<(usize, usize)> {
    let name = name.to_lowercase();
    let plain =
        |text: &str| -> Vec<char> { text.chars().filter(|c| c.is_alphanumeric()).collect() };
    let letters = plain(&name);
    let mut total = 0;
    for word in query.split_whitespace() {
        total += if name
            .match_indices(word)
            .any(|(at, _)| !name[..at].ends_with(char::is_alphanumeric))
        {
            0
        } else if name.contains(word) {
            1
        } else {
            let word = plain(word);
            let (first, rest) = word.split_first()?;
            // The tightest run of letters that holds the word in order.
            let skipped = (0..letters.len())
                .filter(|&at| letters[at] == *first)
                .filter_map(|at| {
                    let mut end = at;
                    for c in rest {
                        end += 1 + letters[end + 1..].iter().position(|x| x == c)?;
                    }
                    Some(end - at - rest.len())
                })
                .min()?;
            if skipped > word.len() {
                return None;
            }
            2 + skipped
        };
    }
    Some((total, name.chars().count()))
}

impl Menu {
    pub fn bar_mode(&self) -> Option<BarMode> {
        match self.bar.as_ref()? {
            Bar::Commands => Some(BarMode::Commands),
            Bar::CommandHistory { .. } => Some(BarMode::CommandHistory),
            Bar::DirectoryHistory { .. } => Some(BarMode::DirectoryHistory),
            Bar::Search { .. } => Some(BarMode::PluginSearch),
        }
    }

    /// The catalog index of the plugin search being shown, if any.
    pub fn bar_search_provider(&self) -> Option<usize> {
        match &self.bar {
            Some(Bar::Search { provider, .. }) => Some(*provider),
            _ => None,
        }
    }

    pub fn history(&self) -> bool {
        matches!(
            self.bar,
            Some(Bar::CommandHistory { .. } | Bar::DirectoryHistory { .. } | Bar::Search { .. })
        )
    }

    pub fn empty_label(&self) -> Text {
        match &self.bar {
            Some(
                Bar::CommandHistory { empty, .. }
                | Bar::DirectoryHistory { empty }
                | Bar::Search { empty, .. },
            ) if self.options.is_empty() => *empty,
            _ => Text::NoMatches,
        }
    }

    pub(super) fn filter_bar(&mut self, query: &str) {
        // A plugin search already filtered and ranked the query it was sent,
        // so its results are shown as delivered; re-ranking by path would
        // only lose hits that do not contain the typed words as a subsequence.
        if matches!(self.bar, Some(Bar::Search { .. })) {
            if query.is_empty() {
                self.options.clear();
            }
            self.items = self.options.iter().take(40).cloned().collect();
            self.selected = (!self.items.is_empty()).then_some(0);
            return;
        }
        let history = self.history();
        let mut matches: Vec<_> = self
            .options
            .iter()
            .filter_map(|item| rank(&item.label, query).map(|score| (score, item)))
            .collect();
        if !history {
            matches.sort_by_key(|(score, _)| *score);
        }
        self.items = matches
            .into_iter()
            .take(40)
            .map(|(_, item)| {
                let mut row = item.clone();
                row.separator_before &= query.is_empty();
                row
            })
            .collect();
        // Words that name no command may be a question.
        if self.items.is_empty()
            && !query.is_empty()
            && let Some(ask) = self
                .options
                .iter()
                .find(|item| item.command == Command::Ask(false))
        {
            let typed = self.query.as_ref().map_or(query, |edit| edit.text.trim());
            let mut row = ask.clone();
            row.label = format!("{}: {typed}", ask.label).into();
            row.shortcut = Default::default();
            row.command = Command::Ask(true);
            // The question is read from the open bar.
            row.keep_open = true;
            row.separator_before = false;
            self.items.push(row);
        }
        self.selected = (!self.items.is_empty()).then_some(0);
    }

    fn set_history(&mut self, id: TabId, result: io::Result<Vec<String>>) {
        let Some(Bar::CommandHistory { empty, .. }) = &mut self.bar else {
            return;
        };
        *empty = match result {
            Ok(lines) => {
                self.options = lines
                    .into_iter()
                    .enumerate()
                    .map(|(index, line)| {
                        let mut row = Item::new(Command::Recall(id, index), line, "");
                        row.keep_open = true;
                        row
                    })
                    .collect();
                Text::EmptyHistory
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Text::EmptyHistory,
            Err(_) => Text::UnavailableHistory,
        };
        self.filter();
    }

    fn set_bar_results(
        &mut self,
        generation: u64,
        result: Result<Vec<blitz_plugins::wasm::BarHit>, blitz_plugins::wasm::WasmError>,
    ) {
        let (id, empty) = match &mut self.bar {
            Some(Bar::Search {
                id,
                empty,
                generation: current,
                ..
            }) if *current == generation => (*id, empty),
            _ => return,
        };
        match result {
            Ok(hits) => {
                *empty = if hits.is_empty() {
                    Text::NoMatches
                } else {
                    Text::SearchHint
                };
                self.options = hits
                    .iter()
                    .enumerate()
                    .map(|(index, hit)| {
                        let mut row = Item::new(
                            Command::RecallPath(id, index, hit.folder),
                            hit.path.clone(),
                            "",
                        );
                        row.keep_open = true;
                        row
                    })
                    .collect();
            }
            Err(_) => {
                *empty = Text::SearchUnavailable;
                self.options.clear();
            }
        }
        self.filter();
    }

    fn set_directory_history(&mut self, id: TabId, dirs: Vec<String>) {
        self.options = dirs
            .into_iter()
            .enumerate()
            .map(|(index, dir)| {
                let mut row = Item::new(Command::RecallDirectory(id, index), dir, "");
                row.keep_open = true;
                row
            })
            .collect();
        self.filter();
    }
}

impl Blitz {
    fn commands(&self, id: TabId, cx: &mut Context<Self>) -> Vec<Item> {
        let mut items = self.tab_menu(id, Default::default()).items;
        items.retain(|row| row.enabled && !row.choice() && !row.trigger());
        let (danger, mut items): (Vec<_>, Vec<_>) = items.into_iter().partition(|row| row.danger);
        let mac = cfg!(target_os = "macos");
        items.insert(
            1,
            Item::new(
                Command::SearchScope(false),
                self.tr(Text::SearchTabs),
                if mac { "Cmd+Shift+F" } else { "Ctrl+Shift+F" },
            ),
        );
        if id != SETTINGS {
            items.insert(
                2,
                Item::new(
                    Command::SearchScope(true),
                    self.tr(Text::FindOutput),
                    if mac { "Cmd+F" } else { "Ctrl+F" },
                ),
            );
            // Plugin searches join the palette here, next
            // to the other searches. They insert into a shell prompt, so they
            // are only offered while a terminal tab is active.
            if self.active().is_some_and(|tab| tab.session.is_some()) {
                for (at, (index, search)) in (3..).zip(self.shells.bar_searches.iter().enumerate())
                {
                    let mut item = Item::new(Command::BarSearch(index), search.name.clone(), "");
                    item.icon = search.icon.as_ref().map(|icon| match icon.format {
                        IconFormat::Svg => Glyph::MaskOwned(Cow::Owned(icon.bytes.to_vec())),
                        IconFormat::Png => Glyph::Logo(Arc::new(Image::from_bytes(
                            gpui::ImageFormat::Png,
                            icon.bytes.to_vec(),
                        ))),
                    });
                    items.insert(at, item);
                }
            }
            let pane = self.terminal_menu(Default::default(), cx);
            items.extend(pane.items.into_iter().filter(|row| {
                row.enabled
                    && matches!(
                        row.command,
                        Command::Copy
                            | Command::Paste
                            | Command::Ask(_)
                            | Command::Split(_)
                            | Command::Zoom
                    )
            }));
            items.push(settings_item(self.tr(Text::Settings)));
            if self.config.settings_path.is_some() {
                items.push(Item::new(
                    Command::SettingsFile,
                    self.tr(Text::OpenSettingsFile),
                    "",
                ));
            }
        }
        items.extend(danger);
        // Keep the familiar grouping for browsing. Ranked results are one list.
        for item in &mut items {
            // Move the tab divider up past Rename. Preserve the pane menu's split section.
            match item.command {
                Command::Duplicate(_) => item.separator_before = true,
                Command::Rename(_) => item.separator_before = false,
                _ => {}
            }
            if mac {
                item.shortcut = match item.command {
                    Command::New => "Cmd+T".into(),
                    Command::Reopen => "Cmd+R".into(),
                    Command::Copy => "Cmd+C".into(),
                    Command::Paste => "Cmd+V".into(),
                    Command::Close(_) => "Cmd+W".into(),
                    _ => item.shortcut.clone(),
                }
            }
            let icon = match item.command {
                Command::New => icons::ADD,
                Command::SearchScope(false) => icons::SEARCH_TABS,
                Command::SearchScope(true) => icons::SEARCH_OUTPUT,
                Command::OpenSettings => icons::GEAR,
                Command::SettingsFile => icons::CODE,
                Command::Pin(tab) if self.live[&tab].pinned => icons::PIN_FILLED,
                Command::Pin(_) => icons::PIN,
                Command::Copy => icons::COPY,
                Command::Duplicate(_) => icons::DUPLICATE,
                Command::Rename(_) => icons::RENAME,
                Command::Paste => icons::PASTE,
                Command::Ask(_) => icons::FROST,
                Command::Split(Side::Right) => icons::SPLIT_RIGHT,
                Command::Split(Side::Down) => icons::SPLIT_DOWN,
                Command::Zoom if self.panes.zoomed(id) == Some(id) => icons::UNZOOM,
                Command::Zoom => icons::ZOOM,
                Command::Unsplit(_) => icons::UNSPLIT,
                Command::ToggleGroupTabs(tab) => icons::group_arrow(
                    self.config.settings.ui.vertical_tabs,
                    self.group_collapsed(tab),
                ),
                Command::Reopen => icons::RESET,
                Command::Close(_) | Command::Bulk(..) => icons::CLOSE,
                _ => continue,
            };
            item.icon = Some(Glyph::Mask(icon));
        }
        items
    }

    pub fn can_cycle_bar(&self) -> bool {
        self.config.settings.terminal.history && self.strip.active() != Some(SETTINGS)
    }

    pub fn open_bar(
        &mut self,
        mode: BarMode,
        provider: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.strip.active() else {
            return;
        };
        // A plugin search does not depend on history, so it stays reachable
        // with history turned off, but only for a provider that still exists.
        let provider = provider.filter(|index| self.shells.bar_searches.get(*index).is_some());
        let mode = if self.can_cycle_bar() || (mode == BarMode::PluginSearch && provider.is_some())
        {
            mode
        } else {
            BarMode::Commands
        };
        self.commit_setting(cx);
        self.settings.focus = crate::settings::Target::Idle;
        self.tab_search.blur();
        let mut menu = Menu::at(Default::default(), Vec::new());
        menu.query = self
            .menu
            .take()
            .filter(|menu| menu.bar.is_some())
            .and_then(|menu| menu.query)
            .or_else(|| Some(TextEdit::new(String::new())));
        let mut search_on_open = false;
        match mode {
            BarMode::CommandHistory => {
                let launch = self
                    .active()
                    .filter(|tab| !tab.elevated && tab.session.is_some())
                    .map(|tab| tab.launch.clone());
                let task = launch.map(|launch| {
                    cx.spawn(async move |view, cx| {
                        let result = cx
                            .background_spawn(async move { crate::history::read(&launch) })
                            .await;
                        let _ = view.update(cx, |app, cx| {
                            if let Some(menu) = &mut app.menu {
                                menu.set_history(id, result);
                                cx.notify();
                            }
                        });
                    })
                });
                let empty = if task.is_some() {
                    Text::LoadingHistory
                } else {
                    Text::UnavailableHistory
                };
                menu.bar = Some(Bar::CommandHistory { empty, _load: task });
            }
            BarMode::DirectoryHistory => {
                let eligible = self
                    .active()
                    .is_some_and(|tab| !tab.elevated && tab.session.is_some());
                if eligible {
                    let dirs = cx.global::<crate::history::Directories>().list();
                    menu.bar = Some(Bar::DirectoryHistory {
                        empty: Text::EmptyDirectoryHistory,
                    });
                    menu.set_directory_history(id, dirs);
                } else {
                    menu.bar = Some(Bar::DirectoryHistory {
                        empty: Text::UnavailableHistory,
                    });
                }
            }
            BarMode::PluginSearch => {
                let eligible = self.active().is_some_and(|tab| tab.session.is_some());
                search_on_open = eligible;
                menu.bar = Some(Bar::Search {
                    provider: provider.unwrap_or(0),
                    id,
                    empty: if eligible {
                        Text::SearchHint
                    } else {
                        Text::SearchUnavailable
                    },
                    generation: 0,
                    _load: None,
                });
            }
            BarMode::Commands => {
                menu.options = self.commands(id, cx);
                menu.bar = Some(Bar::Commands);
                menu.filter();
            }
        }
        self.menu = Some(menu);
        if search_on_open {
            self.search_bar(cx);
        }
        w.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    /// Reruns the plugin search after the bar query changed, if the bar is
    /// showing one. Debounced by the task in the bar state: a newer keystroke
    /// replaces it and bumps the generation stale replies check against.
    pub fn bar_query_changed(&mut self, cx: &mut Context<Self>) {
        if self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.bar_mode() == Some(BarMode::PluginSearch))
        {
            self.search_bar(cx);
        }
    }

    fn search_bar(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = &mut self.menu else {
            return;
        };
        let Some(Bar::Search {
            provider,
            generation,
            ..
        }) = &mut menu.bar
        else {
            return;
        };
        let provider = *provider;
        *generation += 1;
        let generation = *generation;
        let query = menu
            .query
            .as_ref()
            .map(|edit| edit.text.clone())
            .unwrap_or_default();
        if query.trim().is_empty() {
            // filter_bar clears the stale rows for an empty query.
            menu.filter();
            return;
        }
        let Some(search) = self.shells.bar_searches.get(provider) else {
            if let Some(Bar::Search { empty, .. }) = &mut menu.bar {
                *empty = Text::SearchUnavailable;
            }
            menu.filter();
            return;
        };
        let program = match self.search_programs.get(&search.id) {
            Some(program) => program.clone(),
            None => {
                let granted: Vec<Permission> = search
                    .permissions
                    .iter()
                    .copied()
                    .filter(|permission| {
                        self.config.prefs.permission_granted(
                            &search.plugin_id,
                            permission.key(),
                            search.bundled,
                        )
                    })
                    .collect();
                let data_dir =
                    blitz_plugins::wasm::plugin_data_dir(&search.plugin_id).unwrap_or_default();
                match blitz_plugins::wasm::BarSearchProgram::compile(
                    &search.wasm,
                    &granted,
                    &search.plugin_id,
                    &data_dir,
                ) {
                    Ok(program) => {
                        self.search_programs
                            .insert(search.id.clone(), program.clone());
                        program
                    }
                    Err(_) => {
                        if let Some(Bar::Search { empty, .. }) = &mut menu.bar {
                            *empty = Text::SearchUnavailable;
                        }
                        menu.filter();
                        return;
                    }
                }
            }
        };
        let task = cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let result = cx
                .background_spawn(async move { program.search(&query) })
                .await;
            let _ = view.update(cx, |app, cx| {
                if let Some(menu) = &mut app.menu {
                    menu.set_bar_results(generation, result);
                    cx.notify();
                }
            });
        });
        if let Some(Bar::Search { _load, .. }) = &mut menu.bar {
            *_load = Some(task);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_matches_win_and_fuzzy_matches_keep_their_actions() {
        let mut menu = Menu::at(Default::default(), Vec::new());
        menu.options = vec![
            Item::new(Command::Reopen, "Reopen closed tab", ""),
            Item::new(Command::New, "New tab", ""),
            Item::new(Command::OpenSettings, "Tab", ""),
        ];
        menu.bar = Some(Bar::Commands);
        menu.filter_bar("tab");
        assert_eq!(menu.command(0), Some(Command::OpenSettings));
        menu.filter_bar("ntb");
        assert_eq!(menu.command(0), Some(Command::New));
        menu.filter_bar("missing");
        assert_eq!(menu.selected, None);
    }

    #[test]
    fn model_names_are_found_by_loose_words_with_the_closest_first() {
        let names = [
            "anthropic/claude-sonnet-5.5",
            "deepseek/deepseek-chat",
            "openai/gpt-4o-mini",
            "openai/gpt-4o",
            "qwen/qwen3-coder",
        ];
        let found = |query: &str| {
            let mut found: Vec<_> = names
                .into_iter()
                .filter_map(|name| closeness(name, query).map(|score| (score, name)))
                .collect();
            found.sort();
            found.into_iter().map(|(_, name)| name).collect::<Vec<_>>()
        };
        assert_eq!(found("gpt4o"), ["openai/gpt-4o", "openai/gpt-4o-mini"]);
        assert_eq!(found("mini gpt"), ["openai/gpt-4o-mini"]);
        assert_eq!(found("sonet"), ["anthropic/claude-sonnet-5.5"]);
        assert_eq!(found("dpsk chat"), ["deepseek/deepseek-chat"]);
        assert_eq!(found("qwen-coder"), ["qwen/qwen3-coder"]);
        assert!(found("llama").is_empty());
    }

    #[test]
    fn words_that_name_no_command_become_a_question_only_when_ai_is_on() {
        let mut menu = Menu::at(Default::default(), Vec::new());
        menu.bar = Some(Bar::Commands);
        menu.options = vec![Item::new(Command::New, "New tab", "")];
        menu.query = Some(TextEdit::new("Find big files".into()));
        menu.filter();
        assert!(menu.items.is_empty());
        menu.options
            .push(Item::new(Command::Ask(false), "Ask AI", ""));
        menu.filter();
        assert_eq!(menu.command(0), Some(Command::Ask(true)));
        assert_eq!(menu.items[0].label.as_ref(), "Ask AI: Find big files");
        menu.query = Some(TextEdit::new("new".into()));
        menu.filter();
        assert_eq!(menu.command(0), Some(Command::New));
    }

    #[test]
    fn pending_history_respects_the_query_and_original_indices() {
        let mut menu = Menu::at(Default::default(), Vec::new());
        menu.bar = Some(Bar::CommandHistory {
            empty: Text::LoadingHistory,
            _load: None,
        });
        menu.query = Some(TextEdit::new("GIT".into()));
        menu.set_history(
            TabId(3),
            Ok(vec!["pwd".into(), "cargo git".into(), "git".into()]),
        );
        assert_eq!(menu.command(0), Some(Command::Recall(TabId(3), 1)));
        assert_eq!(menu.items.len(), 2);
    }

    #[test]
    fn bar_mode_cycles_in_order() {
        assert_eq!(BarMode::Commands.next(), BarMode::CommandHistory);
        assert_eq!(BarMode::CommandHistory.next(), BarMode::DirectoryHistory);
        assert_eq!(BarMode::DirectoryHistory.next(), BarMode::Commands);
        assert_eq!(BarMode::Commands.prev(), BarMode::DirectoryHistory);
        assert_eq!(BarMode::DirectoryHistory.prev(), BarMode::CommandHistory);
        assert_eq!(BarMode::CommandHistory.prev(), BarMode::Commands);
        // A plugin search is entered from Commands and Tab leaves it there.
        assert_eq!(BarMode::PluginSearch.next(), BarMode::Commands);
        assert_eq!(BarMode::PluginSearch.prev(), BarMode::Commands);
    }

    #[test]
    fn plugin_search_results_keep_the_plugins_order_and_folder_flags() {
        let mut menu = Menu::at(Default::default(), Vec::new());
        menu.bar = Some(Bar::Search {
            provider: 0,
            id: TabId(4),
            empty: Text::SearchHint,
            generation: 1,
            _load: None,
        });
        menu.query = Some(TextEdit::new("rust".into()));
        // Paths that could never match "rust" as a subsequence stay: the
        // plugin ranked them, the local filter must not second-guess it.
        menu.set_bar_results(
            1,
            Ok(vec![
                blitz_plugins::wasm::BarHit {
                    path: r"C:\zzz\a.txt".into(),
                    folder: false,
                },
                blitz_plugins::wasm::BarHit {
                    path: r"D:\code".into(),
                    folder: true,
                },
            ]),
        );
        assert_eq!(menu.items.len(), 2);
        assert_eq!(
            menu.command(0),
            Some(Command::RecallPath(TabId(4), 0, false))
        );
        assert_eq!(
            menu.command(1),
            Some(Command::RecallPath(TabId(4), 1, true))
        );
        assert_eq!(menu.bar_search_provider(), Some(0));
        // A reply for a superseded keystroke changes nothing.
        menu.set_bar_results(
            0,
            Ok(vec![blitz_plugins::wasm::BarHit {
                path: r"C:\stale.txt".into(),
                folder: false,
            }]),
        );
        assert_eq!(menu.items.len(), 2);
        // Clearing the query drops the rows and shows the hint again.
        menu.query = Some(TextEdit::new(String::new()));
        menu.filter();
        assert!(menu.items.is_empty());
        assert_eq!(menu.empty_label(), Text::SearchHint);
    }

    #[test]
    fn plugin_search_failures_are_reported_as_unavailable() {
        let mut menu = Menu::at(Default::default(), Vec::new());
        menu.bar = Some(Bar::Search {
            provider: 0,
            id: TabId(4),
            empty: Text::SearchHint,
            generation: 2,
            _load: None,
        });
        menu.query = Some(TextEdit::new("x".into()));
        menu.set_bar_results(
            2,
            Err(blitz_plugins::wasm::WasmError::Load("no module".into())),
        );
        assert_eq!(menu.empty_label(), Text::SearchUnavailable);
        assert!(menu.items.is_empty());
    }
}
