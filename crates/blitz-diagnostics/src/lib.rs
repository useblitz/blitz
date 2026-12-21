//! Local diagnostics. Only closed enums can cross this boundary, never formatted messages,
//! third-party logs, terminal buffers, error strings or launch arguments.
use blitz_core::SessionId;
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const LIMIT: usize = 1024 * 1024;
const KEEP: usize = 8;
const AGE: Duration = Duration::from_secs(7 * 86400);
const WINDOW: Duration = Duration::from_secs(5);

/// Each process owns a separate file.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Interactive client.
    Frontend,
    /// Unelevated session host.
    Server,
}

/// Allowlisted lifecycle events and failure categories.
#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum Event {
    Started,
    Stopped,
    ServerFailed,
    Connecting,
    Connected,
    ConnectionFailed,
    ServerStartFailed,
    ConnectTimeout,
    ConnectionRefused,
    ConnectionLost,
    HandshakeRejected,
    ProtocolMismatch,
    ClientConnected,
    ClientDisconnected,
    IpcWriteFailed,
    SpawnRequested,
    SpawnReceived,
    ShellStarted,
    ShellFailed,
    SessionCrashed,
    ShellNotFound,
    ShellAccessDenied,
    PtyReadFailed,
    ShellExited,
    ShellExitedUnsuccessfully,
    Attached,
    Detached,
    SessionMissing,
    CloseRequested,
    SessionClosed,
    InputRejected,
    PtyWriteFailed,
    FirstFrame,
    LaunchFailed,
    SettingsWarning,
    QueueOverflow,
}

/// Pipeline checkpoints. Only presence within a window is persisted.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
#[allow(missing_docs)]
pub enum Stage {
    InputQueued,
    InputAccepted,
    PtyWritten,
    PtyRead,
    OutputDequeued,
    FrameProduced,
    FrameQueued,
    FrameSent,
    FrameReceived,
    UiUpdated,
    Painted,
}

struct Logger {
    sender: SyncSender<Message>,
    activity: bool,
}
static LOGGER: OnceLock<Logger> = OnceLock::new();
static STOPPING: AtomicBool = AtomicBool::new(false);
static DROPPED: AtomicU64 = AtomicU64::new(0);

enum Message {
    Event(Instant, Option<u32>, Event),
    Activity(u32, Stage),
    Stop,
}

/// Keep alive until the main loop exits. Shutdown drains pending events.
pub struct Guard(Receiver<()>);
impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(logger) = LOGGER.get() {
            STOPPING.store(true, Ordering::Release);
            let _ = logger.sender.try_send(Message::Stop);
            // A broken filesystem must not hold up application shutdown indefinitely.
            let _ = self.0.recv_timeout(Duration::from_millis(250));
        }
    }
}

/// Start once at process entry. No file or thread is created in off mode.
pub fn start(role: Role, protocol: u32) -> Option<Guard> {
    let mode = std::env::var("BLITZ_LOG").unwrap_or_else(|_| {
        blitz_settings::config_dir()
            .and_then(|dir| fs::read_to_string(dir.join("settings.toml")).ok())
            .and_then(|text| blitz_settings::parse(&text).ok())
            .map_or("private", |loaded| loaded.settings.terminal.log_level)
            .to_owned()
    });
    if mode == "off" || LOGGER.get().is_some() {
        return None;
    }
    let activity = mode == "activity";
    let (sender, receiver) = mpsc::sync_channel(1024);
    let (done, finished) = mpsc::channel();
    thread::Builder::new()
        .name("blitz-diagnostics".into())
        .spawn(move || {
            let root = std::env::var_os("BLITZ_DATA_DIR")
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .or_else(|| {
                    let app = if cfg!(any(windows, target_os = "macos")) {
                        "Blitz"
                    } else {
                        "blitz"
                    };
                    dirs::data_local_dir().map(|dir| dir.join(app))
                });
            if let Some(root) = root {
                let _ = run(root.join("logs"), role, protocol, activity, receiver);
            }
            let _ = done.send(());
        })
        .ok()?;
    LOGGER.set(Logger { sender, activity }).ok()?;
    event(Event::Started);
    Some(Guard(finished))
}

