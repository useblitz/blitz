//! A frontend's connection to the session server.
//!
//! The client runs its own thread with a small Tokio runtime, so the frontend keeps its own
//! executor and sees only channels: requests go out without blocking, and each session's
//! frames arrive on a coalescing receiver that holds the latest frame. If no server is
//! running, the client starts one and retries until it answers.

use crate::endpoint::{Endpoint, Stream};
use crate::protocol::{self, Reply, Request, SessionInfo, VERSION};
use async_channel::{Receiver, Sender};
use blitz_core::{Cell, Frame, ImageData, Key, Launch, Mods, MouseAction, MouseButton, SessionId};
use blitz_diagnostics::{self as diag, Event as Log, Stage};
use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncWrite, ReadHalf},
    sync::mpsc,
};

/// How long a client keeps trying to reach a server, including starting one, by default.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// The most requests and replies the frontend can queue before calls report backpressure.
const EVENT_CAPACITY: usize = 256;

/// How a client finds its server.
#[derive(Clone, Debug)]
pub struct Options {
    /// Where the server listens.
    pub endpoint: Endpoint,
    /// The server executable to start when none is running, if any.
    pub server: Option<PathBuf>,
    /// How long to keep trying before reporting that the server could not be reached.
    pub timeout: Duration,
}

impl Options {
    /// Options that keep trying for five seconds. Set `timeout` for a shorter probe.
    pub fn new(endpoint: Endpoint, server: Option<PathBuf>) -> Self {
        Self {
            endpoint,
            server,
            timeout: CONNECT_TIMEOUT,
        }
    }
}

/// Resolves once the client is connected: the sessions the server already holds, or why
/// the server could not be reached.
pub type Ready = Receiver<Result<Vec<SessionInfo>, String>>;

/// A session's frames: always the latest one, older ones dropped unseen.
pub type Frames = Receiver<Arc<Frame>>;

/// Side-channel event delivered for a session outside its frame snapshots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEvent {
    /// The running program wrote text to the clipboard via OSC 52.
    ClipboardWrite {
        /// The emitting session.
        id: SessionId,
        /// UTF-8 text payload.
        text: String,
    },
    /// The running program asked to read the clipboard via OSC 52.
    ClipboardRead {
        /// The emitting session.
        id: SessionId,
        /// Selection identifier (usually `"c"`).
        selection: String,
    },
}

/// A session's history and directory from [`Session::export`], to start a later session with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    /// Scrollback and screen as VT text, for [`Client::restore`].
    pub text: String,
    /// The local directory the shell last reported.
    pub cwd: Option<PathBuf>,
}

enum Event {
    Request(Request),
    Watch(SessionId, Sender<Arc<Frame>>),
    Finish(SessionId, bool),
    Export(SessionId, Sender<History>),
    Text(SessionId, (Cell, Cell), Sender<String>),
    SubscribeEvents(Sender<SessionEvent>),
    Flush(std::sync::mpsc::Sender<()>),
    Reply(Reply),
    Lost(String),
}

/// A connection to the session server, shared by every session it opened.
#[derive(Clone)]
pub struct Client {
    events: mpsc::Sender<Event>,
}

impl Client {
    /// Connects in the background, starting the server if needed.
    pub fn start(options: Options) -> (Self, Ready) {
        Self::launch(move |events, weak, ready| drive(options, events, weak, ready))
    }

    /// A client that never connects: every session it opens shows `reason`.
    pub fn unavailable(reason: String) -> (Self, Ready) {
        Self::launch(move |events, _, ready| async move {
            diag::event(Log::ConnectionFailed);
            let _ = ready.try_send(Err(reason.clone()));
            fail(reason, events).await;
        })
    }

