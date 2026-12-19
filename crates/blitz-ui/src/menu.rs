mod bar;
use super::{Action, Blitz, Context, Pixels, Point, TabId, Window};
use crate::i18n::{Language, Text};
pub(crate) use bar::BarMode;
use gpui::{Image, SharedString};
use std::{borrow::Cow, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    OpenBar,
    Recall(TabId, usize),
    RecallDirectory(TabId, usize),
    /// Switches the Command Bar to a plugin's search (an index into the catalog).
    BarSearch(usize),
    /// Inserts an `open` (file) or `cd` (folder) command for a bar-search hit.
    RecallPath(TabId, usize, bool),
    /// Opens Ask AI, with the Command Bar's text as the question if set.
    Ask(bool),
    SearchScope(bool),
    FindOption(usize),
    New,
    /// Starts one shell as administrator, without changing the chosen shell.
    NewAdmin,
    ToggleOptions,
    /// Chooses the shell for new tabs: an index into the catalog, or the system default.
    Shell(Option<usize>),
    /// Starts new tabs in the focused tab's working directory when known.
    CurrentDirectory,
    Duplicate(TabId),
    Rename(TabId),
    Pin(TabId),
    Restart,
    /// Installs the downloaded update and restarts.
    InstallUpdate,
    /// Looks for a newer release now, ahead of the automatic schedule.
    CheckForUpdates,
    DetachAll,
    Tint(TabId, bool, Option<u8>),
    ToggleGroup,
    Close(TabId),
    Bulk(TabId, Span),
    Reopen,
    Copy,
    Paste,
    OpenSettings,
    OpenPlugins,
    /// Opens a custom non-terminal tab contributed by an enabled WASM plugin.
    OpenPluginTab(usize),
    SettingsFile,
    Setting(crate::settings::Field, usize),
    /// Chooses one value of a plugin setting: plugin index, setting index, choice index.
    PluginSetting(usize, usize, usize),
    Category(usize),
    /// Splits the focused pane toward a side.
    Split(Side),
    /// Shows a tab beside the focused pane.
    Join(TabId),
    /// Takes a pane out of its split.
    Unsplit(TabId),
    ToggleGroupTabs(TabId),
    /// Maximizes the focused pane, or restores its split.
    Zoom,
}

use blitz_core::panes::Side;

/// Which tabs a bulk close takes, relative to the tab whose menu it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Span {
    Left,
    Right,
    Others,
}

/// A row's leading mark.
#[derive(Clone)]
pub(super) enum Glyph {
    /// A Radix icon, tinted like the text.
    Mask(&'static [u8]),
    /// A Radix-style SVG icon loaded from a plugin (bundled or installed on disk).
    MaskOwned(Cow<'static, [u8]>),
    /// A shell's own logo, in its own colors.
    Logo(Arc<Image>),
    Swatch(u8),
}

#[derive(Clone)]
pub(super) struct Item {
    pub label: SharedString,
    pub section: Option<&'static str>,
    /// The hint at the row's end: a shortcut, or a line number.
    pub shortcut: SharedString,
    pub icon: Option<Glyph>,
    pub enabled: bool,
    pub separator_before: bool,
    pub danger: bool,
    /// A radio row: the check replaces the shortcut.
    pub checked: bool,
    /// A switch row: the switch replaces the shortcut and shows `checked` as its position.
    pub toggle: bool,
    /// Choosing the row leaves the menu open.
    pub keep_open: bool,
    command: Command,
}

/// Terminal defaults of the operating systems, grouped under one heading with full names.
const OS_THEMES: [&str; 3] = ["Campbell", "Ubuntu", "macOS Basic"];

fn theme_section(label: &str) -> Option<&'static str> {
    if OS_THEMES.contains(&label) {
        return Some("OS");
    }
    [
        "Atom",
        "Blitz",
        "Claude Code",
        "DeepSeek Harness",
        "JetBrains",
        "Mistral Vibe",
        "Neovim",
        "Sublime",
        "TextMate",
        "Vim",
        "VS Code",
        "Xcode",
        "Zed",
    ]
    .into_iter()
    .find(|&source| {
        label
            .strip_prefix(source)
            .is_some_and(|s| s.starts_with(' '))
    })
}

impl Item {
    fn new(
        command: Command,
        label: impl Into<SharedString>,
        shortcut: impl Into<SharedString>,
    ) -> Self {
        Self {
            label: label.into(),
            section: None,
            shortcut: shortcut.into(),
            icon: None,
            enabled: true,
            separator_before: false,
            danger: matches!(command, Command::Close(_) | Command::Bulk(..)),
            checked: false,
            toggle: false,
            keep_open: matches!(
                command,
                Command::Shell(_)
                    | Command::ToggleOptions
                    | Command::ToggleGroup
                    | Command::CurrentDirectory
            ),
            command,
        }
    }
    // Keep the full label searchable even when the heading supplies the source.
    pub fn row_label(&self) -> SharedString {
        match self.section {
            Some(source) if source != "Blitz" => self
                .label
                .strip_prefix(source)
                .and_then(|name| name.strip_prefix(' '))
                .map_or_else(|| self.label.clone(), |name| name.to_owned().into()),
            _ => self.label.clone(),
        }
    }

    pub fn section_index(&self) -> usize {
        usize::from(matches!(
            self.command,
            Command::ToggleGroup | Command::Tint(_, true, _)
        ))
    }
    pub fn choice(&self) -> bool {
        matches!(self.command, Command::Shell(_) | Command::Tint(..))
    }
    pub fn trigger(&self) -> bool {
        matches!(self.command, Command::ToggleOptions | Command::ToggleGroup)
    }

