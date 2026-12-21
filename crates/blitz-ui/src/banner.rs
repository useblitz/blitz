//! The banner a new shell prints: the Blitz logo, both versions and one tip.
//!
//! Every shell gets the same lines from here; only the printing differs. The tip travels in
//! `BLITZ_TIP`, so tabs sharing one init file each show their own.

use blitz_settings::{AiMode, Settings};

use crate::Text;

/// The path of `blitz.svg`, a hexagon with the bolt cut out, sampled into terminal cells: `#`
/// where the logo covers at least half of one. Nine rows are the fewest that keep the bolt
/// recognizable.
pub(crate) const LOGO: [&str; 9] = [
    "      #####      ",
    "  #############  ",
    "########  #######",
    "######    #######",
    "####         ####",
    "#######    ######",
    "#######  ########",
    "  #############  ",
    "      #####      ",
];

/// The logo rows with text beside them.
pub(crate) const VERSION_ROW: usize = 3;
pub(crate) const SHELL_ROW: usize = 4;
pub(crate) const TIP_ROW: usize = 6;

/// The space between the logo and the text beside it.
const GAP: &str = "   ";

/// The column the text beside the logo starts in.
pub(crate) const TEXT_COLUMN: usize = 20;

/// The tips that apply to these settings, each with the shortcut its `{keys}` stands for.
pub(crate) fn tips(settings: &Settings, mac: bool) -> Vec<(Text, &'static str)> {
    let keys = |other: &'static str, on_mac: &'static str| if mac { on_mac } else { other };
    let terminal = &settings.terminal;
    [
        (terminal.open_command, Text::TipOpenFile, ""),
        (
            true,
            Text::TipCommandBar,
            keys("Ctrl+Shift+P", "Cmd+Shift+P"),
        ),
        (terminal.mkdir_cd, Text::TipMkdir, ""),
        (true, Text::TipSplit, keys("Alt+Shift+D", "Cmd+D")),
        (true, Text::TipLinks, ""),
        (true, Text::TipSearch, keys("Ctrl+F", "Cmd+F")),
        (terminal.open_command, Text::TipOpenFolder, ""),
        (true, Text::TipRename, ""),
        (true, Text::TipReopen, keys("Ctrl+Shift+R", "Cmd+R")),
        (terminal.history, Text::TipHistory, ""),
        (true, Text::TipDragTab, ""),
        (
            settings.ai.mode != AiMode::Off,
            Text::TipAskAi,
            keys("Ctrl+Shift+I", "Cmd+I"),
        ),
        (
            true,
            Text::TipZoom,
            keys("Ctrl+Shift+Enter", "Cmd+Shift+Enter"),
        ),
        (true, Text::TipTabColor, ""),
        (true, Text::TipSettings, keys("Ctrl+,", "Cmd+,")),
        (true, Text::TipHideBanner, ""),
    ]
    .into_iter()
    .filter_map(|(applies, text, keys)| applies.then_some((text, keys)))
    .collect()
}

/// The startup snippet for a shell id, using the theme's RGB environment variables when present
/// and falling back to bold and dim ANSI attributes.
pub(crate) fn snippet(shell_id: &str) -> Option<String> {
    match shell_id {
        "blitz.powershell/pwsh" => Some(powershell("PowerShell")),
        "blitz.powershell/windows-powershell" => Some(powershell("Windows PowerShell")),
        "blitz.nushell/nu" => Some(nushell()),
        "blitz.xonsh/xonsh" => Some(xonsh()),
        _ => None,
    }
}

/// The banner's lines as string bodies for one shell, which `var` teaches to interpolate.
struct Lines {
    /// Every line above the tip's.
    top: Vec<String>,
    /// The tip's line of the logo alone.
    plain: String,
    /// The same line with the tip beside it.
    beside: String,
    /// Every line under the tip's.
    bottom: Vec<String>,
    /// The tip on a line of its own, for a pane too narrow to hold it beside the logo.
    below: String,
}

fn lines(var: impl Fn(&str) -> String) -> Lines {
    let (accent, fg, muted, reset) = (var("accent"), var("fg"), var("muted"), var("reset"));
    let mut art = LOGO.map(|row| format!("{accent}{row}{reset}")).to_vec();
    art[VERSION_ROW] += &format!("{GAP}{fg}Blitz{reset}{muted}{}{reset}", var("version"));
    art[SHELL_ROW] += &format!("{GAP}{muted}{}{reset}", var("shell"));
    let below = format!("{muted}{}{reset}", var("tip"));
    let bottom = art.split_off(TIP_ROW + 1);
    let plain = art.pop().expect("the logo has a row for the tip");
    Lines {
        beside: format!("{plain}{GAP}{below}"),
        top: art,
        plain,
        bottom,
        below,
    }
}

