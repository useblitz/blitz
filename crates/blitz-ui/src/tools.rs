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
        set_launch_env(
            launch,
            "BLITZ_VERSION",
            env!("CARGO_PKG_VERSION").to_owned(),
        );
        if let Some(theme) = self
            .shells
            .theme(&self.config.settings.ui.theme)
            .or_else(|| self.shells.theme(blitz_settings::DEFAULT_THEME))
        {
            set_launch_env(launch, "BLITZ_THEME_ACCENT", rgb_sgr(theme.ui.accent));
            set_launch_env(launch, "BLITZ_THEME_FG", rgb_sgr(theme.ui.foreground));
            set_launch_env(launch, "BLITZ_THEME_MUTED", rgb_sgr(theme.ui.muted));
        }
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
        if self.config.settings.terminal.banner
            && let Some(banner) = shell_banner(&shell.id)
        {
            snippets.push(banner.to_owned());
        }
        if self.config.settings.terminal.mkdir_cd
            && let Some(mkdir_cd) = shell_mkdir_cd(&shell.id)
        {
            snippets.push(mkdir_cd.to_owned());
        }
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

/// Returns the built-in `mkdir` wrapper snippet for a shell id, so `mkdir <dir>` also
/// changes into the created directory and prints a muted note referencing the setting.
fn shell_mkdir_cd(shell_id: &str) -> Option<&'static str> {
    match shell_id {
        "blitz.powershell/pwsh" | "blitz.powershell/windows-powershell" => Some(PWSH_MKDIR_CD),
        "blitz.nushell/nu" => Some(NUSHELL_MKDIR_CD),
        "blitz.xonsh/xonsh" => Some(XONSH_MKDIR_CD),
        _ => None,
    }
}

const PWSH_MKDIR_CD: &str = r#"function global:mkdir {
  $__blitz_target = if ($args.Count -eq 1 -and $args[0] -is [string] -and -not $args[0].StartsWith('-')) { $args[0] } else { $null }
  if ($__blitz_target) {
    $__blitz_created = Microsoft.PowerShell.Management\New-Item -ItemType Directory -Path $__blitz_target
    if ($? -and $__blitz_created) {
      Microsoft.PowerShell.Management\Set-Location -LiteralPath $__blitz_created.FullName
      $__blitz_esc = [char]27
      $__blitz_c_muted = if ($env:BLITZ_THEME_MUTED) { "$__blitz_esc[38;2;$($env:BLITZ_THEME_MUTED)m" } else { "$__blitz_esc[2m" }
      $__blitz_r = "$__blitz_esc[0m"
      Write-Host "${__blitz_c_muted}Moved into '$__blitz_target' (setting: terminal.mkdir_cd)${__blitz_r}"
    }
    return $__blitz_created
  }
  Microsoft.PowerShell.Management\New-Item -ItemType Directory @args
}"#;

const NUSHELL_MKDIR_CD: &str = r#"alias __blitz_mkdir = mkdir
def --env --wrapped mkdir [...args] {
  if ($args | length) == 1 and not (($args.0 | into string) | str starts-with "-") {
    let target = ($args.0 | into string)
    __blitz_mkdir $target
    cd $target
    let esc = (char --integer 27)
    let muted_rgb = ($env.BLITZ_THEME_MUTED? | default "")
    let c_muted = if ($muted_rgb | is-empty) { ansi attr_dimmed } else { $"($esc)[38;2;($muted_rgb)m" }
    let r = (ansi reset)
    print $"($c_muted)Moved into '($target)' \(setting: terminal.mkdir_cd\)($r)"
  } else {
    __blitz_mkdir ...$args
  }
}"#;

const XONSH_MKDIR_CD: &str = r#"_blitz_orig_mkdir = aliases.get("mkdir")
def _blitz_mkdir(args, stdin=None, stdout=None, stderr=None):
    import os as _os, subprocess as _sp, sys as _sys
    if _blitz_orig_mkdir is not None:
        if callable(_blitz_orig_mkdir):
            _rc = _blitz_orig_mkdir(args, stdin=stdin, stdout=stdout, stderr=stderr)
        else:
            _rc = _sp.run(list(_blitz_orig_mkdir) + list(args), stdin=stdin, stdout=stdout, stderr=stderr).returncode
    else:
        _rc = _sp.run(["mkdir"] + list(args), stdin=stdin, stdout=stdout, stderr=stderr).returncode
    if _rc not in (0, None):
        return _rc
    if len(args) == 1 and not str(args[0]).startswith("-"):
        _target = str(args[0])
        if _os.path.isdir(_target):
            from xonsh.dirstack import cd as _cd
            _cd_res = _cd([_target], stdin=stdin)
            _cd_ok = _cd_res is None or _cd_res == 0 or (isinstance(_cd_res, tuple) and (len(_cd_res) < 3 or _cd_res[2] == 0))
            if _cd_ok:
                _muted = _os.environ.get("BLITZ_THEME_MUTED", "")
                _c_muted = f"\x1b[38;2;{_muted}m" if _muted else "\x1b[2m"
                _out = stdout if stdout is not None else _sys.stdout
                if _out is not None:
                    _out.write(f"{_c_muted}Moved into '{_target}' (setting: terminal.mkdir_cd)\x1b[0m\n")
                    _out.flush()
    return 0