    fn icon(mut self, icon: Glyph) -> Self {
        self.icon = Some(icon);
        self
    }
    fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    fn group(mut self) -> Self {
        self.separator_before = true;
        self
    }
    fn toggle(mut self) -> Self {
        self.toggle = true;
        self
    }
}

/// Text the Type Tester starts with: a pangram, then the shapes that tell monospace fonts apart.
pub(super) const SPECIMEN: &str =
    "Sphinx of black quartz, judge my vow.\n0O 1lI 5S 8B {} [] () => != <= ~/.config";

/// The font menu's Type Tester: a disclosure under the choices that opens to editable text set
/// in the chosen font. Choosing a font keeps the menu open, so each choice can be tried here.
pub(super) struct Tester {
    pub edit: crate::TextEdit,
    pub open: bool,
    /// Keys go to the specimen instead of the menu's search.
    pub typing: bool,
}

pub(super) struct Menu {
    pub tester: Option<Tester>,
    pub bar: Option<bar::Bar>,
    pub query: Option<crate::TextEdit>,
    options: Vec<Item>,
    pub position: Point<Pixels>,
    pub items: Vec<Item>,
    pub selected: Option<usize>,
    /// The new-tab popover, which belongs to the split button rather than the pointer.
    pub popover: bool,
    /// The top-left Blitz logo menu popover.
    pub app_menu: bool,
    pub expanded: Option<usize>,
    /// Rows are sentences rather than commands, so the panel may grow wider.
    pub wide: bool,
}

impl Menu {
    pub fn search_options(&self) -> bool {
        self.items
            .first()
            .is_some_and(|item| matches!(item.command, Command::SearchScope(_)))
    }

    pub fn setting_choices(&self) -> bool {
        (self.query.is_some() && self.bar.is_none())
            || self.items.first().is_some_and(|item| {
                matches!(
                    item.command,
                    Command::Setting(..) | Command::PluginSetting(..) | Command::Category(_)
                )
            })
    }

    pub fn theme_combobox(&self) -> bool {
        self.options.first().is_some_and(|item| {
            matches!(
                item.command,
                Command::Setting(crate::settings::Field::Theme, _)
            )
        })
    }

    pub fn categories(position: Point<Pixels>, current: usize, language: &Language) -> Self {
        let items = crate::settings::GROUPS
            .iter()
            .enumerate()
            .map(|(i, &group)| {
                let mut item = Item::new(Command::Category(i), language.text(group), "");
                item.checked = i == current;
                item
            })
            .collect();
        Self::select(position, items)
    }

    fn select(position: Point<Pixels>, items: Vec<Item>) -> Self {
        let mut menu = Self::at(position, items);
        if menu.items.len() > 5 {
            menu.query = Some(crate::TextEdit::new(String::new()));
            menu.options = menu.items.clone();
        }
        menu.select_match();
        menu
    }

    fn select_match(&mut self) {
        self.selected = self
            .items
            .iter()
            .position(|item| item.checked)
            .or_else(|| (!self.items.is_empty()).then_some(0));
    }

    /// Whether keys go to the Type Tester.
    pub fn typing(&self) -> bool {
        self.tester.as_ref().is_some_and(|tester| tester.typing)
    }

    /// Opens or closes the Type Tester. Closing it gives the keys back to the search.
    pub fn toggle_tester(&mut self) {
        if let Some(tester) = &mut self.tester {
            tester.open = !tester.open;
            tester.typing = tester.open;
        }
    }

    /// Moves the check to a chosen setting, for menus that stay open after a choice.
    fn check(&mut self, command: Command) {
        let Command::Setting(field, _) = command else {
            return;
        };
        for item in self.items.iter_mut().chain(self.options.iter_mut()) {
            if let Command::Setting(f, _) = item.command
                && f == field
            {
                item.checked = item.command == command;
            }
        }
    }

    pub fn filter(&mut self) {
        // Typing into the Type Tester leaves the search and its results alone.
        if self.typing() {
            return;
        }
        let Some(query) = &self.query else { return };
        let needle = query.text.trim().to_lowercase();
        if self.bar.is_some() {
            self.filter_bar(&needle);
            return;
        }
        if needle.is_empty() {
            self.items = self.options.clone();
            self.select_match();
            return;
        }
        let mut matches: Vec<_> = self
            .options
            .iter()
            .filter_map(|item| bar::closeness(&item.label, &needle).map(|score| (score, item)))
            .collect();
        // Sections keep their order and headings, with the closest names first in each.
        matches.sort_by_key(|(score, item)| (item.section, *score));
        self.selected = (0..matches.len()).min_by_key(|&i| matches[i].0);
        self.items = matches.into_iter().map(|(_, item)| item.clone()).collect();
    }

    fn at(position: Point<Pixels>, items: Vec<Item>) -> Self {
        Self {
            tester: None,
            bar: None,
            query: None,
            options: Vec::new(),
            position,
            items,
            selected: None,
            popover: false,
            app_menu: false,
            expanded: None,
            wide: false,
        }
    }

    pub fn toggle_section(&mut self, index: usize) {
        self.expanded = (self.expanded != Some(index)).then_some(index);
        self.selected = self
            .items
            .iter()
            .position(|row| row.trigger() && row.section_index() == index);
    }

    pub fn set_current_directory(&mut self, checked: bool) {
        if let Some(item) = self
            .items
            .iter_mut()
            .find(|item| item.command == Command::CurrentDirectory)
        {
            item.checked = checked;
        }
    }

    fn select_shell(&mut self, command: Command) {
        for item in self.items.iter_mut().filter(|item| item.choice()) {
            item.checked = item.command == command;
        }
        if let Some(chosen) = self.items.iter().find(|item| item.checked).cloned()
            && let Some(trigger) = self.items.iter_mut().find(|item| item.trigger())
        {
            trigger.label = chosen.label;
            trigger.icon = chosen.icon;
        }
        self.expanded = None;
        self.selected = self.items.iter().position(Item::trigger);
    }

