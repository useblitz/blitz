//! PTY sessions on Ghostty VT. A worker thread owns each terminal; the session server owns
//! the workers, so no Ghostty type crosses this crate's API.
mod graphics;
mod output;
mod screen;
use anyhow::{Context, Result};
use async_channel::{Receiver, Sender};
use base64::Engine as _;
pub use blitz_core::{Cell, Frame, Key, Launch, Mods, MouseAction, MouseButton, Run, View};
use blitz_diagnostics::{self as diag, Event as Log, Stage};
use ghostty_vt::key::{self as vt, Action, Encoder, Event as KeyEvent};
use ghostty_vt::terminal::{Event, ScrollViewport};
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

/// Maximum clipboard text bytes forwarded via OSC 52 (1 MiB).
pub const MAX_CLIPBOARD_BYTES: usize = 1 << 20;

/// Bounded side-channel events emitted by a session outside frame snapshots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// The running program wrote text to the clipboard via OSC 52.
    ClipboardWrite {
        /// UTF-8 text payload.
        text: String,
    },
    /// The running program asked to read the clipboard via OSC 52.
    ClipboardRead {
        /// Selection identifier (usually `"c"`).
        selection: String,
    },
}

/// Encodes an OSC 52 response payload for an approved clipboard read request.
pub fn encode_osc52_reply(selection: &str, text: &str) -> Vec<u8> {
    let sel: String = selection
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(16)
        .collect();
    let sel = if sel.is_empty() { "c" } else { &sel };
    let truncated = &text[..text.floor_char_boundary(text.len().min(MAX_CLIPBOARD_BYTES))];
    let encoded = base64::engine::general_purpose::STANDARD.encode(truncated.as_bytes());
    format!("\x1b]52;{sel};{encoded}\x07").into_bytes()
}

/// The most history one session exports, newest lines first. Scrollback holds about this much
/// text, and the escape sequences for styles add to it.
pub const HISTORY_LIMIT: usize = 8 << 20;

/// Output chunks buffered before the reader waits for the worker.
const OUTPUT_QUEUE_LIMIT: usize = 256;

/// Control messages buffered separately, so PTY output never occupies their capacity.
const CONTROL_QUEUE_LIMIT: usize = 256;

/// The least time between two frames. Output after a quiet moment shows at once; a flood is
/// drawn at this rate, which spares the work of frames no display would show. Windows may
/// round the wait up to its timer's 16 ms.
const FRAME_INTERVAL: Duration = Duration::from_millis(8);

enum Message {
    Input(Vec<u8>),
    Key(Key, Mods),
    Find(String, i8),
    Scroll(i32, Option<(u16, u16)>),
    Mouse {
        action: MouseAction,
        button: Option<MouseButton>,
        col: u16,
        row: u16,
        mods: Mods,
        any_pressed: bool,
    },
    Resize(u16, u16, Option<(u16, u16)>),
    Export(Sender<Export>),
    Text(Cell, Cell, Sender<String>),
    Stop,
    #[cfg(windows)]
    Exited(Option<u32>),
}

enum QueueItem {
    Output(Vec<u8>),
    End,
    Control(Message),
}

/// What the worker woke for.
enum Received {
    Item(QueueItem),
    /// The deadline passed with nothing queued.
    Due,
    Closed,
}

struct QueueState {
    items: VecDeque<QueueItem>,
    output: usize,
    control: usize,
    closed: bool,
}

/// A bounded FIFO shared by PTY output and session control. Output and control have separate
/// capacity budgets, so a busy program cannot fill the queue with output and reject input while
/// arrival order stays intact. Waiters only block until space or closure, never on each other.
struct SessionQueue {
    state: Mutex<QueueState>,
    ready: Condvar,
}

