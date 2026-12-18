//! Resets Blitz to a fresh install for this user: settings, preferences, the saved window,
//! installed plugins, downloads, logs, the session server's folder and the keys Blitz keeps in
//! the credential store. `BLITZ_CONFIG_DIR` and `BLITZ_DATA_DIR` are honored, so a test
//! profile is reset instead of the real one.
//!
//! ```text
//! cargo run -p blitz-ui --example reset -- [--keep-downloads] [--dry-run]
//! ```
//!
//! It refuses while Blitz or its session server runs, because their shells would end.

use std::{
    io,
    path::Path,
    process::{Command, ExitCode},
};

const PROGRAMS: [&str; 2] = ["blitz", "blitz-server"];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let keep_downloads = args.iter().any(|arg| arg == "--keep-downloads");
    let dry = args.iter().any(|arg| arg == "--dry-run");
    if let Some(unknown) = args
        .iter()
        .find(|arg| !matches!(arg.as_str(), "--keep-downloads" | "--dry-run"))
    {
        eprintln!("unknown argument {unknown}; expected --keep-downloads or --dry-run");
        return ExitCode::FAILURE;
    }
    let running: Vec<&str> = PROGRAMS.into_iter().filter(|name| runs(name)).collect();
    if !running.is_empty() {
        eprintln!(
            "{} still running. Quit Blitz, then reset again.",
            running.join(" and ")
        );
        return ExitCode::FAILURE;
    }

    let Some(data) = blitz_fetch::Store::data_dir() else {
        eprintln!("no local data folder");
        return ExitCode::FAILURE;
    };
    let mut failed = false;
    // Keys first: they are named after the data folder.
    for user in [
        format!("history-key {}", data.join("workspace").display()),
        format!("openrouter-key {}", data.display()),
    ] {
        let name = user.split(' ').next().unwrap_or_default();
        if dry {
            println!("would delete credential {name}");
            continue;
        }
        match keyring::Entry::new("Blitz", &user).and_then(|entry| entry.delete_credential()) {
            Ok(()) => println!("deleted credential {name}"),
            Err(keyring::Error::NoEntry) => {}
            Err(err) => {
                eprintln!("could not delete credential {name}: {err}");
                failed = true;
            }
        }
    }

    let mut folders = Vec::new();
    folders.extend(blitz_settings::config_dir());
    if keep_downloads {
        match std::fs::read_dir(&data) {
            Ok(entries) => folders.extend(
                entries
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|path| !path.ends_with("downloads")),
            ),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                eprintln!("could not read {}: {err}", data.display());
                failed = true;
            }
        }
    } else {
        folders.push(data);
    }
    if let Ok(endpoint) = blitz_ipc::Endpoint::locate() {
        folders.push(endpoint.dir().to_path_buf());
        if let Ok(elevated) = endpoint.elevated() {
            folders.push(elevated.dir().to_path_buf());
        }
    }
    folders.sort();
    folders.dedup();
    for path in folders {
        failed |= !remove(&path, dry);
    }
    if failed {
        ExitCode::FAILURE
    } else if dry {
        ExitCode::SUCCESS
    } else {
        println!("Blitz starts as a fresh install next time.");
        ExitCode::SUCCESS
    }
}

/// Removes a file or folder; a missing one is already reset.
fn remove(path: &Path, dry: bool) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return true;
    };
    // A mistyped BLITZ_DATA_DIR or BLITZ_CONFIG_DIR must not take a home or drive with it.
    let home = std::env::home_dir();
    if !path.is_absolute()
        || path.components().count() < 3
        || home.as_deref().is_some_and(|home| home.starts_with(path))
    {
        eprintln!("refusing to delete {}", path.display());
        return false;
    }
    if dry {
        println!("would delete {}", path.display());
        return true;
    }
    let result = if meta.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    };
    match result {
        Ok(()) => {
            println!("deleted {}", path.display());
            true
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => true,
        Err(err) => {
            eprintln!("could not delete {}: {err}", path.display());
            false
        }
    }
}

/// Whether a process of this user runs the program.
#[cfg(windows)]
fn runs(name: &str) -> bool {
    let image = format!("{name}.exe");
    Command::new("tasklist")
        .args(["/FI", &format!("IMAGENAME eq {image}"), "/FO", "CSV", "/NH"])
        .output()
        .is_ok_and(|out| {
            String::from_utf8_lossy(&out.stdout)
                .to_lowercase()
                .contains(&format!("\"{image}\""))
        })
}

/// Whether a process of this user runs the program.
#[cfg(unix)]
fn runs(name: &str) -> bool {
    let user = std::env::var("USER").unwrap_or_default();
    let mut command = Command::new("pgrep");
    if !user.is_empty() {
        command.args(["-u", &user]);
    }
    command
        .args(["-x", name])
        .output()
        .is_ok_and(|out| out.status.success())
}