    pub fn hover(&mut self, i: usize) {
        self.selected = self.command(i).map(|_| i);
    }
    pub fn command(&self, i: usize) -> Option<Command> {
        self.items
            .get(i)
            .filter(|item| {
                item.enabled && (!item.choice() || self.expanded == Some(item.section_index()))
            })
            .map(|item| item.command)
    }
    pub fn navigate(&mut self, back: bool, reset: bool) {
        let n = self.items.len();
        if n == 0 {
            return;
        }
        if reset {
            self.selected = None;
        }
        let mut i = self.selected.unwrap_or(if back { 0 } else { n - 1 });
        for _ in 0..n {
            i = if back { (i + n - 1) % n } else { (i + 1) % n };
            if self.command(i).is_some() {
                self.selected = Some(i);
                return;
            }
        }
    }
}

/// Element's last new-tab row, with Windows Terminal's shortcut.
fn settings_item(label: SharedString) -> Item {
    let shortcut = if cfg!(target_os = "macos") {
        "Cmd+,"
    } else {
        "Ctrl+,"
    };
    Item::new(Command::OpenSettings, label, shortcut)
        .icon(Glyph::Mask(super::ui::icons::GEAR))
        .group()
}

/// The administrator shell row, offered where the platform can elevate at all.
fn admin_item(label: SharedString, supported: bool, prompting: bool) -> Option<Item> {
    supported.then(|| {
        Item::new(Command::NewAdmin, label, "")
            .icon(Glyph::Mask(super::ui::icons::SHIELD))
            .enabled(!prompting)
    })
}

/// Decodes a plugin logo once, so the menu reuses one image instead of re-decoding it.
pub(super) fn logo(icon: blitz_plugins::Icon) -> Arc<Image> {
    let format = match icon.format {
        blitz_plugins::IconFormat::Svg => gpui::ImageFormat::Svg,
        blitz_plugins::IconFormat::Png => gpui::ImageFormat::Png,
    };
    Arc::new(Image::from_bytes(format, icon.bytes.to_vec()))
}

fn targets(order: &[TabId], id: TabId, side: Span, pinned: usize) -> Vec<TabId> {
    let Some(at) = order.iter().position(|&x| x == id) else {
        return Vec::new();
    };
    order
        .iter()
        .enumerate()
        .skip(pinned)
        .filter_map(|(i, &other)| {
            match side {
                Span::Left => i < at,
                Span::Right => i > at,
                Span::Others => i != at,
            }
            .then_some(other)
        })
        .collect()
}

impl Blitz {
    fn targets(&self, id: TabId, side: Span) -> Vec<TabId> {
        targets(self.strip.order(), id, side, self.pinned_count())
    }

    pub fn search_menu(&self, position: Point<Pixels>) -> Menu {
        let mut items = Vec::new();
        for (output, label) in [(true, Text::OutputScope), (false, Text::TabScope)] {
            let mut item = Item::new(Command::SearchScope(output), self.tr(label), "")
                .enabled(!output || self.active().is_some());
            item.checked = self.find.output == output;
            items.push(item);
        }
        if self.find.output {
            for (i, label) in [Text::FindCase, Text::FindWord, Text::FindRegex]
                .into_iter()
                .enumerate()
            {
                let mut item = Item::new(Command::FindOption(i), self.tr(label), "").toggle();
                item.checked = self.find.options[i];
                items.push(item);
            }
        }
        Menu::at(position, items)
    }
    pub fn tab_menu(&self, id: TabId, position: Point<Pixels>) -> Menu {
        use Command::*;
        let bulk = |side, label: SharedString| {
            Item::new(Bulk(id, side), label, "").enabled(!self.targets(id, side).is_empty())
        };
        if id == crate::SETTINGS || self.plugin_tabs.contains_key(&id) {
            let mut items = vec![Item::new(New, self.tr(Text::NewTab), "Ctrl+Shift+T")];
            if id == crate::SETTINGS {
                items.push(
                    Item::new(SettingsFile, self.tr(Text::OpenSettingsFile), "")
                        .enabled(self.config.settings_path.is_some()),
                );
            }
            items.extend([
                Item::new(Close(id), self.tr(Text::CloseTab), "Ctrl+Shift+W").group(),
                bulk(Span::Others, self.tr(Text::CloseOtherTabs)),
                bulk(Span::Left, self.tr(Text::CloseTabsLeft)),
                bulk(Span::Right, self.tr(Text::CloseTabsRight)),
            ]);
            return Menu::at(position, items);
        }
        let pin = if self.live[&id].pinned {
            self.tr(Text::UnpinTab)
        } else {
            self.tr(Text::PinTab)
        };
        let mut items = vec![
            Item::new(New, self.tr(Text::NewTab), "Ctrl+Shift+T"),
            Item::new(Duplicate(id), self.tr(Text::DuplicateTab), ""),
        ];
        // A tab out of view can join the split on screen; a pane can leave its split.
        if self.panes.grouped(id) {
            items.push(Item::new(
                ToggleGroupTabs(id),
                self.tr(if self.group_collapsed(id) {
                    Text::ExpandGroup
                } else {
                    Text::CollapseGroup
                }),
                if cfg!(target_os = "macos") {
                    "Cmd+Shift+G"
                } else {
                    "Ctrl+Shift+G"
                },
            ));
            items.push(Item::new(Unsplit(id), self.tr(Text::MoveOutOfSplit), ""));
        }
        if !self.visible().contains(&id) && self.active().is_some() {
            items.push(Item::new(Join(id), self.tr(Text::SplitWithCurrentTab), ""));
        }
        items.extend([
            Item::new(Rename(id), self.tr(Text::RenameTab), "F2").group(),
            Item::new(Pin(id), pin, ""),
            Item::new(Reopen, self.tr(Text::ReopenClosedTab), "Ctrl+Shift+R")
                .enabled(!self.closed.is_empty()),
            Item::new(Close(id), self.tr(Text::CloseTab), "Ctrl+Shift+W").group(),
            bulk(Span::Others, self.tr(Text::CloseOtherTabs)),
            bulk(Span::Left, self.tr(Text::CloseTabsLeft)),
            bulk(Span::Right, self.tr(Text::CloseTabsRight)),
        ]);
        let tab = &self.live[&id];
        for group in [true, false] {
            if group && !self.panes.grouped(id) {
                continue;
            }
            let (action, label, current) = if group {
                (ToggleGroup, Text::SplitColor, tab.group_tint)
            } else {
                (ToggleOptions, Text::TabColor, tab.tint)
            };
            let mut trigger = Item::new(action, self.tr(label), "");
            trigger.separator_before = group || !self.panes.grouped(id);
            trigger.icon = current.map(Glyph::Swatch);
            items.push(trigger);
            for (slot, label) in [
                (None, Text::ColorDefault),
                (Some(1), Text::ColorRed),
                (Some(3), Text::ColorYellow),
                (Some(2), Text::ColorGreen),
                (Some(6), Text::ColorCyan),
                (Some(4), Text::ColorBlue),
                (Some(5), Text::ColorMagenta),
            ] {
                let mut row = Item::new(Tint(id, group, slot), self.tr(label), "");
                row.icon = slot.map(Glyph::Swatch);
                row.checked = current == slot;
                items.push(row);
            }
        }
        Menu::at(position, items)
    }