impl SessionQueue {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(QueueState {
                items: VecDeque::new(),
                output: 0,
                control: 0,
                closed: false,
            }),
            ready: Condvar::new(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, QueueState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn pop(state: &mut QueueState) -> Option<QueueItem> {
        let item = state.items.pop_front()?;
        match &item {
            QueueItem::Output(_) | QueueItem::End => state.output -= 1,
            QueueItem::Control(_) => state.control -= 1,
        }
        Some(item)
    }

    fn send_control(&self, message: Message) -> bool {
        let mut state = self.lock();
        if state.closed || state.control >= CONTROL_QUEUE_LIMIT {
            return false;
        }
        state.control += 1;
        state.items.push_back(QueueItem::Control(message));
        self.ready.notify_one();
        true
    }

    fn send_control_blocking(&self, message: Message) -> bool {
        let mut state = self.lock();
        while !state.closed && state.control >= CONTROL_QUEUE_LIMIT {
            state = self
                .ready
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        if state.closed {
            return false;
        }
        state.control += 1;
        state.items.push_back(QueueItem::Control(message));
        self.ready.notify_one();
        true
    }

    fn send_output(&self, bytes: Vec<u8>) -> bool {
        self.send_reader(QueueItem::Output(bytes))
    }

    fn send_end(&self) -> bool {
        self.send_reader(QueueItem::End)
    }

    fn send_reader(&self, item: QueueItem) -> bool {
        let mut state = self.lock();
        while !state.closed && state.output >= OUTPUT_QUEUE_LIMIT {
            state = self
                .ready
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        if state.closed {
            return false;
        }
        state.output += 1;
        state.items.push_back(item);
        self.ready.notify_one();
        true
    }

    fn try_recv(&self) -> Option<QueueItem> {
        let mut state = self.lock();
        let item = Self::pop(&mut state)?;
        self.ready.notify_all();
        Some(item)
    }

    /// Waits for the next item, or until `deadline` when there is one.
    fn recv(&self, deadline: Option<Instant>) -> Received {
        let mut state = self.lock();
        loop {
            if state.closed {
                return Received::Closed;
            }
            if let Some(item) = Self::pop(&mut state) {
                self.ready.notify_all();
                return Received::Item(item);
            }
            state = match deadline {
                None => self
                    .ready
                    .wait(state)
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Received::Due;
                    }
                    self.ready
                        .wait_timeout(state, left)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0
                }
            };
        }
    }

    fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        state.items.clear();
        state.output = 0;
        state.control = 0;
        self.ready.notify_all();
    }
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
    queue: Arc<SessionQueue>,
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
        let (session, frames, _events) = Self::spawn_with_events(id, launch, cols, rows, history);
        (session, frames)
    }

    /// Spawn with a side-channel receiver for clipboard writes and reads.
    pub fn spawn_with_events(
        id: blitz_core::SessionId,
        launch: Launch,
        cols: u16,
        rows: u16,
        history: Option<String>,
    ) -> (Self, Receiver<Arc<Frame>>, Receiver<SessionEvent>) {
        let (frames, updates) = async_channel::bounded(1);
        let (events_tx, events_rx) = async_channel::bounded(64);
        let queue = SessionQueue::new();
        let worker_queue = queue.clone();
        thread::spawn(move || {
            let size = dimensions(cols, rows);
            supervise(id, &worker_queue, &frames, || {
                run(
                    id,
                    &launch,
                    size,
                    history,
                    worker_queue.clone(),
                    &frames,
                    &events_tx,
                )
            });
        });
        (Self { queue }, updates, events_rx)
    }

    /// Enqueue input. False means the session ended or its queue is saturated.
    pub fn input(&self, bytes: Vec<u8>) -> bool {
        self.queue.send_control(Message::Input(bytes))
    }

    /// Encode a special key against the modes currently set by the running program.
    pub fn key(&self, key: Key, mods: Mods) -> bool {
        self.queue.send_control(Message::Key(key, mods))
    }

    /// Request a new grid size.
    pub fn resize(&self, cols: u16, rows: u16) -> bool {
        self.queue.send_control(Message::Resize(cols, rows, None))
    }

    /// Like [`Session::resize`], also setting the size of a cell in the frontend's device
    /// pixels. Programs ask for it to size the images they draw.
    pub fn resize_with_cell(&self, cols: u16, rows: u16, cell: (u16, u16)) -> bool {
        self.queue
            .send_control(Message::Resize(cols, rows, Some(cell)))
    }

    /// Update the output search or move between results.
    pub fn find(&self, pattern: String, step: i8) {
        let _ = self.queue.send_control(Message::Find(pattern, step));
    }
    /// Scroll by a signed number of lines, positive toward older output. With the pointer's
    /// column and row, a program that handles the wheel gets it instead of the history.
    pub fn scroll(&self, lines: i32, at: Option<(u16, u16)>) {
        let _ = self.queue.send_control(Message::Scroll(lines, at));
    }

    /// Forward a pointer press, release, or motion event to a program tracking the mouse.
    pub fn mouse(
        &self,
        action: MouseAction,
        button: Option<MouseButton>,
        col: u16,
        row: u16,
        mods: Mods,
        any_pressed: bool,
    ) -> bool {
        self.queue.send_control(Message::Mouse {
            action,
            button,
            col,
            row,
            mods,
            any_pressed,
        })
    }

    /// Capture history for a restore. A full-screen program is switched back to the normal
    /// screen to reach it, so export only a session that is about to end. The receiver closes
    /// without a value if the session has already ended.
    pub fn export(&self) -> Receiver<Export> {
        let (tx, rx) = async_channel::bounded(1);
        let _ = self.queue.send_control(Message::Export(tx));
        rx
    }

    /// Read plain text from `start` through `end`, whose rows count from the oldest one in the
    /// history. The receiver closes without a value if the session has ended.
    pub fn text(&self, start: Cell, end: Cell) -> Receiver<String> {
        let (tx, rx) = async_channel::bounded(1);
        let _ = self.queue.send_control(Message::Text(start, end, tx));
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
        self.queue.close();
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

/// Runs a session's worker and shows in its frames why it stopped, if it failed. A panic ends
/// this session alone.
fn supervise(
    id: blitz_core::SessionId,
    queue: &SessionQueue,
    frames: &Sender<Arc<Frame>>,
    work: impl FnOnce() -> Result<()>,
) {
    // Nothing the worker shares outlives a panic in a broken state: the queue only closes, and
    // its lock ignores poisoning.
    let error = match catch_unwind(AssertUnwindSafe(work)) {
        Ok(Ok(())) => return,
        Ok(Err(err)) => {
            let reason = match err
                .downcast_ref::<std::io::Error>()
                .map(std::io::Error::kind)
            {
                Some(std::io::ErrorKind::NotFound) => Log::ShellNotFound,
                Some(std::io::ErrorKind::PermissionDenied) => Log::ShellAccessDenied,
                _ => Log::ShellFailed,
            };
            diag::session(id, reason);
            format!("{err:#}")
        }
        Err(_) => {
            diag::session(id, Log::SessionCrashed);
            "The terminal for this session crashed".into()
        }
    };
    queue.close();
    let _ = frames.force_send(Arc::new(Frame {
        error: Some(error),
        ..Frame::default()
    }));
}

/// Closes the queue before the worker's console handle drops, also when a panic unwinds: the
/// reader must stop waiting for room, or closing a ConPTY that waits to be drained would hang.
struct CloseOnDrop(Arc<SessionQueue>);

impl Drop for CloseOnDrop {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Lets shells receive Ctrl+C. A process started with CREATE_NEW_PROCESS_GROUP, or by one that
/// ignores Ctrl+C, ignores it too and passes that on to every program it starts, so ConPTY's
/// interrupt for a typed ^C would reach no shell. Clearing the flag here keeps it from being
/// inherited, whoever started this process.
#[cfg(windows)]
#[allow(unsafe_code)]
fn allow_ctrl_c() {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // SAFETY: a null handler with FALSE only clears this process's ignore-Ctrl+C flag.
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
        }
    });
}

