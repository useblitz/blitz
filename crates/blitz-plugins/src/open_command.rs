//! Cross-shell `open` command shims and launch wiring.
//!
//! When `terminal.open_command` is enabled, Blitz exposes an `open` command that opens files,
//! folders and URLs in their default application across shells:
//!
//! - On Windows, `<data_dir>/bin` holds `open.cmd` (for Command Prompt, PowerShell and Nushell)
//!   and a POSIX `open` wrapper (for Git Bash and MSYS2), prepended to `PATH`.
//! - On Linux and other Unix systems, `<data_dir>/bin/open` delegates to `xdg-open` (or `gio
//!   open`), prepended to `PATH`.
//! - On macOS, `/usr/bin/open` already provides this behavior natively, so `PATH` is left alone.
//! - For Nushell on every platform, an interactive `-e` definition forwards `open` to `^open` so
//!   Nushell's file-reading built-in does not shadow the command.

use std::{
    ffi::{OsStr, OsString},
    fs, io,
    path::{Path, PathBuf},
};

use blitz_core::Launch;

/// Nushell startup expression that forwards `open` to the external `open` command.
const NUSHELL_OPEN_WRAPPER: &str = "def --wrapped open [...args] { ^open ...$args }";

/// Windows batch shim for Command Prompt, PowerShell and Nushell.
#[cfg(windows)]
const WINDOWS_CMD_SHIM: &str = concat!(
    "@echo off\r\n",
    "setlocal\r\n",
    "if \"%~1\"==\"\" goto usage\r\n",
    "if \"%~1\"==\"--\" shift\r\n",
    "if \"%~1\"==\"\" goto usage\r\n",
    "set \"BLITZ_OPEN_STATUS=0\"\r\n",
    ":loop\r\n",
    "if \"%~1\"==\"\" exit /b %BLITZ_OPEN_STATUS%\r\n",
    "set \"BLITZ_OPEN_ARG=%~1\"\r\n",
    "if not \"%BLITZ_OPEN_ARG:://=%\"==\"%BLITZ_OPEN_ARG%\" goto open_url\r\n",
    "if not exist \"%~f1\" goto missing\r\n",
    "start \"\" \"%~f1\"\r\n",
    "if errorlevel 1 set \"BLITZ_OPEN_STATUS=1\"\r\n",
    "goto next\r\n",
    ":open_url\r\n",
    "start \"\" \"%~1\"\r\n",
    "if errorlevel 1 set \"BLITZ_OPEN_STATUS=1\"\r\n",
    "goto next\r\n",
    ":missing\r\n",
    "echo open: \"%~1\": No such file or directory 1>&2\r\n",
    "set \"BLITZ_OPEN_STATUS=1\"\r\n",
    ":next\r\n",
    "shift\r\n",
    "goto loop\r\n",
    ":usage\r\n",
    "echo usage: open ^<file^> [...] 1>&2\r\n",
    "exit /b 1\r\n",
);