    /// The top-left Blitz application menu: Settings, Plugins, checking for updates,
    /// Restart, and Detach. A ready update takes the check row over.
    pub fn app_menu(&self, position: Point<Pixels>, cx: &Context<Self>) -> Menu {
        use super::ui::icons;
        let shortcut = if cfg!(target_os = "macos") {
            "Cmd+,"
        } else {
            "Ctrl+,"
        };
        let updater = cx.global::<crate::update::Updater>();
        let check = match updater.phase() {
            crate::update::Phase::Ready { .. } => {
                Item::new(Command::InstallUpdate, self.tr(Text::UpdateReady), "")
                    .icon(Glyph::Mask(icons::UPDATE))
            }
            phase => Item::new(Command::CheckForUpdates, self.tr(Text::CheckForUpdates), "")
                .icon(Glyph::Mask(icons::UPDATE))
                .enabled(!matches!(
                    phase,
                    crate::update::Phase::Checking | crate::update::Phase::Downloading { .. }
                )),
        };
        let items = vec![
            Item::new(Command::OpenSettings, self.tr(Text::Settings), shortcut)
                .icon(Glyph::Mask(icons::GEAR)),
            Item::new(Command::OpenPlugins, self.tr(Text::GroupPlugins), "")
                .icon(Glyph::Mask(icons::PLUGINS)),
            check.group(),
            Item::new(Command::Restart, self.tr(Text::Restart), ""),
            Item::new(Command::DetachAll, self.tr(Text::DetachAll), ""),
        ];
        let mut menu = Menu::at(position, items);
        menu.app_menu = true;
        menu
    }

    /// The split button's popover, after Element's new-tab menu: a new tab, then the shells to
    /// start new tabs with. From the keyboard, focus starts on the chosen shell.
    pub fn new_tab_menu(&self, position: Point<Pixels>, keyboard: bool) -> Menu {
        use super::ui::icons;
        let mut items = vec![
            Item::new(Command::New, self.tr(Text::NewTab), "Ctrl+Shift+T")
                .icon(Glyph::Mask(icons::ADD)),
        ];
        if let Some(item) = admin_item(
            self.tr(Text::NewAdminShell),
            crate::elevate::method().is_some(),
            self.prompting.is_some(),
        ) {
            items.push(item);
        }
        if !self.shells.shells.is_empty() {
            items.push(Item::new(Command::ToggleOptions, "", "").group());
            items.push(
                Item::new(Command::Shell(None), self.tr(Text::SystemDefault), "")
                    .icon(Glyph::Mask(icons::TERMINAL)),
            );
            for (i, shell) in self.shells.shells.iter().enumerate() {
                let glyph = self.logos[i]
                    .clone()
                    .map_or(Glyph::Mask(icons::TERMINAL), Glyph::Logo);
                let item = Item::new(Command::Shell(Some(i)), shell.name.clone(), "").icon(glyph);
                items.push(item);
            }
        }
        let mut first_plugin_tab = true;
        for (i, tab) in self.shells.tabs.iter().enumerate() {
            if !self.plugin_tab_available(tab) {
                continue;
            }
            let glyph = match &tab.icon {
                Some(ic) if ic.format == blitz_plugins::IconFormat::Svg => {
                    Glyph::MaskOwned(ic.bytes.clone())
                }
                Some(ic) => Glyph::Logo(Arc::new(Image::from_bytes(
                    gpui::ImageFormat::Png,
                    ic.bytes.to_vec(),
                ))),
                None => Glyph::Mask(icons::PLUGINS),
            };
            let mut item = Item::new(Command::OpenPluginTab(i), tab.name.clone(), "").icon(glyph);
            if first_plugin_tab {
                item = item.group();
                first_plugin_tab = false;
            }
            items.push(item);
        }
        let mut directory = Item::new(
            Command::CurrentDirectory,
            self.tr(Text::OpenInCurrentPath),
            "",
        )
        .group()
        .toggle();
        directory.checked = self.config.prefs.current_directory;
        items.push(directory);
        items.push(
            Item::new(Command::OpenBar, self.tr(Text::CommandBar), bar::SHORTCUT)
                .icon(Glyph::Mask(icons::CODE))
                .group(),
        );
        items.push(settings_item(self.tr(Text::Settings)));
        let mut menu = Menu::at(position, items);
        menu.popover = true;
        menu.select_shell(Command::Shell(self.shell));
        if !keyboard {
            menu.selected = None;
        } else if menu.selected.is_none() {
            menu.selected = Some(0);
        }
        menu
    }

