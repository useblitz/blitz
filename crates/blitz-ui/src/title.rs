//! Tab titles from shell window titles.
//!
//! Windows consoles title a window with the full executable path, such as
//! `C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe`, and `cmd.exe` appends the
//! running command after ` - `. A path says little in a 180 px tab, so a leading executable
//! path becomes the shell's familiar name and the rest of the title is kept.

use std::{borrow::Cow, path::Path};

/// The familiar name for a shell executable stem.
pub(super) fn shell_name(stem: &str) -> Cow<'_, str> {
    match stem.to_ascii_lowercase().as_str() {
        "pwsh" | "powershell" => "PowerShell".into(),
        "cmd" => "Command Prompt".into(),
        "nu" => "Nushell".into(),
        "xonsh" => "Xonsh".into(),
        "wsl" => "WSL".into(),
        _ => stem.into(),
    }
}

/// The title to show for a tab, given the shell's raw title and the launched executable.
pub(super) fn display<'a>(raw: &'a str, shell: &Path) -> Cow<'a, str> {
    // The terminal caps OSC titles. A long managed installation path can be cut off
    // before its executable name, so recognize the prefix of the actual launch path.
    let truncated = raw.chars().count() == 128 && shell.to_string_lossy().starts_with(raw);
    // Nushell titles the tab with its current directory, which is just `~` at home.
    if raw.trim().is_empty() || raw.trim() == "~" || truncated {
        let raw_shell = shell.to_string_lossy();
        let file = raw_shell.rsplit(['\\', '/']).next().unwrap_or(&raw_shell);
        let stem = Path::new(file)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        return Cow::Owned(shell_name(&stem).into_owned());
    }
    let absolute = raw.get(1..3) == Some(":\\") || raw.starts_with("\\\\");
    // ASCII lowercasing keeps byte offsets, so `end` indexes `raw` too.
    let Some(end) = raw.to_ascii_lowercase().find(".exe").filter(|_| absolute) else {
        return Cow::Borrowed(raw);
    };
    let path = &raw[..end];
    let stem = path.rsplit(['\\', '/']).next().unwrap_or(path);
    Cow::Owned(format!("{}{}", shell_name(stem), &raw[end + 4..]))
}

pub(super) fn automatic(mode: &str, raw: &str, shell: &Path, cwd: Option<&Path>) -> String {
    let name = || display("", shell).into_owned();
    let folder = || {
        cwd.map(|path| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
        })
    };
    match mode {
        "shell" => name(),
        "folder" => folder().map_or_else(name, Cow::into_owned),
        "path" => cwd.map_or_else(name, |p| p.display().to_string()),
        "shell-folder" => folder().map_or_else(name, |f| format!("{} · {f}", name())),
        _ => display(raw, shell).into_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_sources_fall_back_to_the_shell_when_no_directory_is_known() {
        let title = |mode, cwd| super::automatic(mode, "build", Path::new("pwsh"), cwd);
        let cwd = Some(Path::new("work/blitz"));
        assert_eq!(title("automatic", cwd), "build");
        assert_eq!(title("folder", cwd), "blitz");
        assert_eq!(title("shell-folder", cwd), "PowerShell · blitz");
        assert_eq!(title("path", None), "PowerShell");
    }

    #[test]
    fn executable_paths_become_shell_names() {
        let shell = Path::new("powershell.exe");
        let windows = r"C:\WINDOWS\System32\WindowsPowerShell\v1.0\powershell.exe";
        assert_eq!(display(windows, shell), "PowerShell");
        assert_eq!(
            display(r"C:\WINDOWS\system32\cmd.exe - ping localhost", shell),
            "Command Prompt - ping localhost"
        );
        assert_eq!(display(r"\\server\tools\htop.EXE", shell), "htop");
    }

    #[test]
    fn a_truncated_managed_path_still_names_the_shell() {
        let path = format!("C:/Users/{}/pwsh.exe", "a".repeat(150));
        assert_eq!(display(&path[..128], Path::new(&path)), "PowerShell");
    }

    #[test]
    fn other_titles_pass_through() {
        let shell = Path::new("/bin/zsh");
        assert_eq!(display("vim notes.exe.md", shell), "vim notes.exe.md");
        assert_eq!(display("~/code: cargo build", shell), "~/code: cargo build");
        assert_eq!(display("", shell), "zsh");
        assert_eq!(display("  ", Path::new("pwsh.exe")), "PowerShell");
        assert_eq!(display("~", Path::new(r"C:\nu.exe")), "Nushell");
        assert_eq!(display("", Path::new("/blitz/python/bin/xonsh")), "Xonsh");
    }
}
