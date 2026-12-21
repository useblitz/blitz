//! Tabs drawn by sandboxed WebAssembly plugins rather than a shell.

use crate::{Blitz, menu, next_tab_id};
use blitz_core::TabId;
use blitz_plugins::{Catalog, Permission, PluginTab, wasm};
use gpui::{AppContext, Bounds, Context, Pixels, Point, Task, Window};
use std::{borrow::Cow, time::Duration};

/// Runtime state for a custom non-terminal tab backed by a sandboxed WebAssembly plugin.
pub(crate) struct PluginTabRuntime {
    pub(crate) plugin_id: String,
    /// Catalog id such as `blitz.sqlite-browser/sqlite-browser`, used for layout restore.
    pub(crate) tab_id: String,
    pub(crate) bundled: bool,
    pub(crate) declared_permissions: Vec<Permission>,
    pub(crate) title: String,
    pub(crate) icon: Option<Cow<'static, [u8]>>,
    pub(crate) host: Option<wasm::WasmTabHost>,
    pub(crate) error: Option<String>,
    /// Last painted bounds and character grid, for translating pointer positions.
    pub(crate) area: Option<Bounds<Pixels>>,
    pub(crate) grid: (usize, usize),
    pub(crate) picking: bool,
    pub(crate) _ticker: Option<Task<()>>,
}

impl PluginTabRuntime {
    pub(crate) fn resize(&mut self, cols: usize, rows: usize) {
        if let Some(host) = &mut self.host
            && let Err(err) = host.resize(cols, rows)
        {
            self.error = Some(err.to_string());
        }
    }

    pub(crate) fn key(&mut self, key: wasm::PluginKey) -> bool {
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

    pub(crate) fn text(&mut self, text: &str) -> bool {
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

    pub(crate) fn paste(&mut self, text: &str) -> bool {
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

    pub(crate) fn mouse(&mut self, kind: i32, x: i32, y: i32, button: i32) -> bool {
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

    pub(crate) fn tick(&mut self, elapsed_ms: u32) -> bool {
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

    pub(crate) fn sync_permissions(&mut self, granted: &[Permission]) {
        if let Some(host) = &mut self.host {
            host.set_permissions(granted);
            if !host.has_permission(Permission::CustomTabs) {
                self.host = None;
            }
        }
    }
}

impl Blitz {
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
    pub(crate) fn open_plugin_spec(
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
    pub(crate) fn pick_plugin_file(&mut self, id: TabId, cx: &mut Context<Self>) {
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
}