    pub fn choices(&self, field: crate::settings::Field, position: Point<Pixels>) -> Menu {
        let current = self.settings.value(field, &self.config.settings);
        let font = field == crate::settings::Field::Font;
        let options = field.options(self);
        let count = options.len();
        let mut items: Vec<_> = options
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                let checked = current == label;
                let mut item =
                    Item::new(Command::Setting(field, i), field.display(&label, self), "");
                item.checked = checked;
                // A font stays open to be tried in the Type Tester. "Custom font…" closes the
                // menu to type a name.
                item.keep_open = font && i + 1 < count;
                if field == crate::settings::Field::Theme {
                    item.section = theme_section(&label);
                }
                item
            })
            .collect();
        items.sort_by_key(|item| item.section);
        let mut menu = Menu::select(position, items);
        if font {
            menu.tester = Some(Tester {
                edit: crate::TextEdit::new(SPECIMEN.to_owned()),
                open: false,
                typing: false,
            });
        }
        menu
    }

    /// The checked menu for one plugin choice setting, anchored like the settings choices.
    pub fn plugin_choices(
        &self,
        plugin_index: usize,
        setting_index: usize,
        plugin: &blitz_plugins::PluginInfo,
        setting: &blitz_plugins::SettingSpec,
        position: Point<Pixels>,
    ) -> Menu {
        let current = self.plugin_setting_value(&plugin.id, setting);
        let items = setting
            .choices
            .iter()
            .enumerate()
            .map(|(i, choice)| {
                let mut item = Item::new(
                    Command::PluginSetting(plugin_index, setting_index, i),
                    choice.label.clone(),
                    "",
                );
                item.checked = choice.value == current;
                item
            })
            .collect();
        Menu::select(position, items)
    }

    /// The ready update: which version and what a restart does to running shells, then the
    /// restart itself. Nothing while no update is ready.
    pub fn update_menu(&self, position: Point<Pixels>, cx: &Context<Self>) -> Option<Menu> {
        use super::ui::icons;
        let updater = cx.global::<crate::update::Updater>();
        let crate::update::Phase::Ready {
            version,
            keeps_shells,
        } = updater.phase()
        else {
            return None;
        };
        let about = if keeps_shells {
            Text::UpdateReadyAbout
        } else {
            Text::UpdateEndsShells
        };
        let mut restart = Item::new(Command::InstallUpdate, self.tr(Text::UpdateReady), "")
            .icon(Glyph::Mask(icons::UPDATE));
        restart.danger = !keeps_shells;
        let mut items = vec![
            Item::new(
                Command::InstallUpdate,
                self.format(about, &[("version", &version)]),
                "",
            )
            .enabled(false),
        ];
        if let Some(error) = updater.error() {
            items.push(
                Item::new(
                    Command::InstallUpdate,
                    self.format(Text::UpdateFailed, &[("error", &error)]),
                    "",
                )
                .icon(Glyph::Mask(icons::ALERT))
                .enabled(false),
            );
        }
        items.push(restart.group());
        let mut menu = Menu::at(position, items);
        menu.wide = true;
        Some(menu)
    }

    /// Warning details retain a direct route to the file for syntax and unknown key errors.
    pub fn settings_menu(&self, position: Point<Pixels>) -> Menu {
        use super::ui::icons;
        let alert = || Glyph::Mask(icons::ALERT);
        let error = self.config_error();
        let problems = self.problems();
        let mut items: Vec<Item> = error
            .iter()
            .map(|error| {
                Item::new(
                    Command::SettingsFile,
                    self.format(Text::NotApplied, &[("error", error)]),
                    "",
                )
            })
            .chain(problems.iter().map(|problem| {
                let line = problem
                    .line
                    .map(|n| {
                        let n = n.to_string();
                        self.format(Text::Line, &[("line", &n)])
                    })
                    .unwrap_or_default();
                let message = format!("{} {}", problem.key, self.notice(problem));
                Item::new(Command::SettingsFile, message, line)
            }))
            .map(|item| item.icon(alert()))
            .collect();
        items.push(settings_item(self.tr(Text::Settings)));
        let mut menu = Menu::at(position, items);
        menu.wide = true;
        menu
    }

    pub fn terminal_menu(&self, position: Point<Pixels>, cx: &mut Context<Self>) -> Menu {
        let frame = self.frame();
        let paste =
            frame.error.is_none() && cx.read_from_clipboard().and_then(|c| c.text()).is_some();
        let mac = cfg!(target_os = "macos");
        let keys = |other: &'static str, macos: &'static str| if mac { macos } else { other };
        let split = self.strip.active().is_some_and(|id| self.panes.grouped(id));
        let zoomed = self
            .strip
            .active()
            .is_some_and(|id| self.panes.zoomed(id) == Some(id));
        let mut items = vec![
            Item::new(Command::Copy, self.tr(Text::Copy), "Ctrl+Shift+C").enabled(
                self.selection()
                    .is_some_and(|s| s.text(&self.frame()).is_some()),
            ),
            Item::new(Command::Paste, self.tr(Text::Paste), "Ctrl+Shift+V").enabled(paste),
        ];
        if self.can_ask() {
            let selected = self.selection().is_some_and(|s| s.range().is_some());
            let label = self.tr(if selected {
                Text::AskAiSelection
            } else {
                Text::AskAi
            });
            items.push(Item::new(Command::Ask(false), label, crate::ai::SHORTCUT));
        }
        items.extend([
            Item::new(
                Command::Split(Side::Right),
                self.tr(Text::SplitRight),
                keys("Alt+Shift+R", "Cmd+D"),
            )
            .group(),
            Item::new(
                Command::Split(Side::Down),
                self.tr(Text::SplitDown),
                keys("Alt+Shift+B", "Cmd+Shift+D"),
            ),
        ]);
        if let (true, Some(id)) = (split, self.strip.active()) {
            let zoom = if zoomed {
                self.tr(Text::RestorePanes)
            } else {
                self.tr(Text::MaximizePane)
            };
            items.push(Item::new(
                Command::Zoom,
                zoom,
                keys("Ctrl+Shift+Enter", "Cmd+Shift+Enter"),
            ));
            items.push(Item::new(
                Command::Unsplit(id),
                self.tr(Text::MoveOutOfSplit),
                "",
            ));
            items.push(
                Item::new(Command::Close(id), self.tr(Text::ClosePane), "Ctrl+Shift+W").group(),
            );
        } else {
            items.push(Item::new(Command::New, self.tr(Text::NewTab), "Ctrl+Shift+T").group());
        }
        Menu::at(position, items)
    }

    pub fn execute(&mut self, command: Command, w: &mut Window, cx: &mut Context<Self>) {
        use Command::*;
        if self.gated() && !matches!(command, Setting(..)) {
            return;
        }
        match command {
            OpenBar => self.dispatch(Action::CommandBar(BarMode::Commands), w, cx),
            Recall(id, index) => {
                if let Some(menu) = self.menu.take()
                    && self.strip.active() == Some(id)
                    && let Some(item) = menu.options.get(index)
                    && item.command == command
                {
                    self.paste_text(&item.label);
                }
            }
            BarSearch(index) => {
                self.dispatch(Action::BarSearch(index), w, cx);
            }
            RecallPath(id, index, folder) => {
                if let Some(menu) = self.menu.take()
                    && self.strip.active() == Some(id)
                    && let Some(item) = menu.options.get(index)
                    && item.command == command
                    && let Some(tab) = self.live.get(&id)
                {
                    let cmd = if folder {
                        crate::history::cd_command(&tab.launch, &item.label)
                    } else {
                        crate::history::open_command(&tab.launch, &item.label)
                    };
                    self.paste_text(&cmd);
                }
            }
            RecallDirectory(id, index) => {
                if let Some(menu) = self.menu.take()
                    && self.strip.active() == Some(id)
                    && let Some(item) = menu.options.get(index)
                    && item.command == command
                    && let Some(tab) = self.live.get(&id)
                {
                    let cmd = crate::history::cd_command(&tab.launch, &item.label);
                    self.paste_text(&cmd);
                }
            }
            Ask(typed) => {
                let question = typed
                    .then(|| self.menu.take().and_then(|menu| menu.query))
                    .flatten()
                    .map(|query| query.text.trim().to_owned());
                self.dispatch(Action::Ask(question), w, cx);
            }
            SearchScope(output) => self.dispatch(
                if output {
                    Action::SearchOutput
                } else {
                    Action::SearchTabs
                },
                w,
                cx,
            ),
            FindOption(i) => {
                self.find.options[i] ^= true;
                self.tab_search.focus();
                w.notify_text_input_changed(&self.focus);
            }
            New => self.dispatch(Action::New, w, cx),
            NewAdmin => self.dispatch(Action::NewAdmin, w, cx),
            Restart => {
                self.persist();
                cx.restart();
            }
            // Every window takes part, so this one must not be mid-update.
            InstallUpdate => cx.defer(crate::update::restart),
            CheckForUpdates => {
                // Show the outcome even when there is no download to put in the ribbon.
                cx.global::<crate::update::Updater>().check_now();
                self.finish_rename();
                self.composition.clear();
                self.settings.select_group(crate::settings::UPDATES_GROUP);
                self.settings.scroll.scroll_to_item(0);
                self.select(crate::SETTINGS);
                self.settings.focus = crate::settings::Target::Idle;
            }
            DetachAll => {
                self.persist();
                cx.quit();
            }
            Tint(id, group, slot) => {
                if group {
                    self.assign_group_tint(id, slot);
                } else if let Some(tab) = self.live.get_mut(&id) {
                    tab.tint = slot;
                }
                self.persist();
            }
            ToggleOptions | ToggleGroup => {
                if let Some(menu) = &mut self.menu {
                    menu.toggle_section(usize::from(command == ToggleGroup));
                }
            }
            Shell(choice) => {
                self.choose_shell(choice, cx);
                if let Some(menu) = &mut self.menu {
                    menu.select_shell(command);
                }
            }
            CurrentDirectory => {
                let checked = !self.config.prefs.current_directory;
                self.config.prefs.current_directory = checked;
                self.config.save_prefs(cx);
                if let Some(menu) = &mut self.menu {
                    menu.set_current_directory(checked);
                }
            }
            OpenSettings => {
                self.settings.setup = None;
                self.finish_rename();
                self.composition.clear();
                self.select(crate::SETTINGS);
                self.settings.focus = crate::settings::Target::Idle;
            }
            OpenPlugins => {
                self.finish_rename();
                self.composition.clear();
                self.settings.select_group(crate::settings::PLUGINS_GROUP);
                self.select(crate::SETTINGS);
                self.settings.focus = crate::settings::Target::Idle;
            }
            OpenPluginTab(index) => self.open_plugin_tab(index, w, cx),
            SettingsFile => self.open_settings_file(cx),
            Setting(field, index) => {
                self.choose_setting(field, index, cx);
                if let Some(menu) = &mut self.menu {
                    menu.check(command);
                }
            }
            PluginSetting(plugin_index, setting_index, choice_index) => {
                self.choose_plugin_setting(plugin_index, setting_index, choice_index, cx);
            }
            Category(group) => self.settings.select_group(group),
            Rename(id) => self.dispatch(Action::Rename(id), w, cx),
            Duplicate(id) => self.duplicate(id, w, cx),
            Pin(id) => {
                // A split's tabs are pinned together. Newly pinned tabs go last among the
                // pinned ones; unpinned ones first among the rest.
                let Some(pin) = self.live.get(&id).map(|tab| !tab.pinned) else {
                    return;
                };
                let members = self.panes.members(id);
                for member in &members {
                    if let Some(tab) = self.live.get_mut(member) {
                        tab.pinned = pin;
                    }
                }
                let mut order: Vec<TabId> = self
                    .strip
                    .order()
                    .iter()
                    .copied()
                    .filter(|tab| !members.contains(tab))
                    .collect();
                let boundary = order
                    .iter()
                    .filter(|tab| self.live.get(tab).is_some_and(|t| t.pinned))
                    .count();
                let members: Vec<TabId> = self
                    .strip
                    .order()
                    .iter()
                    .copied()
                    .filter(|tab| members.contains(tab))
                    .collect();
                order.splice(boundary..boundary, members);
                self.arrange(order);
            }
            Split(side) => self.dispatch(Action::Split(Some(side)), w, cx),
            Zoom => self.dispatch(Action::Zoom, w, cx),
            ToggleGroupTabs(id) => self.dispatch(Action::ToggleGroupTabs(id), w, cx),
            Unsplit(id) => self.dispatch(Action::Unsplit(id), w, cx),
            Join(id) => {
                if let Some(active) = self.strip.active() {
                    let side = super::ui::pane_size(self, active)
                        .map_or(Side::Right, |(w, h)| Side::auto(w, h));
                    let dock = crate::Dock::Pane(active, side);
                    self.dispatch(Action::Dock(id, dock), w, cx);
                }
            }
            Close(id) => self.dispatch(Action::Close(id), w, cx),
            Bulk(id, side) => {
                self.request_close(self.targets(id, side), false, w, cx);
            }
            Reopen => {
                if let Some((name, launch)) = self.closed.pop() {
                    let id = self.open(name, launch, self.grid, w, cx);
                    self.select(id);
                }
            }
            Copy => {
                self.copy_selection(cx);
            }
            Paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.paste_text(&text);
                }
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_admin_row_waits_while_a_prompt_is_open_and_is_not_offered_everywhere() {
        let item = admin_item("New admin shell".into(), true, false).expect("offered");
        assert_eq!(item.command, Command::NewAdmin);
        assert!(item.enabled);
        assert!(!item.keep_open);
        assert!(!item.separator_before);
        assert!(item.icon.is_some());
        let waiting = admin_item("New admin shell".into(), true, true).expect("offered");
        assert!(!waiting.enabled);
        assert!(admin_item("New admin shell".into(), false, false).is_none());
    }
    #[test]
    fn a_kept_open_choice_moves_the_check_and_the_tester_keeps_the_search() {
        use crate::settings::Field::Font;
        let items = (0..3)
            .map(|i| {
                let mut item = Item::new(Command::Setting(Font, i), format!("Font {i}"), "");
                item.checked = i == 0;
                item
            })
            .collect();
        let mut menu = Menu::at(Default::default(), items);
        menu.query = Some(crate::TextEdit::new("Font".into()));
        menu.options = menu.items.clone();
        menu.tester = Some(Tester {
            edit: crate::TextEdit::new(SPECIMEN.into()),
            open: false,
            typing: false,
        });
        menu.check(Command::Setting(Font, 2));
        let checked: Vec<bool> = menu.items.iter().map(|item| item.checked).collect();
        assert_eq!(checked, [false, false, true]);
        assert!(menu.options[2].checked && !menu.options[0].checked);

        menu.toggle_tester();
        assert!(menu.typing());
        menu.items.clear();
        // Typing into the specimen does not refilter the choices.
        menu.filter();
        assert!(menu.items.is_empty());
        menu.toggle_tester();
        assert!(!menu.typing());
        menu.filter();
        assert_eq!(menu.items.len(), 3);
    }

    #[test]
    fn theme_rows_omit_redundant_sources_but_keep_blitz_names() {
        for (source, name, expected) in [
            ("Blitz", "Blitz Dark", "Blitz Dark"),
            ("Blitz", "Blitz Light", "Blitz Light"),
            ("TextMate", "TextMate Twilight", "Twilight"),
            ("TextMate", "TextMate Mac Classic", "Mac Classic"),
            ("Atom", "Atom One Dark", "One Dark"),
            ("Atom", "Atom One Light", "One Light"),
            ("JetBrains", "JetBrains Darcula", "Darcula"),
            ("JetBrains", "JetBrains IntelliJ Light", "IntelliJ Light"),
            ("Neovim", "Neovim Tokyo Night", "Tokyo Night"),
            ("Neovim", "Neovim Tokyo Night Storm", "Tokyo Night Storm"),
            ("Neovim", "Neovim Tokyo Night Day", "Tokyo Night Day"),
            ("VS Code", "VS Code Dark+", "Dark+"),
            ("VS Code", "VS Code Light+", "Light+"),
            ("VS Code", "VS Code Dark Modern", "Dark Modern"),
            ("Sublime", "Sublime Mariana", "Mariana"),
            ("OS", "Campbell", "Campbell"),
            ("OS", "Ubuntu", "Ubuntu"),
            ("OS", "macOS Basic", "macOS Basic"),
            ("Xcode", "Xcode High Contrast Dark", "High Contrast Dark"),
            ("Vim", "Vim Peachpuff", "Peachpuff"),
            (
                "Claude Code",
                "Claude Code Dark Daltonized",
                "Dark Daltonized",
            ),
            ("DeepSeek Harness", "DeepSeek Harness Light", "Light"),
            ("Mistral Vibe", "Mistral Vibe Dark", "Dark"),
            ("Zed", "Zed Gruvbox Dark Hard", "Gruvbox Dark Hard"),
        ] {
            let mut item = Item::new(Command::Setting(crate::settings::Field::Theme, 0), name, "");
            item.section = theme_section(name);
            assert_eq!(item.section, Some(source));
            assert_eq!(item.row_label().as_ref(), expected);
            assert_eq!(item.label.as_ref(), name);
        }
    }

    #[test]
    fn long_selects_filter_without_renumbering_commands() {
        let options = |n| {
            (0..n)
                .map(|i| Item::new(Command::Category(i), format!("Choice {i}"), ""))
                .collect()
        };
        assert!(Menu::select(Point::default(), options(5)).query.is_none());
        let mut menu = Menu::select(Point::default(), options(6));
        menu.query.as_mut().expect("six choices enable search").text = "CHOICE 5".into();
        menu.filter();
        assert_eq!(menu.items.len(), 1);
        assert_eq!(menu.command(0), Some(Command::Category(5)));
        menu.query.as_mut().expect("six choices enable search").text = "missing".into();
        menu.filter();
        menu.navigate(false, false);
        assert!(menu.selected.is_none());
        assert!(menu.setting_choices());
        menu.query
            .as_mut()
            .expect("six choices enable search")
            .text
            .clear();
        menu.filter();
        assert_eq!(menu.items.len(), 6);
    }

    #[test]
    fn category_menu_starts_on_the_current_page_and_wraps() {
        let last = crate::settings::GROUPS.len() - 1;
        let mut menu = Menu::categories(Point::default(), last, &Language::english());
        assert!(menu.setting_choices());
        assert_eq!(menu.selected, Some(last));
        assert!(menu.items[last].checked);
        menu.navigate(false, false);
        assert_eq!(menu.selected, Some(0));
        assert_eq!(menu.command(0), Some(Command::Category(0)));
    }
    #[test]
    fn bulk_close_respects_pin_boundary_and_context_target() {
        let ids = [1, 2, 3, 4].map(TabId);
        assert_eq!(targets(&ids, TabId(3), Span::Left, 1), [TabId(2)]);
        assert_eq!(targets(&ids, TabId(2), Span::Right, 1), ids[2..]);
        assert_eq!(
            targets(&ids, TabId(3), Span::Others, 1),
            [TabId(2), TabId(4)]
        );
        assert!(targets(&ids, TabId(5), Span::Others, 1).is_empty());
    }
    #[test]
    fn keyboard_wraps_and_skips_disabled_rows() {
        let item = || Item::new(Command::New, "New", "");
        let mut menu = Menu::at(
            Point::default(),
            vec![item(), item().enabled(false), item()],
        );
        for (back, i) in [(false, 0), (false, 2), (false, 0), (true, 2)] {
            menu.navigate(back, false);
            assert_eq!(menu.selected, Some(i));
        }
    }
    #[test]
    fn color_sections_are_exclusive_and_skip_hidden_choices() {
        let id = TabId(1);
        let mut menu = Menu::at(
            Point::default(),
            vec![
                Item::new(Command::ToggleGroup, "Group", ""),
                Item::new(Command::Tint(id, true, Some(1)), "Red", ""),
                Item::new(Command::ToggleOptions, "Tab", ""),
                Item::new(Command::Tint(id, false, Some(1)), "Red", ""),
            ],
        );
        menu.toggle_section(1);
        menu.navigate(false, false);
        assert_eq!(menu.selected, Some(1));
        assert_eq!(menu.command(3), None);
        menu.toggle_section(0);
        assert_eq!(menu.command(1), None);
        menu.navigate(false, false);
        assert_eq!(menu.selected, Some(3));
        menu.toggle_section(0);
        assert_eq!(menu.selected, Some(2));
        assert_eq!(menu.command(3), None);
    }

    #[test]
    fn shell_picker_skips_hidden_choices_and_collapses_to_the_chosen_shell() {
        let mut menu = Menu::at(
            Point::default(),
            vec![
                Item::new(Command::New, "New tab", ""),
                Item::new(Command::ToggleOptions, "", "").group(),
                Item::new(Command::Shell(None), "System default", ""),
                Item::new(Command::Shell(Some(0)), "Nushell", ""),
                Item::new(Command::OpenSettings, "Settings", "").group(),
            ],
        );
        menu.select_shell(Command::Shell(None));
        assert_eq!(menu.items[1].label.as_ref(), "System default");
        assert!(!menu.items[0].keep_open);
        assert!(menu.items[1].keep_open && menu.items[2].keep_open);
        assert_eq!(menu.command(2), None);
        menu.navigate(false, false);
        assert_eq!(menu.selected, Some(4));
        menu.toggle_section(0);
        assert_eq!(menu.selected, Some(1));
        menu.navigate(false, false);
        assert_eq!(menu.selected, Some(2));
        menu.navigate(false, false);
        assert_eq!(menu.selected, Some(3));
        menu.select_shell(Command::Shell(Some(0)));
        assert_eq!(menu.selected, Some(1));
        assert_eq!(menu.items[1].label.as_ref(), "Nushell");
        assert_eq!(menu.command(3), None);
        assert!(!menu.items[2].checked && menu.items[3].checked);
        menu.toggle_section(0);
        assert_eq!(menu.selected, Some(1));
        assert!(menu.items[3].checked);
        menu.toggle_section(0);
        assert_eq!(menu.selected, Some(1));
    }
    #[test]
    fn current_directory_toggle_stays_visible_and_keeps_the_menu_open() {
        let mut menu = Menu::at(
            Point::default(),
            vec![
                Item::new(Command::New, "New tab", ""),
                Item::new(Command::CurrentDirectory, "Open in current path", "")
                    .group()
                    .toggle(),
                Item::new(Command::OpenSettings, "Settings", "").group(),
            ],
        );
        assert_eq!(menu.command(1), Some(Command::CurrentDirectory));
        assert!(menu.items[1].keep_open && menu.items[1].toggle);
        menu.set_current_directory(true);
        assert!(menu.items[1].checked);
        menu.set_current_directory(false);
        assert!(!menu.items[1].checked);
    }
}
