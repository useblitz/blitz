//! A searchable projection of the current window's menus. Reuse action eligibility,
//! localized labels, shortcut hints and the normal confirmation path.
use super::{Blitz, Command, Context, Glyph, Item, Menu, Text, Window, settings_item};
use crate::{SETTINGS, TabId, TextEdit, ui::icons};
use blitz_core::panes::Side;
use gpui::{AppContext, Task};
use std::io;

pub(crate) enum Bar {
    Commands,
    History {
        empty: Text,
        // Closing the bar drops the task, so late results can't populate a new picker.
        _load: Option<Task<()>>,
    },
}

pub(super) const SHORTCUT: &str = if cfg!(target_os = "macos") {
    "Cmd+K"
} else {
    "Ctrl+Shift+K"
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

impl Menu {
    pub fn history(&self) -> bool {
        matches!(self.bar, Some(Bar::History { .. }))
    }

    pub fn empty_label(&self) -> Text {
        if let Some(Bar::History { empty, .. }) = &self.bar
            && self.options.is_empty()
        {
            return *empty;
        }
        Text::NoMatches
    }

    pub(super) fn filter_bar(&mut self, query: &str) {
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
        self.selected = (!self.items.is_empty()).then_some(0);
    }

    fn set_history(&mut self, id: TabId, result: io::Result<Vec<String>>) {
        let Some(Bar::History { empty, .. }) = &mut self.bar else {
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
            let pane = self.terminal_menu(Default::default(), cx);
            items.extend(pane.items.into_iter().filter(|row| {
                row.enabled
                    && matches!(
                        row.command,
                        Command::Copy | Command::Paste | Command::Split(_) | Command::Zoom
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

    pub fn open_bar(&mut self, history: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.strip.active() else {
            return;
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
        if history && id != SETTINGS {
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
            menu.bar = Some(Bar::History { empty, _load: task });
        } else {
            menu.options = self.commands(id, cx);
            menu.bar = Some(Bar::Commands);
            menu.filter();
        }
        self.menu = Some(menu);
        w.notify_text_input_changed(&self.focus);
        cx.notify();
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
    fn pending_history_respects_the_query_and_original_indices() {
        let mut menu = Menu::at(Default::default(), Vec::new());
        menu.bar = Some(Bar::History {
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
}