    fn launch<F, Fut>(body: F) -> (Self, Ready)
    where
        F: FnOnce(mpsc::Receiver<Event>, mpsc::WeakSender<Event>, ReadySender) -> Fut
            + Send
            + 'static,
        Fut: Future<Output = ()>,
    {
        let (events, receiver) = mpsc::channel(EVENT_CAPACITY);
        let weak = events.downgrade();
        let (ready_tx, ready) = async_channel::bounded(1);
        thread::Builder::new()
            .name("blitz-ipc".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build();
                match runtime {
                    Ok(runtime) => runtime.block_on(body(receiver, weak, ready_tx)),
                    Err(err) => {
                        let reason = format!("Could not start the session client: {err}");
                        let _ = ready_tx.try_send(Err(reason));
                    }
                }
            })
            .expect("spawn the session client thread");
        (Self { events }, ready)
    }

    /// Starts a shell on the server and attaches to it.
    pub fn spawn(&self, launch: Launch, cols: u16, rows: u16) -> (Session, Frames) {
        self.restore(launch, (cols, rows), None)
    }

    /// Starts a shell like [`Client::spawn`], above history from an earlier session.
    pub fn restore(
        &self,
        launch: Launch,
        (cols, rows): (u16, u16),
        history: Option<String>,
    ) -> (Session, Frames) {
        let id = SessionId(random_id());
        diag::session(id, Log::SpawnRequested);
        let (session, frames, notify) = self.watch(id);
        if let Some(notify) = notify
            && self
                .events
                .try_send(Event::Request(Request::Spawn {
                    id,
                    launch,
                    cols,
                    rows,
                    history,
                }))
                .is_err()
        {
            let _ = notify.force_send(failure("The session client is busy"));
        }
        (session, frames)
    }

    /// Shows a session the server already holds, such as one a crashed frontend left behind.
    pub fn attach(&self, id: SessionId) -> (Session, Frames) {
        let (session, frames, notify) = self.watch(id);
        if let Some(notify) = notify
            && self
                .events
                .try_send(Event::Request(Request::Attach { id }))
                .is_err()
        {
            let _ = notify.force_send(failure("The session client is busy"));
        }
        (session, frames)
    }

    fn watch(&self, id: SessionId) -> (Session, Frames, Option<Sender<Arc<Frame>>>) {
        let (frames, updates) = async_channel::bounded(1);
        let notify = frames.clone();
        // A live session must always be able to close, even during an output burst.
        let finish = self.events.clone().try_reserve_owned().ok();
        let queued = finish.is_some()
            && self.events.capacity() > 2
            && self.events.try_send(Event::Watch(id, frames)).is_ok();
        if !queued {
            let _ = notify.force_send(failure("The session client is busy"));
        }
        let session = Session {
            id,
            events: self.events.clone(),
            finish: finish.filter(|_| queued),
        };
        (session, updates, queued.then_some(notify))
    }

    /// Subscribes to side-channel session events (OSC 52 clipboard and inline image payloads).
    pub fn side_events(&self) -> Receiver<SessionEvent> {
        let (tx, rx) = async_channel::bounded(128);
        let _ = self.events.try_send(Event::SubscribeEvents(tx));
        rx
    }

    /// Waits until every request made so far has been written, or until `timeout`. Call it
    /// before the process exits so closing sessions reach the server. False means the client
    /// stopped or was too busy to accept the flush.
    pub fn flush(&self, timeout: Duration) -> bool {
        let (done, wait) = std::sync::mpsc::channel();
        self.events.try_send(Event::Flush(done)).is_ok() && wait.recv_timeout(timeout).is_ok()
    }
}

/// A frontend's handle to one session. Dropping it detaches and leaves the shell running;
/// [`Session::close`] ends the shell.
pub struct Session {
    id: SessionId,
    events: mpsc::Sender<Event>,
    finish: Option<mpsc::OwnedPermit<Event>>,
}

impl Session {
    /// The session's ID on the server.
    pub fn id(&self) -> SessionId {
        self.id
    }

    fn send(&self, request: Request) -> bool {
        let input = matches!(request, Request::Input { .. } | Request::Key { .. });
        let sent = self.events.try_send(Event::Request(request)).is_ok();
        if input {
            if sent {
                diag::stage(self.id, Stage::InputQueued);
            } else {
                diag::session(self.id, Log::InputRejected);
            }
        }
        sent
    }