fn submit(logger: &Logger, msg: Message) {
    if !STOPPING.load(Ordering::Acquire) && logger.sender.try_send(msg).is_err() {
        DROPPED.fetch_add(1, Ordering::Relaxed);
    }
}

/// Record a process-wide event.
pub fn event(kind: Event) {
    if let Some(log) = LOGGER.get() {
        submit(log, Message::Event(Instant::now(), None, kind));
    }
}

/// Correlate with the low 32 bits of a random session ID, never its full identifier.
pub fn session(id: SessionId, kind: Event) {
    if let Some(log) = LOGGER.get() {
        submit(log, Message::Event(Instant::now(), Some(id.0 as u32), kind));
    }
}

/// Mark a checkpoint without recording its timestamp, byte count or payload.
pub fn stage(id: SessionId, stage: Stage) {
    if let Some(log) = LOGGER.get().filter(|l| l.activity) {
        submit(log, Message::Activity(id.0 as u32, stage));
    }
}

struct Journal {
    dir: PathBuf,
    prefix: &'static str,
    file: File,
    size: usize,
    header: serde_json::Value,
}

fn open(dir: &Path, prefix: &str) -> io::Result<File> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        builder.mode(0o700);
        options.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Allow live readers but deny deletion until this writer closes.
        const FILE_SHARE_READ: u32 = 1;
        options.share_mode(FILE_SHARE_READ);
    }
    builder.create(dir)?;
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)?.flatten() {
        let name = entry.file_name();
        let Some(key) = name
            .to_str()
            .and_then(|n| n.strip_prefix(prefix))
            .and_then(|n| n.strip_suffix(".jsonl"))
        else {
            continue;
        };
        if key.len() != 16
            || !key.bytes().all(|b| b.is_ascii_hexdigit())
            || !entry.file_type()?.is_file()
        {
            continue;
        }
        files.push((entry.metadata()?.modified()?, entry.path()));
    }
    files.sort_unstable_by(|a, b| b.cmp(a));
    for (i, (modified, path)) in files.into_iter().enumerate() {
        if i >= KEEP - 1 || modified.elapsed().unwrap_or_default() >= AGE {
            // Another running Blitz may own an older file.
            if let Ok(file) = OpenOptions::new().write(true).open(&path)
                && file.try_lock().is_ok()
            {
                let _ = fs::remove_file(path);
            }
        }
    }
    let nonce = getrandom::u64().map_err(|_| io::Error::other("randomness unavailable"))?;
    let file = options.open(dir.join(format!("{prefix}{nonce:016x}.jsonl")))?;
    #[cfg(unix)]
    file.try_lock().map_err(io::Error::from)?;
    Ok(file)
}

impl Journal {
    fn write(&mut self, value: serde_json::Value) -> io::Result<()> {
        let mut line = serde_json::to_vec(&value)?;
        line.push(b'\n');
        if self.size + line.len() > LIMIT {
            self.file = open(&self.dir, self.prefix)?;
            self.size = 0;
        }
        if self.size == 0 {
            writeln!(self.file, "{}", self.header)?;
            self.size = self.header.to_string().len() + 1;
        }
        self.file.write_all(&line)?;
        self.size += line.len();
        Ok(())
    }
}

use serde_json::json;
type Activity = BTreeMap<u32, BTreeSet<Stage>>;

fn summarize(journal: &mut Journal, stages: &mut Activity, elapsed: u128) -> io::Result<()> {
    for (session, seen) in std::mem::take(stages) {
        journal.write(json!({"ms":elapsed,"session":session,"event":"activity","stages":seen}))?;
    }
    let dropped = DROPPED.swap(0, Ordering::Relaxed);
    if dropped > 0 {
        journal.write(json!({"ms":elapsed,"event":Event::QueueOverflow,"dropped":dropped}))?;
    }
    Ok(())
}

