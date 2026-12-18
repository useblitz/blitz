//! PTY sessions on Ghostty VT. A worker thread owns each terminal; the session server owns
//! the workers, so no Ghostty type crosses this crate's API.
mod output;
mod screen;
use anyhow::{Context, Result};
use async_channel::{Receiver, Sender};
pub use blitz_core::{Cell, Frame, Key, Launch, Mods, Run, View};
use blitz_diagnostics::{self as diag, Event as Log, Stage};
use ghostty_vt::key::{self as vt, Action, Encoder, Event as KeyEvent};
use ghostty_vt::terminal::{Event, ScrollViewport};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

/// The most history one session exports, newest lines first. Scrollback holds about this much
/// text, and the escape sequences for styles add to it.
pub const HISTORY_LIMIT: usize = 8 << 20;

enum Message {
    Output(Vec<u8>),
    Input(Vec<u8>),
    Key(Key, Mods),
    Find(String, i8),
    Scroll(i32, Option<(u16, u16)>),
    Resize(u16, u16),
    Export(Sender<Export>),
    Text(Cell, Cell, Sender<String>),
    Stop,
    #[cfg(windows)]
    Exited(Option<u32>),
}

/// A session's history and location, captured so a later session can continue from it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Export {
    /// Scrollback and screen as VT text with styles, at most [`HISTORY_LIMIT`] bytes.
    pub history: String,
    /// The local directory the shell last reported through OSC 7.
    pub cwd: Option<PathBuf>,
}

/// Dropping the owner stops the worker and reaps its child.
pub struct Session {
    tx: Sender<Message>,
}

/// A nonblocking handle and a coalescing receiver for the latest display frame.
impl Session {
    /// Spawn asynchronously. Launch errors arrive as a frame, so another tab can still open.
    /// `history` from an earlier [`Session::export`] is replayed into scrollback first.
    pub fn spawn(
        launch: Launch,
        cols: u16,
        rows: u16,
        history: Option<String>,
    ) -> (Self, Receiver<Arc<Frame>>) {
        Self::spawn_tracked(blitz_core::SessionId(0), launch, cols, rows, history)
    }

    /// Spawn with the server's random ID for content-free diagnostic correlation.
    pub fn spawn_tracked(
        id: blitz_core::SessionId,
        launch: Launch,
        cols: u16,
        rows: u16,
        history: Option<String>,
    ) -> (Self, Receiver<Arc<Frame>>) {
        let (tx, rx) = async_channel::bounded(256);
        let (frames, updates) = async_channel::bounded(1);
        let worker_tx = tx.clone();
        thread::spawn(move || {
            let size = dimensions(cols, rows);
            if let Err(err) = run(id, &launch, size, history, worker_tx, rx, &frames) {
                let reason = match err
                    .downcast_ref::<std::io::Error>()
                    .map(std::io::Error::kind)
                {
                    Some(std::io::ErrorKind::NotFound) => Log::ShellNotFound,
                    Some(std::io::ErrorKind::PermissionDenied) => Log::ShellAccessDenied,
                    _ => Log::ShellFailed,
                };
                diag::session(id, reason);
                let _ = frames.force_send(Arc::new(Frame {
                    error: Some(format!("{err:#}")),
                    ..Frame::default()
                }));
            }
        });
        (Self { tx }, updates)
    }

    /// Enqueue input. False means the session ended or its queue is saturated.
    pub fn input(&self, bytes: Vec<u8>) -> bool {
        self.tx.try_send(Message::Input(bytes)).is_ok()
    }

    /// Encode a special key against the modes currently set by the running program.
    pub fn key(&self, key: Key, mods: Mods) -> bool {
        self.tx.try_send(Message::Key(key, mods)).is_ok()
    }

    /// Request a new grid size.
    pub fn resize(&self, cols: u16, rows: u16) -> bool {
        self.tx.try_send(Message::Resize(cols, rows)).is_ok()
    }