    /// Writes bytes to the shell. False means the client has stopped or is too busy.
    pub fn input(&self, bytes: Vec<u8>) -> bool {
        self.send(Request::Input { id: self.id, bytes })
    }

    /// Sends a key for the server to encode against the program's current modes.
    pub fn key(&self, key: Key, mods: Mods) -> bool {
        self.send(Request::Key {
            id: self.id,
            key,
            mods,
        })
    }

    /// Requests a new grid size.
    pub fn resize(&self, cols: u16, rows: u16) -> bool {
        self.send(Request::Resize {
            id: self.id,
            cols,
            rows,
            cell: None,
        })
    }

    /// Like [`Session::resize`], also reporting the size of a cell in device pixels, which
    /// programs use to size the images they draw.
    pub fn resize_with_cell(&self, cols: u16, rows: u16, cell: (u16, u16)) -> bool {
        self.send(Request::Resize {
            id: self.id,
            cols,
            rows,
            cell: Some(cell),
        })
    }

    /// Update the output search or move between results.
    pub fn find(&self, pattern: String, step: i8) {
        self.send(Request::Find {
            id: self.id,
            pattern,
            step,
        });
    }
    /// Scrolls by a signed number of lines, positive toward older output. A wheel names the
    /// column and row under the pointer, so a full-screen program can scroll itself.
    pub fn scroll(&self, lines: i32, at: Option<(u16, u16)>) {
        self.send(Request::Scroll {
            id: self.id,
            lines,
            at,
        });
    }

    /// Forwards a pointer press, release, or motion event to a program tracking the mouse.
    pub fn mouse(
        &self,
        action: MouseAction,
        button: Option<MouseButton>,
        col: u16,
        row: u16,
        mods: Mods,
        any_pressed: bool,
    ) -> bool {
        self.send(Request::Mouse {
            id: self.id,
            action,
            button,
            col,
            row,
            mods,
            any_pressed,
        })
    }

    /// Captures the session's history to restore later. A full-screen program loses its
    /// screen, so export only before closing. The receiver closes without a value when the
    /// server is unreachable or the client is too busy.
    pub fn export(&self) -> Receiver<History> {
        let (done, history) = async_channel::bounded(1);
        let _ = self.events.try_send(Event::Export(self.id, done));
        history
    }

    /// Reads plain text from `start` through `end`, whose rows count from the oldest one in the
    /// history. Ask only while frames have a [`Frame::view`]; older servers do not know the
    /// request. The receiver closes without a value when the server is unreachable or the
    /// client is too busy.
    pub fn text(&self, start: Cell, end: Cell) -> Receiver<String> {
        let (done, text) = async_channel::bounded(1);
        let _ = self
            .events
            .try_send(Event::Text(self.id, (start, end), done));
        text
    }

