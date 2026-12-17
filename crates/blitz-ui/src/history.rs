//! Read the launched shell's saved history only when requested. Never infer commands from
//! terminal input or output. The shell decides which commands to save.
use blitz_core::Launch;
use std::{
    collections::HashSet,
    env,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::PathBuf,
};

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
        if line.len() <= 4096 && !line.trim().is_empty() && !line.contains(char::is_control) {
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
}
