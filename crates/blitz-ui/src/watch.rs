//! Tells when a file changed, from the system's file events.
//!
//! The folder is watched, not the file, so editors that save by replacing the file are heard.
//! Where watching fails, or a network drive sends no events, the file is still looked at now
//! and then.

use notify::{Event, EventKind, RecursiveMode, Watcher as _};
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

/// How often the file is looked at without a watcher.
const POLL: Duration = Duration::from_millis(500);
/// How often it is looked at beside the watcher, which some network drives never wake.
const BACKSTOP: Duration = Duration::from_secs(5);
/// A save is over once its events pause this long, or after [`SETTLE_LIMIT`].
const SETTLE: Duration = Duration::from_millis(50);
const SETTLE_LIMIT: Duration = Duration::from_millis(500);

/// Receives a message after `path`'s size or modification time changes. Changes that arrive
/// before the last message is taken make one. Dropping the receiver ends the watch.
pub(crate) fn changes(path: PathBuf) -> async_channel::Receiver<()> {
    watch(path, BACKSTOP)
}

fn watch(path: PathBuf, backstop: Duration) -> async_channel::Receiver<()> {
    let (changed, changes) = async_channel::bounded(1);
    let mut last = blitz_settings::stamp(&path);
    thread::spawn(move || {
        let (events, heard) = mpsc::channel();
        // Held for as long as the thread runs.
        let watcher = watcher(&path, events);
        let wait = if watcher.is_some() { backstop } else { POLL };
        while !changed.is_closed() {
            match heard.recv_timeout(wait) {
                Ok(()) => {
                    let limit = Instant::now() + SETTLE_LIMIT;
                    while Instant::now() < limit && heard.recv_timeout(SETTLE).is_ok() {}
                }
                Err(RecvTimeoutError::Timeout) => {}
                // No watcher holds the sender.
                Err(RecvTimeoutError::Disconnected) => thread::sleep(wait),
            }
            let stamp = blitz_settings::stamp(&path);
            if stamp != last {
                last = stamp;
                // Full means a message already waits.
                let _ = changed.try_send(());
            }
        }
    });
    changes
}

/// Watches the folder of `path`, and the folder of the file it links to.
fn watcher(path: &Path, events: mpsc::Sender<()>) -> Option<notify::RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
        // Reading the file must not count. An error may stand for missed events.
        if !matches!(&event, Ok(event) if matches!(event.kind, EventKind::Access(_))) {
            let _ = events.send(());
        }
    })
    .ok()?;
    let parent = path.parent()?;
    watcher.watch(parent, RecursiveMode::NonRecursive).ok()?;
    if let Ok(target) = std::fs::canonicalize(path)
        && let Some(linked) = target.parent()
    {
        // The same folder under another spelling is watched once by the system.
        let _ = watcher.watch(linked, RecursiveMode::NonRecursive);
    }
    Some(watcher)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_and_a_replacement_are_both_heard() -> std::io::Result<()> {
        // Arrange: a backstop too slow to explain either message.
        let dir = std::env::temp_dir().join(format!("blitz-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("settings.toml");
        std::fs::write(&file, "a")?;
        let changes = watch(file.clone(), Duration::from_secs(600));
        // The watcher starts on its own thread.
        thread::sleep(Duration::from_millis(500));
        let heard = || {
            let deadline = Instant::now() + Duration::from_secs(10);
            while changes.try_recv().is_err() {
                assert!(Instant::now() < deadline, "no change was reported");
                thread::sleep(Duration::from_millis(10));
            }
        };

        // Act and assert
        std::fs::write(&file, "ab")?;
        heard();
        let next = dir.join("settings.tmp");
        std::fs::write(&next, "abc")?;
        std::fs::rename(&next, &file)?;
        heard();
        std::fs::remove_dir_all(&dir)
    }
}