    /// Update the output search or move between results.
    pub fn find(&self, pattern: String, step: i8) {
        let _ = self.tx.try_send(Message::Find(pattern, step));
    }
    /// Scroll by a signed number of lines, positive toward older output. With the pointer's
    /// column and row, a program that handles the wheel gets it instead of the history.
    pub fn scroll(&self, lines: i32, at: Option<(u16, u16)>) {
        let _ = self.tx.try_send(Message::Scroll(lines, at));
    }

    /// Capture history for a restore. A full-screen program is switched back to the normal
    /// screen to reach it, so export only a session that is about to end. The receiver closes
    /// without a value if the session has already ended.
    pub fn export(&self) -> Receiver<Export> {
        let (tx, rx) = async_channel::bounded(1);
        let _ = self.tx.try_send(Message::Export(tx));
        rx
    }

    /// Read plain text from `start` through `end`, whose rows count from the oldest one in the
    /// history. The receiver closes without a value if the session has ended.
    pub fn text(&self, start: Cell, end: Cell) -> Receiver<String> {
        let (tx, rx) = async_channel::bounded(1);
        let _ = self.tx.try_send(Message::Text(start, end, tx));
        rx
    }
}

/// The local path in an OSC 7 `file://` URL or a bare OSC 9 / OSC 1337 path. A remote host's
/// directory, as an SSH session reports it, is not a place to start a local shell, so other
/// hosts give None.
fn local_path(value: &str, host: Option<&str>) -> Option<PathBuf> {
    let Some(rest) = value.strip_prefix("file://") else {
        let path = value.trim().trim_matches('"');
        if path.is_empty() || path.chars().any(char::is_control) {
            return None;
        }
        let path = windows_drive(path);
        return PathBuf::from(path)
            .is_absolute()
            .then(|| PathBuf::from(path));
    };
    let slash = rest.find('/')?;
    let (name, path) = rest.split_at(slash);
    let local = name.is_empty()
        || name.eq_ignore_ascii_case("localhost")
        || host.is_none_or(|host| name.eq_ignore_ascii_case(host));
    if !local {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut iter = path.bytes();
    while let Some(byte) = iter.next() {
        if byte == b'%' {
            let hex = [iter.next()?, iter.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    let path = String::from_utf8(bytes).ok()?;
    Some(PathBuf::from(windows_drive(&path)))
}

/// Windows shells report `/C:/Users/me`, `/C:\\Users\\me` or `C:\\Users\\me`.
fn windows_drive(path: &str) -> &str {
    match path.as_bytes() {
        [b'/', drive, b':', ..] if cfg!(windows) && drive.is_ascii_alphabetic() => &path[1..],
        _ => path,
    }
}

/// This machine's name, as shells put it in OSC 7, when the environment gives it.
fn hostname() -> Option<String> {
    let name = if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()
    } else {
        std::env::var("HOSTNAME")
            .ok()
            .or_else(|| std::fs::read_to_string("/proc/sys/kernel/hostname").ok())
            .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
    };
    name.map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

impl Drop for Session {
    fn drop(&mut self) {
        self.tx.close();
    }
}

fn vt_key(key: Key) -> vt::Key {
    match key {
        Key::Enter => vt::Key::Enter,
        Key::Escape => vt::Key::Escape,
        Key::Tab => vt::Key::Tab,
        Key::Backspace => vt::Key::Backspace,
        Key::Delete => vt::Key::Delete,
        Key::Insert => vt::Key::Insert,
        Key::ArrowLeft => vt::Key::ArrowLeft,
        Key::ArrowRight => vt::Key::ArrowRight,
        Key::ArrowDown => vt::Key::ArrowDown,
        Key::ArrowUp => vt::Key::ArrowUp,
        Key::Home => vt::Key::Home,
        Key::End => vt::Key::End,
        Key::PageUp => vt::Key::PageUp,
        Key::PageDown => vt::Key::PageDown,
        Key::F1 => vt::Key::F1,
        Key::F2 => vt::Key::F2,
        Key::F3 => vt::Key::F3,
        Key::F4 => vt::Key::F4,
        Key::F5 => vt::Key::F5,
        Key::F6 => vt::Key::F6,
        Key::F7 => vt::Key::F7,
        Key::F8 => vt::Key::F8,
        Key::F9 => vt::Key::F9,
        Key::F10 => vt::Key::F10,
        Key::F11 => vt::Key::F11,
        Key::F12 => vt::Key::F12,
    }
}

fn vt_mods(mods: Mods) -> vt::Mods {
    let mut result = vt::Mods::empty();
    result.set(vt::Mods::SHIFT, mods.shift);
    result.set(vt::Mods::CTRL, mods.ctrl);
    result.set(vt::Mods::ALT, mods.alt);
    result
}

fn dimensions(cols: u16, rows: u16) -> PtySize {
    PtySize {
        cols: cols.clamp(2, 1000),
        rows: rows.clamp(1, 500),
        pixel_width: 0,
        pixel_height: 0,
    }
}

fn run(
    id: blitz_core::SessionId,
    launch: &Launch,
    mut size: PtySize,
    history: Option<String>,
    tx: Sender<Message>,
    rx: Receiver<Message>,
    frames: &Sender<Arc<Frame>>,
) -> Result<()> {
    let mut screen = screen::Screen::new(size.cols, size.rows)?;
    if let Some(history) = history.filter(|history| !history.is_empty()) {
        screen.restore(&history);
    }
    let host = hostname();
    let mut encoder = Encoder::new()?;
    let mut event = KeyEvent::new()?;
    let pair = native_pty_system().openpty(size)?;
    let mut read = pair.master.try_clone_reader()?;
    let mut write = pair.master.take_writer()?;
    let mut cmd = CommandBuilder::new(&launch.program);
    cmd.args(&launch.args);
    if let Some(dir) = launch.cwd.as_ref().filter(|dir| dir.is_dir()) {
        cmd.cwd(dir);
    }
    for (key, value) in &launch.env {
        cmd.env(key, value);
    }
    cmd.env("TERM", "xterm-256color");
    cmd.env("COLORTERM", "truecolor");
    cmd.env("TERM_PROGRAM", "Blitz");
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .with_context(|| format!("Could not launch {}", launch.program.display()))?;
    diag::session(id, Log::ShellStarted);
    let shell_pid = child.process_id();
    drop(pair.slave);
    let mut master = Some(pair.master);
    // ConPTY keeps the output pipe open after the shell exits. Release its master
    // on exit, while the reader continues draining the last bytes through EOF.
    #[cfg(windows)]
    let mut child = {
        let killer = child.clone_killer();
        let events = tx.clone();
        thread::spawn(move || {
            let code = child.wait().ok().map(|status| status.exit_code());
            let _ = events.send_blocking(Message::Exited(code));
        });
        killer
    };
    let mut exit_code = None;
    let output = tx.clone();
    thread::spawn(move || {
        let mut buf = [0; 16384];
        loop {
            let n = match read.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    if err.kind() != std::io::ErrorKind::BrokenPipe {
                        diag::session(id, Log::PtyReadFailed);
                    }
                    break;
                }
            };
            diag::stage(id, Stage::PtyRead);
            if output
                .send_blocking(Message::Output(buf[..n].to_vec()))
                .is_err()
            {
                break;
            }
        }
        let _ = output.send_blocking(Message::Stop);
    });
    // The writer must never block the parser. ConPTY can request a response before the prompt.
    let (writer, input) = async_channel::bounded::<Vec<u8>>(256);
    thread::spawn(move || {
        while let Ok(bytes) = input.recv_blocking() {
            if write.write_all(&bytes).and_then(|_| write.flush()).is_ok() {
                diag::stage(id, Stage::PtyWritten);
            } else {
                diag::session(id, Log::PtyWriteFailed);
                let _ = tx.send_blocking(Message::Stop);
                break;
            }
        }
    });
    let outcome = (|| -> Result<()> {
        while let Ok(first) = rx.recv_blocking() {
            if rx.is_closed() {
                break;
            }
            let mut stop = false;
            for msg in
                std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok()).take(31))
            {
                match msg {
                    Message::Output(mut data) => {
                        diag::stage(id, Stage::OutputDequeued);
                        screen.output(&mut data);
                    }
                    Message::Key(key, mods) => {
                        let mut bytes = Vec::new();
                        event
                            .set_action(Action::Press)
                            .set_key(vt_key(key))
                            .set_mods(vt_mods(mods));
                        encoder
                            .set_options_from_terminal(&screen.term)
                            .encode_to_vec(&event, &mut bytes)?;
                        screen.term.scroll_viewport(ScrollViewport::Bottom);
                        writer
                            .try_send(bytes)
                            .context("Shell key queue unavailable")?;
                    }
                    Message::Input(bytes) => {
                        screen.term.scroll_viewport(ScrollViewport::Bottom);
                        writer
                            .try_send(bytes)
                            .context("Shell input queue unavailable")?;
                    }
                    Message::Export(reply) => {
                        let export = screen.export(HISTORY_LIMIT)?;
                        let cwd = export.pwd.and_then(|url| local_path(&url, host.as_deref()));
                        let _ = reply.try_send(Export {
                            history: export.history,
                            cwd,
                        });
                    }
                    Message::Text(start, end, reply) => {
                        let _ = reply.try_send(screen.text(start, end).unwrap_or_default());
                    }
                    Message::Find(pattern, step) => screen.find(pattern, step)?,
                    Message::Scroll(lines, at) => {
                        let bytes = match at {
                            Some(at) => screen.wheel(lines, at)?,
                            None => None,
                        };
                        match bytes {
                            // A program too busy to read can miss a wheel step.
                            Some(bytes) => drop(writer.try_send(bytes)),
                            None => screen
                                .term
                                .scroll_viewport(ScrollViewport::Delta(-(lines as isize))),
                        }
                    }
                    Message::Resize(cols, rows) => {
                        let next = dimensions(cols, rows);
                        if (next.cols, next.rows) != (size.cols, size.rows) {
                            screen.term.resize(next.cols, next.rows, 8, 17)?;
                            if let Some(pty) = master.as_ref() {
                                pty.resize(next)?;
                            }
                            size = next;
                        }
                    }
                    #[cfg(windows)]
                    Message::Exited(code) => {
                        exit_code = code;
                        let console = master.take();
                        thread::spawn(move || drop(console));
                    }
                    Message::Stop => {
                        // EOF means every slave handle closed, so the shell is done.
                        #[cfg(not(windows))]
                        {
                            exit_code = child.wait().ok().map(|status| status.exit_code());
                        }
                        stop = true;
                        break;
                    }
                }
                for event in screen.term.events() {
                    if let Event::PtyWrite(bytes) = event {
                        writer
                            .try_send(bytes)
                            .context("Shell reply queue unavailable")?;
                    }
                }
            }
            let mut frame = screen.snapshot()?;
            frame.shell_pid = shell_pid;
            frame.cwd = screen.cwd(host.as_deref())?;
            if stop {
                diag::session(
                    id,
                    if exit_code.is_some_and(|c| c != 0) {
                        Log::ShellExitedUnsuccessfully
                    } else {
                        Log::ShellExited
                    },
                );
                frame.error = Some(match exit_code {
                    Some(0) | None => "Session ended".into(),
                    Some(code) => format!("Session ended with exit code {code}"),
                });
                frame.exit_code = exit_code;
                frame.ended = true;
                frame.cursor = None;
            }
            diag::stage(id, Stage::FrameProduced);
            if frames.force_send(Arc::new(frame)).is_err() || stop {
                break;
            }
        }
        Ok(())
    })();
    rx.close();
    drop(writer);
    if master.take().is_some() {
        let _ = child.kill();
    }
    #[cfg(not(windows))]
    child.wait()?;
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn observes_normal_shell_exit() {
        #[cfg(windows)]
        let program = "cmd.exe";
        #[cfg(not(windows))]
        let program = "/bin/sh";
        let (session, frames) = Session::spawn(Launch::new(program), 80, 24, None);
        assert!(session.input(b"exit\r".to_vec()));
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            assert!(Instant::now() < deadline, "no exit notification");
            if let Ok(frame) = frames.try_recv()
                && let Some(message) = &frame.error
            {
                assert_eq!(message, "Session ended");
                assert!(frame.ended);
                assert_eq!(frame.exit_code, Some(0));
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn osc7_urls_give_local_paths_only() {
        let host = Some("box");
        let path = local_path("file://box/tmp/a%20b", host);
        #[cfg(not(windows))]
        assert_eq!(path, Some(PathBuf::from("/tmp/a b")));
        #[cfg(windows)]
        {
            assert_eq!(path, Some(PathBuf::from("/tmp/a b")));
            assert_eq!(
                local_path("file://BOX/C:/Users/me", host),
                Some(PathBuf::from("C:/Users/me"))
            );
        }
        assert!(local_path("file:///srv", host).is_some());
        assert!(local_path("file://localhost/srv", host).is_some());
        assert_eq!(local_path("file://remote/srv", host), None);
        assert_eq!(local_path("file://box/bad%zz", host), None);
        assert_eq!(local_path("kitty-shell-cwd://box/srv", host), None);
        assert!(local_path("file://any/srv", None).is_some());
    }

    #[test]
    fn osc9_bare_and_quoted_paths_are_local() {
        #[cfg(windows)]
        {
            assert_eq!(
                local_path(r#""C:\Users\me""#, None),
                Some(PathBuf::from(r"C:\Users\me"))
            );
            assert_eq!(
                local_path(r"/C:\Users\me", None),
                Some(PathBuf::from(r"C:\Users\me"))
            );
            assert_eq!(
                local_path("/C:/Users/me", None),
                Some(PathBuf::from("C:/Users/me"))
            );
            assert_eq!(local_path(r"relative\path", None), None);
        }
        #[cfg(not(windows))]
        {
            assert_eq!(
                local_path("/tmp/project", None),
                Some("/tmp/project".into())
            );
            assert_eq!(local_path("relative/path", None), None);
        }
        assert_eq!(local_path("", None), None);
        assert_eq!(local_path("\"\"", None), None);
    }

    #[test]
    fn restored_history_is_exported_again() {
        #[cfg(windows)]
        let program = "cmd.exe";
        #[cfg(not(windows))]
        let program = "/bin/sh";
        let history = "\x1b[0mearlier output\r\nmore".to_owned();
        let (session, _frames) = Session::spawn(Launch::new(program), 80, 24, Some(history));
        let export = session
            .export()
            .recv_blocking()
            .expect("a running session exports");
        assert!(export.history.contains("earlier output\r\nmore"));
        drop(session);
    }

    #[test]
    fn reports_a_failing_exit_code() {
        #[cfg(windows)]
        let program = "cmd.exe";
        #[cfg(not(windows))]
        let program = "/bin/sh";
        let (session, frames) = Session::spawn(Launch::new(program), 80, 24, None);
        assert!(session.input(b"exit 3\r".to_vec()));
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            assert!(Instant::now() < deadline, "no exit notification");
            if let Ok(frame) = frames.try_recv()
                && frame.ended
            {
                assert_eq!(frame.exit_code, Some(3));
                assert_eq!(
                    frame.error.as_deref(),
                    Some("Session ended with exit code 3")
                );
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn shell_round_trip_resize_and_shutdown() {
        #[cfg(windows)]
        let (program, command) = ("cmd.exe", "echo BLITZ_%TERM_PROGRAM%");
        #[cfg(not(windows))]
        let (program, command) = ("/bin/sh", "echo BLITZ_$TERM_PROGRAM");
        let (session, frames) = Session::spawn(Launch::new(program), 80, 24, None);
        assert!(session.resize(100, 28));
        assert!(session.input(command.as_bytes().to_vec()));
        assert!(session.key(Key::Enter, Mods::default()));
        let deadline = Instant::now() + Duration::from_secs(12);
        loop {
            assert!(Instant::now() < deadline, "no shell output");
            if let Ok(frame) = frames.try_recv() {
                assert_eq!(frame.error, None);
                if frame.text().contains("BLITZ_Blitz") && frame.rows.len() == 28 {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        drop(session);
        while !frames.is_closed() {
            assert!(Instant::now() < deadline, "worker did not shut down");
            thread::sleep(Duration::from_millis(10));
        }
    }
}