/// Bound pending bytes instead of the number of keystrokes. A single wake covers all
/// writes accumulated while the PTY is busy. Never hold the buffer lock during PTY I/O.
struct PtyWriter {
    pending: Arc<Mutex<Vec<u8>>>,
    wake: Sender<()>,
}

impl PtyWriter {
    fn new() -> (Self, Receiver<()>) {
        let (wake, ready) = async_channel::bounded(1);
        (
            Self {
                pending: Arc::default(),
                wake,
            },
            ready,
        )
    }

    fn enqueue(&self, bytes: Vec<u8>) -> bool {
        const LIMIT: usize = 8 << 20;
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.wake.is_closed() || bytes.len() > LIMIT.saturating_sub(pending.len()) {
            return false;
        }
        if pending.is_empty() {
            *pending = bytes;
        } else {
            pending.extend_from_slice(&bytes);
        }
        !matches!(
            self.wake.try_send(()),
            Err(async_channel::TrySendError::Closed(_))
        )
    }
}

fn run(
    id: blitz_core::SessionId,
    launch: &Launch,
    mut size: PtySize,
    history: Option<String>,
    queue: Arc<SessionQueue>,
    frames: &Sender<Arc<Frame>>,
    events_tx: &Sender<SessionEvent>,
) -> Result<()> {
    let mut screen = screen::Screen::new(size.cols, size.rows)?;
    if let Some(history) = history.filter(|history| !history.is_empty()) {
        screen.restore(&history);
    }
    let host = hostname();
    let mut encoder = Encoder::new()?;
    let mut event = KeyEvent::new()?;
    #[cfg(windows)]
    allow_ctrl_c();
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
        let events = queue.clone();
        thread::spawn(move || {
            let code = child.wait().ok().map(|status| status.exit_code());
            let _ = events.send_control_blocking(Message::Exited(code));
        });
        killer
    };
    let mut exit_code = None;
    let output = queue.clone();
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
            if !output.send_output(buf[..n].to_vec()) {
                break;
            }
        }
        let _ = output.send_end();
    });
    // The writer must never block the parser. ConPTY can request a response before the prompt.
    let (writer, input) = PtyWriter::new();
    {
        let pending = writer.pending.clone();
        let queue = queue.clone();
        thread::spawn(move || {
            while input.recv_blocking().is_ok() {
                let bytes = std::mem::take(
                    &mut *pending
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner),
                );
                if bytes.is_empty() {
                    continue;
                }
                if write.write_all(&bytes).and_then(|_| write.flush()).is_ok() {
                    diag::stage(id, Stage::PtyWritten);
                } else {
                    diag::session(id, Log::PtyWriteFailed);
                    let _ = queue.send_control_blocking(Message::Stop);
                    break;
                }
            }
        });
    }
    // Declared last, so it drops first.
    let _closes = CloseOnDrop(queue.clone());
    let outcome = (|| -> Result<()> {
        // When the last frame went out, and whether the display may have changed since.
        let mut sent_at: Option<Instant> = None;
        let mut pending = false;
        loop {
            let due = sent_at.filter(|_| pending).map(|at| at + FRAME_INTERVAL);
            let first = match queue.recv(due) {
                Received::Item(item) => Some(item),
                Received::Due => None,
                Received::Closed => break,
            };
            let mut stop = false;
            let mut work = false;
            // A passed deadline brings no item, only the frame it held back.
            let more = if first.is_some() { 31 } else { 0 };
            for item in first
                .into_iter()
                .chain(std::iter::from_fn(|| queue.try_recv()).take(more))
            {
                let mut stop_item = false;
                match item {
                    QueueItem::Output(mut data) => {
                        diag::stage(id, Stage::OutputDequeued);
                        screen.output(&mut data);
                        work = true;
                    }
                    QueueItem::End => {
                        // EOF means every slave handle closed, so the shell is done.
                        #[cfg(not(windows))]
                        {
                            exit_code = child.wait().ok().map(|status| status.exit_code());
                        }
                        stop_item = true;
                    }
                    QueueItem::Control(Message::Key(key, mods)) => {
                        let mut bytes = Vec::new();
                        event
                            .set_action(Action::Press)
                            .set_key(vt_key(key))
                            .set_mods(vt_mods(mods));
                        encoder
                            .set_options_from_terminal(&screen.term)
                            .encode_to_vec(&event, &mut bytes)?;
                        screen.term.scroll_viewport(ScrollViewport::Bottom);
                        if !writer.enqueue(bytes) {
                            diag::session(id, Log::InputRejected);
                        }
                        work = true;
                    }
                    QueueItem::Control(Message::Input(bytes)) => {
                        screen.term.scroll_viewport(ScrollViewport::Bottom);
                        if !writer.enqueue(bytes) {
                            diag::session(id, Log::InputRejected);
                        }
                        work = true;
                    }
                    QueueItem::Control(Message::Export(reply)) => {
                        let export = screen.export(HISTORY_LIMIT)?;
                        let cwd = export.pwd.and_then(|url| local_path(&url, host.as_deref()));
                        let _ = reply.try_send(Export {
                            history: export.history,
                            cwd,
                        });
                        work = true;
                    }
                    QueueItem::Control(Message::Text(start, end, reply)) => {
                        let _ = reply.try_send(screen.text(start, end).unwrap_or_default());
                    }
                    QueueItem::Control(Message::Find(pattern, step)) => {
                        screen.find(pattern, step)?;
                        work = true;
                    }
                    QueueItem::Control(Message::Scroll(lines, at)) => {
                        let bytes = match at {
                            Some(at) => screen.wheel(lines, at)?,
                            None => None,
                        };
                        match bytes {
                            // A program too busy to read can miss a wheel step.
                            Some(bytes) => drop(writer.enqueue(bytes)),
                            None => screen
                                .term
                                .scroll_viewport(ScrollViewport::Delta(-(lines as isize))),
                        }
                        work = true;
                    }
                    QueueItem::Control(Message::Mouse {
                        action,
                        button,
                        col,
                        row,
                        mods,
                        any_pressed,
                    }) => {
                        if let Some(bytes) =
                            screen.mouse(action, button, col, row, mods, any_pressed)?
                        {
                            let _ = writer.enqueue(bytes);
                        }
                    }
                    QueueItem::Control(Message::Resize(cols, rows, cell)) => {
                        let mut next = dimensions(cols, rows);
                        let cell = cell.unwrap_or_else(|| screen.cell_size());
                        next.pixel_width = next.cols.saturating_mul(cell.0);
                        next.pixel_height = next.rows.saturating_mul(cell.1);
                        let regrid = (next.cols, next.rows) != (size.cols, size.rows);
                        if regrid || cell != screen.cell_size() {
                            screen.invalidate_search();
                            screen.resize(next.cols, next.rows, cell)?;
                            // ConPTY has no use for a cell size, and the built-in one repaints over images
                            // when resized.
                            if let Some(pty) = master.as_ref().filter(|_| regrid || cfg!(unix)) {
                                pty.resize(next)?;
                            }
                            size = next;
                            work = true;
                        }
                    }
                    #[cfg(windows)]
                    QueueItem::Control(Message::Exited(code)) => {
                        exit_code = code;
                        let console = master.take();
                        thread::spawn(move || drop(console));
                    }
                    QueueItem::Control(Message::Stop) => {
                        // EOF means every slave handle closed, so the shell is done.
                        #[cfg(not(windows))]
                        {
                            exit_code = child.wait().ok().map(|status| status.exit_code());
                        }
                        stop_item = true;
                    }
                }
                if stop_item {
                    stop = true;
                    break;
                }
                for event in screen.term.events() {
                    match event {
                        Event::PtyWrite(bytes) => {
                            let _ = writer.enqueue(bytes);
                        }
                        Event::ClipboardWrite(write) => {
                            if let Some(content) = write
                                .contents
                                .iter()
                                .find(|c| c.mime == "text/plain" || c.mime.is_empty())
                                && content.data.len() <= MAX_CLIPBOARD_BYTES
                            {
                                let text = String::from_utf8_lossy(&content.data).into_owned();
                                let _ = events_tx.try_send(SessionEvent::ClipboardWrite { text });
                            }
                        }
                        _ => {}
                    }
                }
                for selection in screen.take_clipboard_reads() {
                    let _ = events_tx.try_send(SessionEvent::ClipboardRead { selection });
                }
            }
            if stop {
                let mut frame = screen.snapshot()?;
                frame.shell_pid = shell_pid;
                frame.cwd = screen.cwd(host.as_deref())?;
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
                diag::stage(id, Stage::FrameProduced);
                let _ = frames.force_send(Arc::new(frame));
                break;
            }
            pending |= work;
            if pending && sent_at.is_none_or(|at| at.elapsed() >= FRAME_INTERVAL) {
                pending = false;
                if let Some(mut frame) = screen.snapshot_if_changed()? {
                    frame.shell_pid = shell_pid;
                    frame.cwd = screen.cwd(host.as_deref())?;
                    diag::stage(id, Stage::FrameProduced);
                    if frames.force_send(Arc::new(frame)).is_err() {
                        break;
                    }
                    sent_at = Some(Instant::now());
                }
            }
        }
        Ok(())
    })();
    queue.close();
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

    #[test]
    fn output_backlog_does_not_fill_control_capacity() {
        let queue = SessionQueue::new();
        for _ in 0..OUTPUT_QUEUE_LIMIT {
            assert!(queue.send_output(vec![1]));
        }
        assert!(queue.send_control(Message::Input(vec![2])));
        for _ in 0..OUTPUT_QUEUE_LIMIT {
            assert!(matches!(queue.try_recv(), Some(QueueItem::Output(_))));
        }
        assert!(matches!(
            queue.try_recv(),
            Some(QueueItem::Control(Message::Input(_)))
        ));
        assert!(queue.try_recv().is_none());
        queue.close();
    }

    #[test]
    fn a_deadline_wakes_the_worker_only_when_nothing_is_queued() {
        let queue = SessionQueue::new();
        let passed = Some(Instant::now());
        assert!(queue.send_output(vec![1]));
        assert!(matches!(queue.recv(passed), Received::Item(_)));
        assert!(matches!(queue.recv(passed), Received::Due));
        queue.close();
        assert!(matches!(queue.recv(passed), Received::Closed));
    }

    #[test]
    fn a_panicking_worker_closes_its_queue_and_reports_in_its_frames() {
        let queue = SessionQueue::new();
        let (frames, updates) = async_channel::bounded(1);

        supervise(blitz_core::SessionId(1), &queue, &frames, || {
            panic!("a bug in one session")
        });

        let frame = updates.try_recv().expect("an error frame");
        assert!(frame.error.as_ref().is_some_and(|e| e.contains("crashed")));
        assert!(!queue.send_output(vec![1]));
    }

    #[test]
    fn control_backlog_does_not_fill_output_capacity() {
        let queue = SessionQueue::new();
        for _ in 0..CONTROL_QUEUE_LIMIT {
            assert!(queue.send_control(Message::Input(Vec::new())));
        }
        assert!(!queue.send_control(Message::Input(Vec::new())));
        assert!(queue.send_output(vec![1]));
        queue.close();
    }

    #[test]
    fn closing_the_queue_wakes_a_blocked_reader() {
        let queue = SessionQueue::new();
        for _ in 0..OUTPUT_QUEUE_LIMIT {
            assert!(queue.send_output(vec![0]));
        }
        let sender = queue.clone();
        let (done, result) = std::sync::mpsc::sync_channel(1);
        let handle = thread::spawn(move || {
            let _ = done.send(sender.send_output(vec![0]));
        });
        thread::sleep(Duration::from_millis(20));
        queue.close();
        assert_eq!(result.recv_timeout(Duration::from_secs(2)), Ok(false));
        handle.join().expect("reader thread exits");
    }

    #[test]
    fn a_busy_writer_batches_keystrokes_in_order_and_bounds_bytes() {
        let (writer, input) = PtyWriter::new();
        for i in 0..1024 {
            assert!(writer.enqueue(vec![i as u8]));
        }
        assert!(!writer.enqueue(vec![0; 8 << 20]));
        assert_eq!(input.try_recv(), Ok(()));
        assert!(input.is_empty());
        let bytes = writer.pending.lock().expect("pending input");
        assert!(bytes.iter().copied().eq((0..1024).map(|i| i as u8)));
    }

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
