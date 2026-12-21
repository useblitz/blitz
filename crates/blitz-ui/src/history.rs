//! Read the launched shell's saved history only when requested. Never infer commands from
//! terminal input or output. The shell decides which commands to save.
use blitz_core::Launch;
use gpui::Global;
use std::{
    collections::HashSet,
    env,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

const MAX_DIRECTORIES: usize = 500;
const MAX_ENTRY_BYTES: usize = 4096;

#[derive(Clone, Copy, PartialEq)]
enum Format {
    PowerShell,
    Nu,
    Bash,
    Zsh,
}

fn source(launch: &Launch) -> Option<(Format, PathBuf)> {
    let program = launch.program.file_stem()?.to_str()?.to_ascii_lowercase();
    match program.as_str() {
        "pwsh" | "powershell" => {
            let folder = if let Some((_, profile)) =
                launch.env.iter().find(|(k, _)| k == "BLITZ_SHELL_PROFILE")
            {
                return Some((
                    Format::PowerShell,
                    PathBuf::from(profile).join("history.txt"),
                ));
            } else if cfg!(windows) {
                PathBuf::from(env::var_os("APPDATA")?)
                    .join("Microsoft/Windows/PowerShell/PSReadLine")
            } else {
                env::var_os("XDG_DATA_HOME")
                    .map(PathBuf::from)
                    .or_else(|| env::home_dir().map(|p| p.join(".local/share")))?
                    .join("powershell/PSReadLine")
            };
            Some((Format::PowerShell, folder.join("ConsoleHost_history.txt")))
        }
        "nu" => {
            let args = launch.args.windows(2).find(|a| a[0] == "--config-home")?;
            Some((Format::Nu, PathBuf::from(&args[1]).join("history.txt")))
        }
        "bash" => Some((Format::Bash, env::home_dir()?.join(".bash_history"))),
        "zsh" => Some((Format::Zsh, env::home_dir()?.join(".zsh_history"))),
        _ => None,
    }
}

pub fn read(launch: &Launch) -> io::Result<Vec<String>> {
    let (format, path) = source(launch).ok_or(io::ErrorKind::Unsupported)?;
    let mut file = File::open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    const LIMIT: u64 = 512 * 1024;
    let start = metadata.len().saturating_sub(LIMIT);
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(metadata.len() - start).read_to_end(&mut bytes)?;
    Ok(entries(format, &bytes, start != 0))
}

fn entries(format: Format, bytes: &[u8], truncated: bool) -> Vec<String> {
    let mut lines = Vec::new();
    let mut continuing = false;
    for (index, raw) in bytes.split(|&b| b == b'\n').enumerate() {
        let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
        let previous = continuing;
        continuing = match format {
            Format::PowerShell => raw.ends_with(b"\x60"),
            Format::Zsh | Format::Bash => raw.ends_with(b"\\"),
            Format::Nu => false,
        };
        if previous || continuing || (truncated && index == 0) {
            continue;
        }
        let Ok(line) = std::str::from_utf8(raw) else {
            continue;
        };
        let mut line = line.trim_start_matches('\u{feff}');
        match format {
            Format::Zsh => {
                if let Some((stamp, command)) =
                    line.strip_prefix(": ").and_then(|s| s.split_once(';'))
                    && stamp.contains(':')
                    && stamp.bytes().all(|b| b.is_ascii_digit() || b == b':')
                {
                    line = command;
                }
            }
            Format::Bash
                if line
                    .strip_prefix('#')
                    .is_some_and(|s| s.parse::<u64>().is_ok()) =>
            {
                continue;
            }
            Format::Nu if line.contains(r"<\n>") => continue,
            _ => {}
        }
        if line.len() <= MAX_ENTRY_BYTES
            && !line.trim().is_empty()
            && !line.contains(char::is_control)
        {
            lines.push(line);
        }
    }
    let mut seen = HashSet::new();
    lines
        .into_iter()
        .rev()
        .filter(|s| seen.insert(*s))
        .take(500)
        .map(String::from)
        .collect()
}

/// Recent working directories reported by shells, shared across windows.
#[derive(Clone)]
pub struct Directories {
    inner: Arc<Mutex<DirectoryStore>>,
}

impl Global for Directories {}

struct DirectoryStore {
    entries: Vec<String>,
    path: Option<PathBuf>,
}

impl Directories {
    /// Loads saved directories from the application data folder, or starts empty.
    pub fn load() -> Self {
        let path = blitz_fetch::Store::data_dir().map(|dir| dir.join("directories.json"));
        Self::from_path(path)
    }

    fn from_path(path: Option<PathBuf>) -> Self {
        let entries = path
            .as_deref()
            .and_then(|file| fs::read(file).ok())
            .and_then(|bytes| serde_json::from_slice::<Vec<String>>(&bytes).ok())
            .map(sanitize_directories)
            .unwrap_or_default();
        Self {
            inner: Arc::new(Mutex::new(DirectoryStore { entries, path })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, DirectoryStore> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns visited directories, newest first.
    pub fn list(&self) -> Vec<String> {
        self.lock().entries.clone()
    }

    /// Records a visited directory at the front of the history.
    /// Returns the file path and updated entries when a change should be saved.
    pub fn record(&self, dir: &Path) -> Option<(PathBuf, Vec<String>)> {
        let entry = clean_directory(dir.to_str()?)?;
        let mut store = self.lock();
        if store
            .entries
            .first()
            .is_some_and(|first| same_directory(first, &entry))
        {
            return None;
        }
        store.entries.retain(|old| !same_directory(old, &entry));
        store.entries.insert(0, entry);
        store.entries.truncate(MAX_DIRECTORIES);
        store.path.clone().map(|path| (path, store.entries.clone()))
    }

    /// Persists directory history atomically to `path`.
    pub fn save(path: &Path, entries: &[String]) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(entries).map_err(io::Error::other)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, &json)?;
        fs::rename(&temp, path).inspect_err(|_| {
            let _ = fs::remove_file(&temp);
        })
    }
}

fn clean_directory(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_ENTRY_BYTES || trimmed.contains(char::is_control) {
        return None;
    }
    Some(trimmed.to_owned())
}

fn same_directory(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn sanitize_directories(raw: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for entry in raw {
        let Some(entry) = clean_directory(&entry) else {
            continue;
        };
        if !out.iter().any(|old: &String| same_directory(old, &entry)) {
            out.push(entry);
            if out.len() >= MAX_DIRECTORIES {
                break;
            }
        }
    }
    out
}

/// Builds a shell-appropriate `cd` command without a trailing newline.
pub fn cd_command(launch: &Launch, dir: &str) -> String {
    path_command(launch, "cd", dir, true)
}

/// Builds a shell-appropriate `open` command for a file without a trailing
/// newline. Blitz's `open` shim opens the file in its default application.
pub fn open_command(launch: &Launch, path: &str) -> String {
    path_command(launch, "open", path, false)
}

/// `verb` and the quoted `path`. Command Prompt's `cd` also gets `/d`, so another drive
/// is switched to.
fn path_command(launch: &Launch, verb: &str, path: &str, switch_drive: bool) -> String {
    let flag = if switch_drive && program(launch) == "cmd" {
        "/d "
    } else {
        ""
    };
    format!("{verb} {flag}{}", quote_path(launch, path))
}

/// The launch's program by name, such as `pwsh` or `nu`.
fn program(launch: &Launch) -> String {
    launch
        .program
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

/// `path` as one argument of the launch's shell, left bare where that is safe. Command
/// Prompt always gets a quoted path.
pub fn quote_path(launch: &Launch, path: &str) -> String {
    match program(launch).as_str() {
        "cmd" => format!("\"{path}\""),
        "pwsh" | "powershell" => {
            if is_simple_windows_path(path) {
                path.into()
            } else {
                // PowerShell takes typographic single quotes for plain ones.
                let mut quoted = String::from("'");
                for c in path.chars() {
                    if matches!(c, '\'' | '\u{2018}'..='\u{201b}') {
                        quoted.push(c);
                    }
                    quoted.push(c);
                }
                quoted.push('\'');
                quoted
            }
        }
        "nu" => {
            if is_simple_windows_path(path) {
                path.into()
            } else if !path.contains('\'') {
                format!("'{path}'")
            } else {
                let escaped = path.replace('\\', r"\\").replace('"', r#"\""#);
                format!("\"{escaped}\"")
            }
        }
        // Xonsh reads quoted words as Python strings, so `\n` in `C:\new` would be a newline.
        // Raw strings keep backslashes, but cannot end in one.
        "xonsh" => {
            if is_simple_windows_path(path) {
                path.into()
            } else if !path.ends_with('\\') && !path.contains('\'') {
                format!("r'{path}'")
            } else if !path.ends_with('\\') && !path.contains('"') {
                format!("r\"{path}\"")
            } else {
                let escaped = path.replace('\\', r"\\").replace('\'', r"\'");
                format!("'{escaped}'")
            }
        }
        _ => {
            if is_simple_posix_path(path) {
                path.into()
            } else {
                format!("'{}'", path.replace('\'', r"'\''"))
            }
        }
    }
}

fn is_simple_windows_path(path: &str) -> bool {
    !path.is_empty()
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '\\' | ':' | '.' | '_' | '-'))
}

fn is_simple_posix_path(path: &str) -> bool {
    !path.is_empty()
        && path
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recall_only_complete_printable_lines_newest_first() {
        let input = b"partial\none\r\ntwo\none\nx\x60\r\ny\nbad\x1b[A\n\xff\n";
        assert_eq!(entries(Format::PowerShell, input, true), ["one", "two"]);
        assert_eq!(entries(Format::Nu, b"a<\\n>b\nls", false), ["ls"]);
        assert_eq!(entries(Format::Bash, b"#123456\npwd\n", false), ["pwd"]);
        assert_eq!(
            entries(Format::Zsh, b": 100:0;git status\n", false),
            ["git status"]
        );
    }

    #[test]
    fn managed_profile_reads_only_the_bounded_tail() {
        let path = env::temp_dir().join(format!("blitz-history-{}", std::process::id()));
        std::fs::create_dir(&path).expect("temporary profile");
        let file = path.join("history.txt");
        let mut launch = Launch::new("pwsh");
        launch.env.push((
            "BLITZ_SHELL_PROFILE".into(),
            path.to_string_lossy().into_owned(),
        ));
        let mut sample = format!("outside tail\n{}", "older\n".repeat(100_000));
        sample.push_str("cargo test\ngit status\ncargo test\n");
        std::fs::write(&file, sample).expect("write fixture");
        let lines = read(&launch).expect("read profile");
        std::fs::remove_file(file).expect("remove fixture");
        std::fs::remove_dir(path).expect("remove profile");
        assert_eq!(lines, ["cargo test", "git status", "older"]);
    }

    #[test]
    fn isolated_powershell_uses_its_own_profile() {
        let mut launch = Launch::new("pwsh.exe");
        launch
            .env
            .push(("BLITZ_SHELL_PROFILE".into(), "private".into()));
        assert_eq!(
            source(&launch).map(|(_, p)| p),
            Some(PathBuf::from("private/history.txt"))
        );
        assert!(source(&Launch::new("cmd.exe")).is_none());
    }

    #[test]
    fn directory_history_deduplicates_newest_first_and_persists() {
        let dir = env::temp_dir().join(format!("blitz-dir-history-{}", std::process::id()));
        let file = dir.join("directories.json");
        let _ = fs::remove_dir_all(&dir);

        let store = Directories::from_path(Some(file.clone()));
        assert!(store.list().is_empty());

        let (path, entries) = store.record(Path::new("/work/alpha")).expect("first");
        Directories::save(&path, &entries).expect("save first");
        let (path, entries) = store.record(Path::new("/work/beta")).expect("second");
        Directories::save(&path, &entries).expect("save second");
        // Recording the current top entry is a no-op.
        assert!(store.record(Path::new("/work/beta")).is_none());
        // Recording an earlier entry moves it to the top.
        let (path, entries) = store.record(Path::new("/work/alpha")).expect("revisit");
        Directories::save(&path, &entries).expect("save revisit");
        // Control characters are rejected.
        assert!(store.record(Path::new("/bad\x1b[A")).is_none());

        let reloaded = Directories::from_path(Some(file));
        assert_eq!(reloaded.list(), ["/work/alpha", "/work/beta"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn powershell_doubles_typographic_quotes_too() {
        assert_eq!(
            quote_path(&Launch::new("pwsh"), "C:\\It\u{2019}s; calc"),
            "'C:\\It\u{2019}\u{2019}s; calc'"
        );
    }
    #[test]
    fn cd_command_quotes_paths_per_shell() {
        assert_eq!(
            cd_command(&Launch::new("pwsh.exe"), r"D:\code\blitzterm"),
            r"cd D:\code\blitzterm"
        );
        assert_eq!(
            cd_command(&Launch::new("pwsh"), r"C:\Users\O'Neil\My Docs"),
            r"cd 'C:\Users\O''Neil\My Docs'"
        );
        assert_eq!(
            cd_command(&Launch::new("cmd.exe"), r"D:\My Docs"),
            r#"cd /d "D:\My Docs""#
        );
        assert_eq!(
            cd_command(&Launch::new("nu"), r"C:\My Docs"),
            r"cd 'C:\My Docs'"
        );
        assert_eq!(
            cd_command(&Launch::new("nu"), r"C:\O'Neil\Docs"),
            r#"cd "C:\\O'Neil\\Docs""#
        );
        assert_eq!(
            cd_command(&Launch::new("bash"), "/home/user/my project"),
            "cd '/home/user/my project'"
        );
        assert_eq!(
            cd_command(&Launch::new("zsh"), "/home/o'neil"),
            r"cd '/home/o'\''neil'"
        );
    }

    #[test]
    fn xonsh_gets_raw_strings_so_backslashes_stay_literal() {
        let xonsh = Launch::new("C:/Blitz/python/xonsh.exe");
        assert_eq!(cd_command(&xonsh, r"C:\new\tab"), r"cd C:\new\tab");
        assert_eq!(cd_command(&xonsh, r"C:\My Docs"), r"cd r'C:\My Docs'");
        assert_eq!(
            cd_command(&xonsh, r"C:\O'Neil\x y"),
            r#"cd r"C:\O'Neil\x y""#
        );
        assert_eq!(
            cd_command(&xonsh, r#"C:\O'Neil "Q"\"#),
            r#"cd 'C:\\O\'Neil "Q"\\'"#
        );
        assert_eq!(
            open_command(
                &Launch::new("/blitz/python/bin/xonsh"),
                "/home/me/my notes.md"
            ),
            "open r'/home/me/my notes.md'"
        );
    }

    #[test]
    fn open_command_quotes_paths_per_shell_like_cd() {
        assert_eq!(
            open_command(&Launch::new("pwsh.exe"), r"D:\code\blitzterm\Cargo.toml"),
            r"open D:\code\blitzterm\Cargo.toml"
        );
        assert_eq!(
            open_command(&Launch::new("pwsh"), r"C:\Users\O'Neil\My Docs\a.txt"),
            r"open 'C:\Users\O''Neil\My Docs\a.txt'"
        );
        assert_eq!(
            open_command(&Launch::new("cmd.exe"), r"D:\My Docs\a.txt"),
            r#"open "D:\My Docs\a.txt""#
        );
        assert_eq!(
            open_command(&Launch::new("cmd.exe"), r"D:\a.txt"),
            r#"open "D:\a.txt""#
        );
        assert_eq!(
            open_command(&Launch::new("nu"), r"C:\My Docs\a.txt"),
            r"open 'C:\My Docs\a.txt'"
        );
        assert_eq!(
            open_command(&Launch::new("bash"), "/home/user/my project/a.txt"),
            "open '/home/user/my project/a.txt'"
        );
    }
}