    /// Ends the shell and removes the session from the server.
    pub fn close(mut self) {
        diag::session(self.id, Log::CloseRequested);
        if let Some(slot) = self.finish.take() {
            slot.send(Event::Finish(self.id, true));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(slot) = self.finish.take() {
            slot.send(Event::Finish(self.id, false));
        }
    }
}

type ReadySender = Sender<Result<Vec<SessionInfo>, String>>;

struct Sink {
    frames: Sender<Arc<Frame>>,
    last: Option<Arc<Frame>>,
    /// Pixels of the images the last frame places.
    images: HashMap<u64, Arc<ImageData>>,
}

/// Gives each placement its pixels, and forgets the images no longer placed. The server keeps
/// the same set, so it sends an image again only after it left the frame.
fn attach_images(frame: &mut Frame, images: &mut HashMap<u64, Arc<ImageData>>) {
    for placement in &mut frame.images {
        placement.data = images.get(&placement.id).cloned();
    }
    images.retain(|id, _| frame.images.iter().any(|p| p.id == *id));
}

fn failure(reason: &str) -> Arc<Frame> {
    Arc::new(Frame {
        error: Some(reason.to_owned()),
        ..Frame::default()
    })
}

async fn drive(
    options: Options,
    mut events: mpsc::Receiver<Event>,
    weak: mpsc::WeakSender<Event>,
    ready: ReadySender,
) {
    diag::event(Log::Connecting);
    let (stream, sessions) = match connect(&options).await {
        Ok(connected) => connected,
        Err(reason) => {
            diag::event(Log::ConnectionFailed);
            let _ = ready.try_send(Err(reason.clone()));
            return fail(reason, events).await;
        }
    };
    diag::event(Log::Connected);
    let _ = ready.try_send(Ok(sessions));
    let (reader, mut writer) = tokio::io::split(stream);
    tokio::spawn(read_replies(reader, weak));
    let mut sinks: HashMap<SessionId, Sink> = HashMap::new();
    let mut exports: HashMap<SessionId, Vec<Sender<History>>> = HashMap::new();
    let mut texts: HashMap<SessionId, Vec<Sender<String>>> = HashMap::new();
    let mut event_sink: Option<Sender<SessionEvent>> = None;
    let mut lost: Option<String> = None;
    let mut write_buf = Vec::new();
    // Keep outstanding history requests within the server's slow queue budget.
    // Dropping a busy request closes its reply receiver, as documented by export/text.
    let mut pending = 0usize;
    while let Some(event) = events.recv().await {
        if matches!(event, Event::Export(..) | Event::Text(..)) {
            if pending >= protocol::SLOW_BACKLOG || lost.is_some() {
                continue;
            }
            pending += 1;
        }
        match event {
            Event::Request(request) => {
                if lost.is_none()
                    && let Err(err) = send(&mut writer, &request, &mut write_buf).await
                {
                    lost = Some(lose(&mut sinks, &err.to_string()));
                }
            }
            Event::Watch(id, frames) => match &lost {
                Some(reason) => {
                    let _ = frames.force_send(failure(reason));
                }
                None => {
                    let sink = Sink {
                        frames,
                        last: None,
                        images: HashMap::new(),
                    };
                    sinks.insert(id, sink);
                }
            },
            Event::Finish(id, close) => {
                sinks.remove(&id);
                let request = if close {
                    Request::Close { id }
                } else {
                    Request::Detach { id }
                };
                if lost.is_none()
                    && let Err(err) = send(&mut writer, &request, &mut write_buf).await
                {
                    lost = Some(lose(&mut sinks, &err.to_string()));
                }
            }
            Event::Export(id, done) => {
                if lost.is_none() {
                    match send(&mut writer, &Request::Export { id }, &mut write_buf).await {
                        Ok(()) => exports.entry(id).or_default().push(done),
                        Err(err) => lost = Some(lose(&mut sinks, &err.to_string())),
                    }
                }
            }
            Event::Text(id, (start, end), done) => {
                if lost.is_none() {
                    match send(
                        &mut writer,
                        &Request::Text { id, start, end },
                        &mut write_buf,
                    )
                    .await
                    {
                        Ok(()) => texts.entry(id).or_default().push(done),
                        Err(err) => lost = Some(lose(&mut sinks, &err.to_string())),
                    }
                }
            }
            Event::SubscribeEvents(tx) => {
                event_sink = Some(tx);
            }
            Event::Flush(done) => {
                let _ = done.send(());
            }
            Event::Reply(Reply::Text { id, text }) => {
                if let Some(waiting) = texts.get_mut(&id)
                    && !waiting.is_empty()
                {
                    pending -= 1;
                    let _ = waiting.remove(0).try_send(text);
                }
            }
            Event::Reply(Reply::Exported { id, history, cwd }) => {
                if let Some(waiting) = exports.get_mut(&id)
                    && !waiting.is_empty()
                {
                    pending -= 1;
                    let done = waiting.remove(0);
                    let _ = done.try_send(History { text: history, cwd });
                }
            }
            Event::Reply(Reply::Update { id, update }) => {
                if let Some(sink) = sinks.get_mut(&id) {
                    if sink.last.is_none() {
                        diag::session(id, Log::FirstFrame);
                    }
                    diag::stage(id, Stage::FrameReceived);
                    let mut frame = match sink.last.take() {
                        Some(last) => match Arc::try_unwrap(last) {
                            Ok(previous) => update.apply_owned(Some(previous)),
                            Err(previous) => update.apply(Some(&previous)),
                        },
                        None => update.apply(None),
                    };
                    attach_images(&mut frame, &mut sink.images);
                    let frame = Arc::new(frame);
                    sink.last = Some(frame.clone());
                    let _ = sink.frames.force_send(frame);
                }
            }
            Event::Reply(Reply::ClipboardWrite { id, text }) => {
                if let Some(sink) = &event_sink {
                    let _ = sink.try_send(SessionEvent::ClipboardWrite { id, text });
                }
            }
            Event::Reply(Reply::ClipboardRead { id, selection }) => {
                if let Some(sink) = &event_sink {
                    let _ = sink.try_send(SessionEvent::ClipboardRead { id, selection });
                }
            }
            Event::Reply(Reply::Image { id, image_id, data }) => {
                if let Some(sink) = sinks.get_mut(&id) {
                    sink.images.insert(image_id, data);
                }
            }
            Event::Reply(Reply::Gone { id }) => {
                diag::session(id, Log::SessionMissing);
                if let Some(sink) = sinks.remove(&id) {
                    let _ = sink
                        .frames
                        .force_send(failure("This session no longer exists"));
                }
            }
            Event::Reply(_) => {}
            Event::Lost(err) => {
                if lost.is_none() {
                    lost = Some(lose(&mut sinks, &err));
                }
            }
        }
        // A lost server answers nothing: close the waiting requests.
        if lost.is_some() {
            exports.clear();
            texts.clear();
        }
    }
}

/// Tells every open session that the server is gone, and returns the message.
fn lose(sinks: &mut HashMap<SessionId, Sink>, err: &str) -> String {
    diag::event(Log::ConnectionLost);
    let reason = format!("Lost the session server: {err}");
    for (_, sink) in sinks.drain() {
        let _ = sink.frames.force_send(failure(&reason));
    }
    reason
}

async fn send<W: AsyncWrite + Unpin>(
    writer: &mut W,
    request: &Request,
    buf: &mut Vec<u8>,
) -> io::Result<()> {
    protocol::write_with(writer, request, buf).await
}

async fn read_replies(mut reader: ReadHalf<Stream>, events: mpsc::WeakSender<Event>) {
    let mut read_buf = Vec::new();
    loop {
        let event = match protocol::read_with::<_, Reply>(&mut reader, &mut read_buf).await {
            Ok(reply) => Event::Reply(reply),
            Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => {
                Event::Lost("the server closed the connection".into())
            }
            Err(err) => Event::Lost(err.to_string()),
        };
        let lost = matches!(event, Event::Lost(_));
        let Some(events) = events.upgrade() else {
            break;
        };
        if events.send(event).await.is_err() || lost {
            break;
        }
    }
}

/// Answers a client that could not connect: sessions show why, flushes return at once.
async fn fail(reason: String, mut events: mpsc::Receiver<Event>) {
    while let Some(event) = events.recv().await {
        match event {
            Event::Watch(_, frames) => {
                let _ = frames.force_send(failure(&reason));
            }
            Event::Flush(done) => {
                let _ = done.send(());
            }
            _ => {}
        }
    }
}

enum Attempt {
    /// Worth retrying: no server yet, or one still starting.
    Failed(io::Error),
    /// The server answered and said no.
    Refused(String),
}

async fn connect(options: &Options) -> Result<(Stream, Vec<SessionInfo>), String> {
    let deadline = Instant::now() + options.timeout;
    let mut started = false;
    let mut delay = Duration::from_millis(10);
    loop {
        let err = match attempt(&options.endpoint).await {
            Ok(connected) => return Ok(connected),
            Err(Attempt::Refused(reason)) => {
                diag::event(Log::ConnectionRefused);
                return Err(reason);
            }
            Err(Attempt::Failed(err)) => err,
        };
        if !started && let Some(server) = &options.server {
            start_server(server, options.endpoint.dir()).map_err(|err| {
                diag::event(Log::ServerStartFailed);
                format!(
                    "Could not start the session server {}: {err}",
                    server.display()
                )
            })?;
            started = true;
        }
        if Instant::now() >= deadline {
            diag::event(Log::ConnectTimeout);
            return Err(format!("Could not reach the session server: {err}"));
        }
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(Duration::from_millis(200));
    }
}

/// Connects, authenticates and lists sessions. A server that has just bound its endpoint
/// may not have written its token yet; it drops the connection and the caller retries.
async fn attempt(endpoint: &Endpoint) -> Result<(Stream, Vec<SessionInfo>), Attempt> {
    let mut stream = endpoint.connect().await.map_err(Attempt::Failed)?;
    let token = endpoint.read_token().map_err(Attempt::Failed)?;
    let handshake = async {
        protocol::write(
            &mut stream,
            &Request::Hello {
                version: VERSION,
                token,
            },
        )
        .await?;
        match protocol::read::<_, Reply>(&mut stream).await? {
            Reply::Welcome { .. } => {}
            Reply::Refused { reason } => return Ok(Err(reason)),
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unexpected greeting {other:?}"),
                ));
            }
        }
        protocol::write(&mut stream, &Request::List).await?;
        match protocol::read::<_, Reply>(&mut stream).await? {
            Reply::Sessions(sessions) => Ok(Ok(sessions)),
            other => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unexpected reply {other:?}"),
            )),
        }
    };
    match tokio::time::timeout(Duration::from_secs(2), handshake).await {
        Ok(Ok(Ok(sessions))) => Ok((stream, sessions)),
        Ok(Ok(Err(reason))) => Err(Attempt::Refused(reason)),
        Ok(Err(err)) => Err(Attempt::Failed(err)),
        Err(_) => Err(Attempt::Failed(io::Error::new(
            io::ErrorKind::TimedOut,
            "the session server did not answer",
        ))),
    }
}