fn run(
    dir: PathBuf,
    role: Role,
    protocol: u32,
    activity: bool,
    receiver: Receiver<Message>,
) -> io::Result<()> {
    let start = Instant::now();
    let prefix = match role {
        Role::Frontend => "frontend-",
        Role::Server => "server-",
    };
    let header = json!({"schema":1,"role":role,"version":env!("CARGO_PKG_VERSION"),"protocol":protocol,
        "os":std::env::consts::OS,"arch":std::env::consts::ARCH,"activity":activity,
        "start_unix_ms":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()});
    let mut journal = Journal {
        file: open(&dir, prefix)?,
        dir,
        prefix,
        header,
        size: 0,
    };
    let mut stages = Activity::new();
    let mut next = start + WINDOW;
    loop {
        if Instant::now() >= next {
            summarize(&mut journal, &mut stages, start.elapsed().as_millis())?;
            next = Instant::now() + WINDOW;
        }
        let message = if STOPPING.load(Ordering::Acquire) {
            receiver
                .try_recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else if activity {
            receiver.recv_timeout(next.saturating_duration_since(Instant::now()))
        } else {
            receiver
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        };
        match message {
            Ok(Message::Event(at, id, event)) => {
                let ms = at.saturating_duration_since(start).as_millis();
                journal.write(json!({"ms":ms, "session":id, "event":event}))?;
            }
            Ok(Message::Activity(id, stage)) if activity => {
                stages.entry(id).or_default().insert(stage);
            }
            Ok(Message::Activity(..)) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Ok(Message::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    summarize(&mut journal, &mut stages, start.elapsed().as_millis())?;
    journal.write(json!({"ms":start.elapsed().as_millis(),"event":Event::Stopped}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_opt_in_activity_is_summarized_once_per_stage() -> io::Result<()> {
        for activity in [false, true] {
            let dir = tempfile::tempdir()?;
            let (tx, rx) = mpsc::sync_channel(10);
            tx.send(Message::Event(
                Instant::now(),
                Some(42),
                Event::ShellStarted,
            ))
            .expect("event");
            for _ in 0..3 {
                tx.send(Message::Activity(42, Stage::PtyRead))
                    .expect("checkpoint");
            }
            tx.send(Message::Stop).expect("shutdown");
            run(dir.path().into(), Role::Server, 3, activity, rx)?;
            let path = fs::read_dir(dir.path())?.next().expect("log")?.path();
            let text = fs::read_to_string(path)?;
            let rows = text
                .lines()
                .map(serde_json::from_str::<serde_json::Value>)
                .collect::<Result<Vec<_>, _>>()?;
            assert_eq!(rows[0]["schema"], 1);
            assert_eq!(rows[1]["event"], "shell_started");
            assert_eq!(rows[1]["session"], 42);
            assert_eq!(rows.last().expect("exit")["event"], "stopped");
            assert_eq!(rows.len(), if activity { 4 } else { 3 });
            if activity {
                assert_eq!(rows[2]["stages"], json!(["pty_read"]));
            }
            assert!(!text.contains(&dir.path().to_string_lossy().to_string()));
        }
        Ok(())
    }

    #[test]
    fn rotation_preserves_active_files_and_unrelated_entries() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let other = root.join("server-not-a-log.jsonl");
        fs::write(&other, "leave alone")?;
        let old = root.join("server-0000000000000000.jsonl");
        let file = File::create(&old)?;
        file.set_modified(SystemTime::now() - AGE - Duration::from_secs(60))?;
        drop(file);
        let active = open(root, "server-")?;
        assert!(!old.exists());
        let mut journal = Journal {
            dir: root.into(),
            prefix: "server-",
            file: open(root, "server-")?,
            size: 0,
            header: json!({"schema":1}),
        };
        for _ in 0..KEEP + 2 {
            journal.size = LIMIT;
            journal.write(json!({"event":"started"}))?;
        }
        assert_eq!(fs::read_to_string(other)?, "leave alone");
        assert!(active.metadata().is_ok());
        assert!(fs::read_dir(root)?.count() <= KEEP + 2);
        Ok(())
    }
}