aliases["mkdir"] = _blitz_mkdir
del _blitz_mkdir"#;

/// Returns the built-in startup banner snippet for a shell id, using the theme's RGB
/// environment variables when present and falling back to bold/dim ANSI attributes.
fn shell_banner(shell_id: &str) -> Option<&'static str> {
    match shell_id {
        "blitz.powershell/pwsh" => Some(PWSH_BANNER),
        "blitz.powershell/windows-powershell" => Some(WINDOWS_POWERSHELL_BANNER),
        "blitz.nushell/nu" => Some(NUSHELL_BANNER),
        "blitz.xonsh/xonsh" => Some(XONSH_BANNER),
        _ => None,
    }
}

const PWSH_BANNER: &str = r#"$__blitz_esc = [char]27
$__blitz_c_accent = if ($env:BLITZ_THEME_ACCENT) { "$__blitz_esc[1;38;2;$($env:BLITZ_THEME_ACCENT)m" } else { "$__blitz_esc[1m" }
$__blitz_c_fg = if ($env:BLITZ_THEME_FG) { "$__blitz_esc[1;38;2;$($env:BLITZ_THEME_FG)m" } else { "$__blitz_esc[1m" }
$__blitz_c_muted = if ($env:BLITZ_THEME_MUTED) { "$__blitz_esc[38;2;$($env:BLITZ_THEME_MUTED)m" } else { "$__blitz_esc[2m" }
$__blitz_r = "$__blitz_esc[0m"
$__blitz_ver = if ($env:BLITZ_VERSION) { " $env:BLITZ_VERSION" } else { "" }
$__blitz_sh = "PowerShell $($PSVersionTable.PSVersion)"
Write-Host "${__blitz_c_accent}  .:*#*:.  ${__blitz_r}"
Write-Host "${__blitz_c_accent}+####+:###+${__blitz_r}"
Write-Host "${__blitz_c_accent}*##+  .:+**${__blitz_r}   ${__blitz_c_fg}Blitz${__blitz_r}${__blitz_c_muted}${__blitz_ver}${__blitz_r}"
Write-Host "${__blitz_c_accent}**+:.  +##*${__blitz_r}   ${__blitz_c_muted}${__blitz_sh}${__blitz_r}"
Write-Host "${__blitz_c_accent}+###:+####+${__blitz_r}"
Write-Host "${__blitz_c_accent}  .:*#*:.  ${__blitz_r}"
Remove-Variable __blitz_esc, __blitz_c_accent, __blitz_c_fg, __blitz_c_muted, __blitz_r, __blitz_ver, __blitz_sh -ErrorAction SilentlyContinue"#;

const WINDOWS_POWERSHELL_BANNER: &str = r#"$__blitz_esc = [char]27
$__blitz_c_accent = if ($env:BLITZ_THEME_ACCENT) { "$__blitz_esc[1;38;2;$($env:BLITZ_THEME_ACCENT)m" } else { "$__blitz_esc[1m" }
$__blitz_c_fg = if ($env:BLITZ_THEME_FG) { "$__blitz_esc[1;38;2;$($env:BLITZ_THEME_FG)m" } else { "$__blitz_esc[1m" }
$__blitz_c_muted = if ($env:BLITZ_THEME_MUTED) { "$__blitz_esc[38;2;$($env:BLITZ_THEME_MUTED)m" } else { "$__blitz_esc[2m" }
$__blitz_r = "$__blitz_esc[0m"
$__blitz_ver = if ($env:BLITZ_VERSION) { " $env:BLITZ_VERSION" } else { "" }
$__blitz_sh = "Windows PowerShell $($PSVersionTable.PSVersion)"
Write-Host "${__blitz_c_accent}  .:*#*:.  ${__blitz_r}"
Write-Host "${__blitz_c_accent}+####+:###+${__blitz_r}"
Write-Host "${__blitz_c_accent}*##+  .:+**${__blitz_r}   ${__blitz_c_fg}Blitz${__blitz_r}${__blitz_c_muted}${__blitz_ver}${__blitz_r}"
Write-Host "${__blitz_c_accent}**+:.  +##*${__blitz_r}   ${__blitz_c_muted}${__blitz_sh}${__blitz_r}"
Write-Host "${__blitz_c_accent}+###:+####+${__blitz_r}"
Write-Host "${__blitz_c_accent}  .:*#*:.  ${__blitz_r}"
Remove-Variable __blitz_esc, __blitz_c_accent, __blitz_c_fg, __blitz_c_muted, __blitz_r, __blitz_ver, __blitz_sh -ErrorAction SilentlyContinue"#;