/// Starts the server detached from this process, so it outlives the frontend.
fn start_server(server: &Path, dir: &Path) -> io::Result<()> {
    let mut command = Command::new(server);
    command
        .arg("--dir")
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Keep the frontend's working directory free to be renamed or removed.
    if let Some(home) = dirs::home_dir() {
        command.current_dir(home);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        // No CREATE_NEW_PROCESS_GROUP: it turns Ctrl+C off for the server and every shell it
        // starts. Without a console, the server receives no console signals anyway.
        let flags = DETACHED_PROCESS;
        // A job that closes with the frontend would take the server along; leave it if the
        // job allows.
        command.creation_flags(flags | CREATE_BREAKAWAY_FROM_JOB);
        if command.spawn().is_err() {
            command.creation_flags(flags);
            command.spawn()?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
        let mut child = command.spawn()?;
        // Reap the server if it exits while this frontend still runs.
        thread::spawn(move || child.wait());
    }
    Ok(())
}

fn random_id() -> u64 {
    getrandom::u64().unwrap_or_else(|_| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        nanos ^ (u64::from(std::process::id()) << 32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_a_session_keeps_its_place_even_with_a_full_client_queue() {
        let (events, mut rx) = mpsc::channel(5);
        let client = Client { events };
        let id = SessionId(42);
        let (session, _frames, notify) = client.watch(id);
        assert!(notify.is_some());
        for _ in 0..3 {
            assert!(session.input(vec![1]));
        }
        assert!(!session.input(vec![2]));
        session.close();
        assert!(matches!(rx.try_recv(), Ok(Event::Watch(..))));
        for _ in 0..3 {
            assert!(matches!(
                rx.try_recv(),
                Ok(Event::Request(Request::Input { .. }))
            ));
        }
        assert!(matches!(rx.try_recv(), Ok(Event::Finish(got, true)) if got == id));
    }
}
