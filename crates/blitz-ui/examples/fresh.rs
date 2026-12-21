//! Launches Blitz temporarily like a fresh install without modifying the user's real config,
//! data, plugins, downloads, logs, or session server.
//!
//! ```text
//! cargo run --locked -q -p blitz-ui --example fresh -- [args...]
//! ```
//!
//! All temporary state lives under the system temp directory and is removed after Blitz exits.

use std::{
    fs,
    path::PathBuf,
    process::{Command, ExitCode},
    time::{SystemTime, UNIX_EPOCH},
};

fn main() -> ExitCode {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("blitz-fresh-{}-{stamp}", std::process::id()));
    let config = root.join("config");
    let data = root.join("data");
    let server = root.join("server");
    for dir in [&config, &data, &server] {
        if let Err(err) = fs::create_dir_all(dir) {
            eprintln!("could not create {}: {err}", dir.display());
            let _ = fs::remove_dir_all(&root);
            return ExitCode::FAILURE;
        }
    }

    let Some(blitz) = blitz_binary() else {
        eprintln!("could not locate the blitz executable next to this example");
        let _ = fs::remove_dir_all(&root);
        return ExitCode::FAILURE;
    };

    eprintln!("Launching fresh profile in {}", root.display());
    let status = Command::new(&blitz)
        .args(std::env::args().skip(1))
        .env("BLITZ_CONFIG_DIR", &config)
        .env("BLITZ_DATA_DIR", &data)
        .env("BLITZ_SERVER_DIR", &server)
        .status();

    let code = match status {
        Ok(status) => {
            if status.success() {
                ExitCode::SUCCESS
            } else {
                status
                    .code()
                    .and_then(|c| u8::try_from(c).ok())
                    .map_or(ExitCode::FAILURE, ExitCode::from)
            }
        }
        Err(err) => {
            eprintln!("could not launch {}: {err}", blitz.display());
            ExitCode::FAILURE
        }
    };

    if let Err(err) = fs::remove_dir_all(&root) {
        eprintln!(
            "temporary profile left at {} ({err}); remove it once the session server exits",
            root.display()
        );
    }
    code
}

fn blitz_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let target_dir = exe.parent()?.parent()?;
    let name = format!("blitz{}", std::env::consts::EXE_SUFFIX);
    let candidate = target_dir.join(name);
    candidate.is_file().then_some(candidate)
}
