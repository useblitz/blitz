//! Command-line tools from plugins. Switched-on tools are verified or downloaded in the
//! background, and new tabs get every one that is in place on their `PATH`.
//!
//! The same launch path exports every switched-on plugin's setting environment variables
//! and writes the concatenated `blitz-init.<ext>` file a managed shell sources at startup,
//! then points `BLITZ_SHELL_INIT` at it.
use crate::{Blitz, Text};
use blitz_core::Launch;
use gpui::Context;

impl Blitz {
    /// Verifies or downloads each switched-on tool not yet checked in this window. A tab opened
    /// before its download finishes starts without that tool. A failure is reported in
    /// Settings → Plugins, and the next new tab tries again.
    pub(crate) fn prepare_tools(&mut self, cx: &mut Context<Self>) {
        let pending: Vec<_> = self
            .shells
            .tools
            .iter()
            .filter(|tool| {
                self.config.prefs.plugin_enabled(&tool.plugin)
                    && !self.tools_checked.contains(&tool.id)
            })
            .cloned()
            .collect();
        for tool in pending {
            self.tools_checked.insert(tool.id.clone());
            self.tool_downloads.push(tool.name.clone());
            cx.spawn(async move |view, cx| {
                let (id, name) = (tool.id.clone(), tool.name.clone());
                let result = cx
                    .background_executor()
                    .spawn(async move { tool.prepare() })
                    .await;
                let _ = view.update(cx, |app, cx| {
                    if let Some(i) = app.tool_downloads.iter().position(|n| *n == name) {
                        app.tool_downloads.remove(i);
                    }
                    if let Err(err) = result {
                        let error = err.to_string();
                        let message = app
                            .format(Text::ToolSetupFailed, &[("name", &name), ("error", &error)]);
                        app.settings.plugin_status = Some((true, message));
                        app.tools_checked.remove(&id);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Puts every switched-on tool that is in place first on the launch's `PATH`, exports
    /// the switched-on plugins' setting variables, and wires up the shell-init file.
    pub(crate) fn apply_tools(&self, launch: &mut Launch) {
        for tool in &self.shells.tools {
            if self.config.prefs.plugin_enabled(&tool.plugin) && tool.installed() {
                tool.apply(launch);
            }
        }
        self.apply_plugin_settings(launch);
        self.apply_shell_init(launch);
    }

    /// Exports each switched-on plugin's settings to the launch environment. A setting
    /// whose value leaves its variable unset (a toggle that is off with no off value, or
    /// empty text) removes the variable from the launch's own environment.
    fn apply_plugin_settings(&self, launch: &mut Launch) {
        for plugin in &self.shells.plugins {
            if !self.config.prefs.plugin_enabled(&plugin.id) {
                continue;
            }
            for setting in &plugin.settings {
                let Some(env) = &setting.env else { continue };
                let stored = self.config.prefs.plugin_setting(&plugin.id, &setting.key);
                match setting.env_value(stored) {
                    Some(value) => set_launch_env(launch, env, value),
                    None => remove_launch_env(launch, env),
                }
            }
        }
    }

    /// Resolves one plugin setting's current value, with the manifest default standing in
    /// for a missing or stale stored value.
    pub(crate) fn plugin_setting_value(
        &self,
        plugin_id: &str,
        setting: &blitz_plugins::SettingSpec,
    ) -> String {
        setting
            .value(self.config.prefs.plugin_setting(plugin_id, &setting.key))
            .to_owned()
    }

    /// Writes the shell-init snippets for the shell being launched to `blitz-init.<ext>`
    /// in its profile folder and sets `BLITZ_SHELL_INIT` to it. The shell is the catalog
    /// entry running this program. No snippets means no file and no variable.
    fn apply_shell_init(&self, launch: &mut Launch) {
        let Some(shell) = self
            .shells
            .shells
            .iter()
            .find(|shell| shell.launch.program == launch.program)
        else {
            return;
        };
        let Some(ext) = &shell.init else { return };
        if shell.profile.as_os_str().is_empty() {
            return;
        }
        let file = shell.profile.join(format!("blitz-init.{ext}"));
        let mut snippets: Vec<String> = Vec::new();
        for plugin in &self.shells.plugins {
            if !self.config.prefs.plugin_enabled(&plugin.id) {
                continue;
            }
            for snippet in &plugin.shell_init {
                if !snippet.shells.iter().any(|id| id == &shell.id) {
                    continue;
                }
                if let Some(when) = &snippet.when {
                    let on = plugin
                        .settings
                        .iter()
                        .find(|s| &s.key == when)
                        .is_some_and(|s| {
                            s.is_on(self.config.prefs.plugin_setting(&plugin.id, &s.key))
                        });
                    if !on {
                        continue;
                    }
                }
                let setting = |name: &str| self.setting_placeholder(&plugin.id, name);
                let tool = |name: &str| self.tool_placeholder(&plugin.id, name);
                if let Some(text) = expand_snippet(&snippet.script, &setting, &tool) {
                    snippets.push(text);
                }
            }
        }
        if snippets.is_empty() {
            let _ = std::fs::remove_file(&file);
            remove_launch_env(launch, "BLITZ_SHELL_INIT");
            return;
        }
        let mut content = snippets.join("\n");
        content.push('\n');
        // The launch must name the file before the shell starts, so this write cannot move
        // to a background worker. It stays tiny: one small file, read and compared, and
        // rewritten only when its content changed.
        let current = std::fs::read_to_string(&file).unwrap_or_default();
        let written = current == content
            || (file
                .parent()
                .map(std::fs::create_dir_all)
                .is_some_and(|result| result.is_ok())
                && std::fs::write(&file, &content).is_ok());
        if written {
            set_launch_env(
                launch,
                "BLITZ_SHELL_INIT",
                file.to_string_lossy().into_owned(),
            );
        } else {
            remove_launch_env(launch, "BLITZ_SHELL_INIT");
        }
    }

    /// A `${setting:...}` name: this plugin's setting, or a qualified `plugin-id/key`.
    fn setting_placeholder(&self, own: &str, name: &str) -> Option<String> {
        let (plugin_id, key) = match name.split_once('/') {
            Some((plugin, key)) => (plugin, key),
            None => (own, name),
        };
        let plugin = self.shells.plugins.iter().find(|p| p.id == plugin_id)?;
        let setting = plugin.settings.iter().find(|s| s.key == key)?;
        Some(self.plugin_setting_value(plugin_id, setting))
    }

    /// A `${tool:...}` name: this plugin's tool, or a qualified `plugin-id/tool-id`, when
    /// the tool is switched on and installed. Anything else skips the whole snippet.
    fn tool_placeholder(&self, own: &str, name: &str) -> Option<String> {
        let id = if name.contains('/') {
            name.to_owned()
        } else {
            format!("{own}/{name}")
        };
        let tool = self.shells.tools.iter().find(|tool| tool.id == id)?;
        if !self.config.prefs.plugin_enabled(&tool.plugin) || !tool.installed() {
            return None;
        }
        Some(tool.program().to_string_lossy().into_owned())
    }
}

/// Expands `${tool:...}` and `${setting:...}` placeholders in one snippet, looking each
/// name up through the given resolvers. Returns `None` when a name does not resolve, so
/// the snippet is skipped. Other `${...}` expansions belong to the target shell.
fn expand_snippet(
    script: &str,
    setting: &dyn Fn(&str) -> Option<String>,
    tool: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut out = String::with_capacity(script.len());
    let mut rest = script;
    loop {
        let tool_at = rest.find("${tool:");
        let setting_at = rest.find("${setting:");
        let (at, is_tool) = match (tool_at, setting_at) {
            (Some(t), Some(s)) if s < t => (s, false),
            (Some(t), _) => (t, true),
            (None, Some(s)) => (s, false),
            (None, None) => break,
        };
        out.push_str(&rest[..at]);
        let after = &rest[at + if is_tool { 7 } else { 10 }..];
        let end = after.find('}')?;
        let name = &after[..end];
        out.push_str(&if is_tool { tool(name) } else { setting(name) }?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// Whether two environment keys name the same variable on this platform.
fn same_var(left: &str, right: &str) -> bool {
    if cfg!(windows) {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

fn set_launch_env(launch: &mut Launch, key: &str, value: String) {
    if let Some((_, existing)) = launch.env.iter_mut().find(|(k, _)| same_var(k, key)) {
        *existing = value;
    } else {
        launch.env.push((key.to_owned(), value));
    }
}

fn remove_launch_env(launch: &mut Launch, key: &str) {
    launch.env.retain(|(k, _)| !same_var(k, key));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_expand_tools_and_settings_and_skip_unresolved_snippets() {
        // Arrange
        let setting = |name: &str| match name {
            "theme" => Some("ansi".to_string()),
            "blitz.eza/keys" => Some("all".to_string()),
            _ => None,
        };
        let tool = |name: &str| match name {
            "starship" => Some("/tools/starship".to_string()),
            _ => None,
        };
        // Act
        let both = expand_snippet("run ${tool:starship} ${setting:theme}", &setting, &tool);
        let qualified = expand_snippet("keys ${setting:blitz.eza/keys}", &setting, &tool);
        let shell_expansion = expand_snippet("${function:prompt}", &setting, &tool);
        let missing_tool = expand_snippet("run ${tool:fzf}", &setting, &tool);
        let missing_setting = expand_snippet("${setting:gone}", &setting, &tool);
        // Assert
        assert_eq!(both.as_deref(), Some("run /tools/starship ansi"));
        assert_eq!(qualified.as_deref(), Some("keys all"));
        assert_eq!(shell_expansion.as_deref(), Some("${function:prompt}"));
        assert_eq!(missing_tool, None);
        assert_eq!(missing_setting, None);
    }

    #[test]
    fn launch_env_sets_replaces_and_removes() {
        // Arrange
        let mut launch = Launch::new("sh");
        launch.env.push(("BAT_THEME".into(), "old".into()));
        // Act
        set_launch_env(&mut launch, "BAT_THEME", "ansi".into());
        set_launch_env(&mut launch, "NEW_VAR", "1".into());
        remove_launch_env(&mut launch, "BAT_THEME");
        // Assert
        assert_eq!(launch.env, [("NEW_VAR".to_string(), "1".to_string())]);
    }
}