/// Fills a shell's template with its printed lines. `indent` is what `__TOP__` and `__BOTTOM__`
/// stand behind.
fn fill(template: &str, lines: &Lines, indent: &str, print: impl Fn(&str) -> String) -> String {
    let block = |lines: &[String]| {
        let printed: Vec<_> = lines.iter().map(|line| print(line)).collect();
        printed.join(&format!("\n{indent}"))
    };
    template
        .replace("__TOP__", &block(&lines.top))
        .replace("__BOTTOM__", &block(&lines.bottom))
        .replace("__BESIDE__", &print(&lines.beside))
        .replace("__PLAIN__", &print(&lines.plain))
        .replace("__BELOW__", &print(&lines.below))
        .replace("__COLUMN__", &TEXT_COLUMN.to_string())
}

fn powershell(name: &str) -> String {
    const TEMPLATE: &str = r#"$__blitz_esc = [char]27
$__blitz_accent = if ($env:BLITZ_THEME_ACCENT) { "$__blitz_esc[1;38;2;$($env:BLITZ_THEME_ACCENT)m" } else { "$__blitz_esc[1m" }
$__blitz_fg = if ($env:BLITZ_THEME_FG) { "$__blitz_esc[1;38;2;$($env:BLITZ_THEME_FG)m" } else { "$__blitz_esc[1m" }
$__blitz_muted = if ($env:BLITZ_THEME_MUTED) { "$__blitz_esc[38;2;$($env:BLITZ_THEME_MUTED)m" } else { "$__blitz_esc[2m" }
$__blitz_reset = "$__blitz_esc[0m"
$__blitz_version = if ($env:BLITZ_VERSION) { " $env:BLITZ_VERSION" } else { "" }
$__blitz_shell = "__NAME__ $($PSVersionTable.PSVersion)"
$__blitz_tip = "$env:BLITZ_TIP"
$__blitz_fits = $__blitz_tip -and $Host.UI.RawUI.WindowSize.Width -ge __COLUMN__ + $__blitz_tip.Length
__TOP__
if ($__blitz_fits) { __BESIDE__ } else { __PLAIN__ }
__BOTTOM__
if ($__blitz_tip -and -not $__blitz_fits) { __BELOW__ }
Remove-Variable __blitz_esc, __blitz_accent, __blitz_fg, __blitz_muted, __blitz_reset, __blitz_version, __blitz_shell, __blitz_tip, __blitz_fits -ErrorAction SilentlyContinue"#;
    let lines = lines(|name| format!("${{__blitz_{name}}}"));
    fill(TEMPLATE, &lines, "", |line| {
        format!("Write-Host \"{line}\"")
    })
    .replace("__NAME__", name)
}

fn nushell() -> String {
    const TEMPLATE: &str = r#"$env.config.show_banner = false
let blitz_esc = (char --integer 27)
let blitz_accent_rgb = ($env.BLITZ_THEME_ACCENT? | default "")
let blitz_fg_rgb = ($env.BLITZ_THEME_FG? | default "")
let blitz_muted_rgb = ($env.BLITZ_THEME_MUTED? | default "")
let blitz_accent = if ($blitz_accent_rgb | is-empty) { ansi attr_bold } else { $"($blitz_esc)[1;38;2;($blitz_accent_rgb)m" }
let blitz_fg = if ($blitz_fg_rgb | is-empty) { ansi attr_bold } else { $"($blitz_esc)[1;38;2;($blitz_fg_rgb)m" }
let blitz_muted = if ($blitz_muted_rgb | is-empty) { ansi attr_dimmed } else { $"($blitz_esc)[38;2;($blitz_muted_rgb)m" }
let blitz_reset = (ansi reset)
let blitz_version = if ($env.BLITZ_VERSION? | is-empty) { "" } else { $" ($env.BLITZ_VERSION)" }
let blitz_shell = $"Nushell ((version).version)"
let blitz_tip = ($env.BLITZ_TIP? | default "")
let blitz_fits = ($blitz_tip | is-not-empty) and (term size).columns >= __COLUMN__ + ($blitz_tip | str length --grapheme-clusters)
__TOP__
if $blitz_fits { __BESIDE__ } else { __PLAIN__ }
__BOTTOM__
if ($blitz_tip | is-not-empty) and not $blitz_fits { __BELOW__ }"#;
    let lines = lines(|name| format!("($blitz_{name})"));
    fill(TEMPLATE, &lines, "", |line| format!("print $\"{line}\""))
}