/// POSIX wrapper on Windows for Git Bash and MSYS2 shells.
#[cfg(windows)]
const WINDOWS_SH_SHIM: &str = "\
#!/bin/sh
if [ \"$#\" -eq 0 ]; then
    printf 'usage: open <file> [...]\\n' >&2
    exit 1
fi
dir=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)
if command -v cygpath >/dev/null 2>&1; then
    cmd_script=$(cygpath -w \"$dir/open.cmd\")
else
    cmd_script=\"$dir/open.cmd\"
fi
exec cmd.exe //c \"$cmd_script\" \"$@\"
";

/// POSIX shim for Linux and other non-macOS Unix systems.
#[cfg(not(any(windows, target_os = "macos")))]
const UNIX_SH_SHIM: &str = "\
#!/bin/sh
if [ \"$#\" -eq 0 ]; then
    printf 'usage: open <file> [...]\\n' >&2
    exit 1
fi
if [ \"$1\" = \"--\" ]; then
    shift
    if [ \"$#\" -eq 0 ]; then
        printf 'usage: open <file> [...]\\n' >&2
        exit 1
    fi
fi
if command -v xdg-open >/dev/null 2>&1; then
    opener=\"xdg-open\"
elif command -v gio >/dev/null 2>&1; then
    opener=\"gio\"
else
    printf 'open: neither xdg-open nor gio was found on PATH\\n' >&2
    exit 127
fi
status=0
for target in \"$@\"; do
    case \"$target\" in
        *://*) ;;
        *)
            if [ ! -e \"$target\" ]; then
                printf 'open: %s: No such file or directory\\n' \"$target\" >&2
                status=1
                continue
            fi
            ;;
    esac
    if [ \"$opener\" = \"gio\" ]; then
        gio open -- \"$target\" </dev/null >/dev/null 2>&1 &
    else
        xdg-open \"$target\" </dev/null >/dev/null 2>&1 &
    fi
done
exit \"$status\"
";

/// Ensures the `open` command shim directory is ready under Blitz's data root.
///
/// Returns `Ok(None)` on macOS, where `/usr/bin/open` is built in, or when no data directory can
/// be located.
pub fn prepare_bin_dir() -> io::Result<Option<PathBuf>> {
    if cfg!(target_os = "macos") {
        return Ok(None);
    }
    let Some(dir) = blitz_fetch::Store::data_dir().map(|root| root.join("bin")) else {
        return Ok(None);
    };
    install_shims(&dir)?;
    Ok(Some(dir))
}

/// Writes the current platform's `open` shim files into `dir`, updating them only when changed.
pub fn install_shims(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    #[cfg(windows)]
    {
        write_if_changed(&dir.join("open.cmd"), WINDOWS_CMD_SHIM.as_bytes(), false)?;
        write_if_changed(&dir.join("open"), WINDOWS_SH_SHIM.as_bytes(), false)?;
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        write_if_changed(&dir.join("open"), UNIX_SH_SHIM.as_bytes(), true)?;
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn write_if_changed(path: &Path, content: &[u8], executable: bool) -> io::Result<()> {
    let unchanged = fs::read(path)
        .map(|existing| existing == content)
        .unwrap_or(false);
    if !unchanged {
        fs::write(path, content)?;
    }
    #[cfg(unix)]
    if executable {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(path)?.permissions().mode();
        if mode & 0o111 != 0o111 {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        }
    }
    #[cfg(not(unix))]
    let _ = executable;
    Ok(())
}

/// Configures `launch` so `open <file>` opens files in their default application.
pub fn apply(launch: &mut Launch, bin_dir: Option<&Path>) {
    if let Some(dir) = bin_dir {
        prepend_path(&mut launch.env, dir);
    }
    if is_nushell(&launch.program) && !has_nushell_wrapper(&launch.args) {
        // One -e holds both definitions: a launch may already carry one for Blitz's own
        // startup work, so extend that command instead of adding a second -e.
        if let Some(command) = launch
            .args
            .iter_mut()
            .skip_while(|arg| !matches!(arg.as_str(), "-e" | "--execute"))
            .nth(1)
        {
            command.push_str("; ");
            command.push_str(NUSHELL_OPEN_WRAPPER);
        } else if !has_nushell_command(&launch.args) {
            launch.args.push("-e".into());
            launch.args.push(NUSHELL_OPEN_WRAPPER.into());
        }
    }
}

fn is_path_key(key: &str) -> bool {
    if cfg!(windows) {
        key.eq_ignore_ascii_case("PATH")
    } else {
        key == "PATH"
    }
}

/// Puts `dir` first on the `PATH` in `env`, starting from Blitz's own `PATH` when `env` has
/// none, and removes later copies of it.
pub(crate) fn prepend_path(env: &mut Vec<(String, String)>, dir: &Path) {
    if let Some((_, existing)) = env.iter_mut().find(|(k, _)| is_path_key(k)) {
        if let Some(joined) = join_front(dir, OsStr::new(existing)) {
            *existing = joined;
        }
        return;
    }
    let (key, existing) = current_path();
    let joined = join_front(dir, &existing).unwrap_or_else(|| dir.to_string_lossy().into_owned());
    env.push((key, joined));
}

fn current_path() -> (String, OsString) {
    if cfg!(windows) {
        if let Some((key, value)) = std::env::vars_os()
            .find(|(key, _)| key.to_str().is_some_and(|k| k.eq_ignore_ascii_case("PATH")))
        {
            return (key.to_string_lossy().into_owned(), value);
        }
    } else if let Some(value) = std::env::var_os("PATH") {
        return ("PATH".into(), value);
    }
    ("PATH".into(), OsString::new())
}

fn join_front(dir: &Path, existing: &OsStr) -> Option<String> {
    let mut entries = vec![dir.to_path_buf()];
    for entry in std::env::split_paths(existing) {
        if !entry.as_os_str().is_empty() && entry != dir {
            entries.push(entry);
        }
    }
    std::env::join_paths(entries)
        .ok()
        .and_then(|joined| joined.into_string().ok())
}

fn is_nushell(program: &Path) -> bool {
    program
        .file_stem()
        .and_then(OsStr::to_str)
        .is_some_and(|stem| stem.eq_ignore_ascii_case("nu"))
}

fn has_nushell_command(args: &[String]) -> bool {
    args.iter()
        .any(|arg| matches!(arg.as_str(), "-c" | "--commands" | "-e" | "--execute"))
}

fn has_nushell_wrapper(args: &[String]) -> bool {
    args.iter().any(|arg| arg.contains(NUSHELL_OPEN_WRAPPER))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("blitz-open-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn apply_prepends_bin_dir_and_is_idempotent() {
        let bin = PathBuf::from(if cfg!(windows) {
            r"C:\Blitz\bin"
        } else {
            "/opt/blitz/bin"
        });
        let mut launch = Launch::new(if cfg!(windows) { "cmd.exe" } else { "/bin/sh" });
        apply(&mut launch, Some(&bin));
        let path = launch
            .env
            .iter()
            .find(|(k, _)| is_path_key(k))
            .map(|(_, v)| v.clone())
            .expect("PATH entry added");
        let first = std::env::split_paths(&path).next().expect("non-empty PATH");
        assert_eq!(first, bin);

        apply(&mut launch, Some(&bin));
        assert_eq!(launch.env.iter().filter(|(k, _)| is_path_key(k)).count(), 1);
        let path_after = launch
            .env
            .iter()
            .find(|(k, _)| is_path_key(k))
            .map(|(_, v)| v.clone())
            .expect("PATH entry kept");
        assert_eq!(
            std::env::split_paths(&path_after)
                .filter(|p| p == &bin)
                .count(),
            1
        );
    }

    #[test]
    fn apply_hooks_nushell_without_duplicating() {
        let mut launch = Launch {
            program: PathBuf::from(if cfg!(windows) { "nu.exe" } else { "nu" }),
            args: vec!["--config-home".into(), "/tmp/profile".into()],
            ..Launch::default()
        };
        apply(&mut launch, None);
        assert_eq!(
            launch.args,
            ["--config-home", "/tmp/profile", "-e", NUSHELL_OPEN_WRAPPER]
        );
        // Applying again does not duplicate the -e flag.
        apply(&mut launch, None);
        assert_eq!(launch.args.len(), 4);

        // Non-interactive -c invocations are left alone.
        let mut script = Launch {
            program: PathBuf::from("nu"),
            args: vec!["-c".into(), "echo hi".into()],
            ..Launch::default()
        };
        apply(&mut script, None);
        assert_eq!(script.args, ["-c", "echo hi"]);

        // An existing -e keeps its command and gains the wrapper in the same command.
        let mut sourced = Launch {
            program: PathBuf::from("nu"),
            args: vec!["-e".into(), "source $env.BLITZ_SHELL_INIT".into()],
            ..Launch::default()
        };
        apply(&mut sourced, None);
        assert_eq!(
            sourced.args,
            [
                "-e",
                &format!("source $env.BLITZ_SHELL_INIT; {NUSHELL_OPEN_WRAPPER}")
            ]
        );
        apply(&mut sourced, None);
        assert_eq!(sourced.args.len(), 2);
    }

    #[test]
    fn shims_install_and_report_usage_and_missing_files() {
        let dir = scratch("shims");
        install_shims(&dir).expect("install shims");

        #[cfg(windows)]
        {
            assert_eq!(
                fs::read_to_string(dir.join("open.cmd")).expect("read open.cmd"),
                WINDOWS_CMD_SHIM
            );
            assert_eq!(
                fs::read_to_string(dir.join("open")).expect("read open"),
                WINDOWS_SH_SHIM
            );

            // Missing arguments prints usage to stderr and exits 1.
            let usage = std::process::Command::new("cmd.exe")
                .args(["/d", "/c", &dir.join("open.cmd").to_string_lossy()])
                .output()
                .expect("run open.cmd");
            assert_eq!(usage.status.code(), Some(1));
            assert!(
                String::from_utf8_lossy(&usage.stderr).contains("usage: open"),
                "stderr was: {}",
                String::from_utf8_lossy(&usage.stderr)
            );

            // Missing file prints an error to stderr without opening a dialog and exits 1.
            let missing = std::process::Command::new("cmd.exe")
                .args([
                    "/d",
                    "/c",
                    &dir.join("open.cmd").to_string_lossy(),
                    "definitely-missing-file & (1).txt",
                ])
                .output()
                .expect("run open.cmd on missing file");
            assert_eq!(missing.status.code(), Some(1));
            assert!(
                String::from_utf8_lossy(&missing.stderr).contains("No such file or directory"),
                "stderr was: {}",
                String::from_utf8_lossy(&missing.stderr)
            );
        }

        #[cfg(not(any(windows, target_os = "macos")))]
        {
            assert_eq!(
                fs::read_to_string(dir.join("open")).expect("read open"),
                UNIX_SH_SHIM
            );
            let usage = std::process::Command::new(dir.join("open"))
                .output()
                .expect("run open");
            assert_eq!(usage.status.code(), Some(1));
            assert!(String::from_utf8_lossy(&usage.stderr).contains("usage: open"));
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