const NUSHELL_BANNER: &str = r#"$env.config.show_banner = false
let esc = (char --integer 27)
let accent_rgb = ($env.BLITZ_THEME_ACCENT? | default "")
let fg_rgb = ($env.BLITZ_THEME_FG? | default "")
let muted_rgb = ($env.BLITZ_THEME_MUTED? | default "")
let c_accent = if ($accent_rgb | is-empty) { ansi attr_bold } else { $"($esc)[1;38;2;($accent_rgb)m" }
let c_fg = if ($fg_rgb | is-empty) { ansi attr_bold } else { $"($esc)[1;38;2;($fg_rgb)m" }
let c_muted = if ($muted_rgb | is-empty) { ansi attr_dimmed } else { $"($esc)[38;2;($muted_rgb)m" }
let r = (ansi reset)
let blitz_ver = ($env.BLITZ_VERSION? | default "")
let ver_text = if ($blitz_ver | is-empty) { "" } else { $" ($blitz_ver)" }
let nu_label = $"Nushell ((version).version)"
print $"($c_accent)  .:*#*:.  ($r)"
print $"($c_accent)+####+:###+($r)"
print $"($c_accent)*##+  .:+**($r)   ($c_fg)Blitz($r)($c_muted)($ver_text)($r)"
print $"($c_accent)**+:.  +##*($r)   ($c_muted)($nu_label)($r)"
print $"($c_accent)+###:+####+($r)"
print $"($c_accent)  .:*#*:.  ($r)""#;

const XONSH_BANNER: &str = r#"import os as _blitz_os, sys as _blitz_sys
if _blitz_sys.stdout is not None and _blitz_sys.stdout.isatty():
    import xonsh as _blitz_xonsh
    _blitz_accent_rgb = _blitz_os.environ.get("BLITZ_THEME_ACCENT", "")
    _blitz_fg_rgb = _blitz_os.environ.get("BLITZ_THEME_FG", "")
    _blitz_muted_rgb = _blitz_os.environ.get("BLITZ_THEME_MUTED", "")
    _blitz_c_accent = f"\x1b[1;38;2;{_blitz_accent_rgb}m" if _blitz_accent_rgb else "\x1b[1m"
    _blitz_c_fg = f"\x1b[1;38;2;{_blitz_fg_rgb}m" if _blitz_fg_rgb else "\x1b[1m"
    _blitz_c_muted = f"\x1b[38;2;{_blitz_muted_rgb}m" if _blitz_muted_rgb else "\x1b[2m"
    _blitz_r = "\x1b[0m"
    _blitz_ver = _blitz_os.environ.get("BLITZ_VERSION", "")
    _blitz_ver_text = f" {_blitz_ver}" if _blitz_ver else ""
    _blitz_sh = f"Xonsh {_blitz_xonsh.__version__}"
    print(f"{_blitz_c_accent}  .:*#*:.  {_blitz_r}")
    print(f"{_blitz_c_accent}+####+:###+{_blitz_r}")
    print(f"{_blitz_c_accent}*##+  .:+**{_blitz_r}   {_blitz_c_fg}Blitz{_blitz_r}{_blitz_c_muted}{_blitz_ver_text}{_blitz_r}")
    print(f"{_blitz_c_accent}**+:.  +##*{_blitz_r}   {_blitz_c_muted}{_blitz_sh}{_blitz_r}")
    print(f"{_blitz_c_accent}+###:+####+{_blitz_r}")
    print(f"{_blitz_c_accent}  .:*#*:.  {_blitz_r}")
    del (
        _blitz_xonsh,
        _blitz_accent_rgb,
        _blitz_fg_rgb,
        _blitz_muted_rgb,
        _blitz_c_accent,
        _blitz_c_fg,
        _blitz_c_muted,
        _blitz_r,
        _blitz_ver,
        _blitz_ver_text,
        _blitz_sh,
    )
del _blitz_os, _blitz_sys"#;

/// Formats a theme color as an SGR truecolor RGB triplet (`R;G;B`).
fn rgb_sgr(color: blitz_plugins::theme::Color) -> String {
    let v = color.0;
    format!("{};{};{}", (v >> 16) & 0xff, (v >> 8) & 0xff, v & 0xff)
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
    fn built_in_banner_covers_every_shell_with_init() {
        let catalog = blitz_plugins::Catalog::bundled();
        for shell in catalog.shells.iter().filter(|shell| shell.init.is_some()) {
            assert!(
                shell_banner(&shell.id).is_some(),
                "missing built-in banner for {}",
                shell.id
            );
        }
        assert_eq!(shell_banner("blitz.command-prompt/cmd"), None);
    }

    #[test]
    fn built_in_mkdir_cd_covers_every_shell_with_init() {
        let catalog = blitz_plugins::Catalog::bundled();
        for shell in catalog.shells.iter().filter(|shell| shell.init.is_some()) {
            assert!(
                shell_mkdir_cd(&shell.id).is_some(),
                "missing built-in mkdir_cd for {}",
                shell.id
            );
        }
        assert_eq!(shell_mkdir_cd("blitz.command-prompt/cmd"), None);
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