fn xonsh() -> String {
    const TEMPLATE: &str = r#"import os as _blitz_os, sys as _blitz_sys
if _blitz_sys.stdout is not None and _blitz_sys.stdout.isatty():
    import shutil as _blitz_shutil, xonsh as _blitz_xonsh
    _blitz_accent_rgb = _blitz_os.environ.get("BLITZ_THEME_ACCENT", "")
    _blitz_fg_rgb = _blitz_os.environ.get("BLITZ_THEME_FG", "")
    _blitz_muted_rgb = _blitz_os.environ.get("BLITZ_THEME_MUTED", "")
    _blitz_accent = f"\x1b[1;38;2;{_blitz_accent_rgb}m" if _blitz_accent_rgb else "\x1b[1m"
    _blitz_fg = f"\x1b[1;38;2;{_blitz_fg_rgb}m" if _blitz_fg_rgb else "\x1b[1m"
    _blitz_muted = f"\x1b[38;2;{_blitz_muted_rgb}m" if _blitz_muted_rgb else "\x1b[2m"
    _blitz_reset = "\x1b[0m"
    _blitz_version = _blitz_os.environ.get("BLITZ_VERSION", "")
    _blitz_version = f" {_blitz_version}" if _blitz_version else ""
    _blitz_shell = f"Xonsh {_blitz_xonsh.__version__}"
    _blitz_tip = _blitz_os.environ.get("BLITZ_TIP", "")
    _blitz_fits = bool(_blitz_tip) and _blitz_shutil.get_terminal_size().columns >= __COLUMN__ + len(_blitz_tip)
    __TOP__
    if _blitz_fits:
        __BESIDE__
    else:
        __PLAIN__
    __BOTTOM__
    if _blitz_tip and not _blitz_fits:
        __BELOW__
    del (
        _blitz_shutil,
        _blitz_xonsh,
        _blitz_accent_rgb,
        _blitz_fg_rgb,
        _blitz_muted_rgb,
        _blitz_accent,
        _blitz_fg,
        _blitz_muted,
        _blitz_reset,
        _blitz_version,
        _blitz_shell,
        _blitz_tip,
        _blitz_fits,
    )
del _blitz_os, _blitz_sys"#;
    let lines = lines(|name| format!("{{_blitz_{name}}}"));
    fill(TEMPLATE, &lines, "    ", |line| {
        format!("print(f\"{line}\")")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_rows_are_as_wide_as_the_text_column_allows() {
        for row in LOGO {
            assert_eq!(row.chars().count() + GAP.len(), TEXT_COLUMN, "{row:?}");
        }
    }

    #[test]
    fn every_shell_fills_its_template_with_the_logo_and_tip() {
        for shell in [
            "blitz.powershell/pwsh",
            "blitz.powershell/windows-powershell",
            "blitz.nushell/nu",
            "blitz.xonsh/xonsh",
        ] {
            let script = snippet(shell).expect(shell);
            assert!(LOGO.iter().all(|row| script.contains(row)), "{shell}");
            assert!(script.contains("BLITZ_TIP"), "{shell}");
            for mark in ["TOP", "BOTTOM", "BESIDE", "PLAIN", "BELOW", "COLUMN"] {
                assert!(!script.contains(&format!("__{mark}__")), "{shell}: {mark}");
            }
        }
    }

    #[test]
    fn tips_follow_the_settings_and_platform() {
        // Arrange
        let mut settings = Settings::default();
        settings.terminal.open_command = false;
        // Act
        let other = tips(&settings, false);
        let mac = tips(&settings, true);
        // Assert
        assert!(other.iter().all(|(text, _)| *text != Text::TipOpenFile));
        assert!(other.iter().all(|(text, _)| *text != Text::TipAskAi));
        assert!(other.contains(&(Text::TipSplit, "Alt+Shift+D")));
        assert!(mac.contains(&(Text::TipSplit, "Cmd+D")));
    }
}
