//! The per-user session server (ADR 0001).
//!
//! It owns every shell, PTY and Ghostty terminal, so a frontend can close, crash or restart
//! without ending them. Frontends attach to sessions by ID. Each attachment receives a full
//! frame and then only the rows that changed; frames a slow frontend has not taken yet are
//! coalesced, so it always catches up to the latest state. A dropped connection detaches its
//! sessions, which stay running as orphans until a frontend attaches again. A session ends
//! when a frontend closes it or its shell exits with nobody watching. The server exits once
//! it has no sessions and no frontends.

use blitz_core::{Frame, ImageData, SessionId};
use blitz_diagnostics::{self as diag, Event as Log, Stage};
use blitz_ipc::{
    Endpoint, Gate, Listener, SessionInfo, Stream,
    protocol::{self, Reply, Request, Update, VERSION},
};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{
    sync::{Notify, broadcast, mpsc, oneshot, watch},
    task::AbortHandle,
    time::Instant as TokioInstant,
};

/// How the server runs.
#[derive(Clone, Debug)]
pub struct Options {
    /// Where to listen.
    pub endpoint: Endpoint,
    /// How long to wait for the first frontend before giving up.
    pub startup_grace: Duration,
    /// How long to stay with no sessions and no frontends, so a restarting frontend finds
    /// the same server.
    pub idle_grace: Duration,
    /// Serve only this frontend process. The server then ends when its last connection
    /// closes, together with its sessions, instead of waiting for an idle grace. Elevated
    /// servers use it, so their rights end with the frontend that asked for them.
    pub client: Option<u32>,
}

impl Options {
    /// The defaults for `endpoint`.
    pub fn new(endpoint: Endpoint) -> Self {
        Self {
            endpoint,
            startup_grace: Duration::from_secs(10),
            idle_grace: Duration::from_secs(2),
            client: None,
        }
    }
}

/// Serves until idle. Fails with [`io::ErrorKind::AddrInUse`] when another server already
/// serves the endpoint.
pub fn run(options: Options) -> io::Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(serve(options))
}

struct Entry {
    session: Arc<blitz_terminal::Session>,
    launch: blitz_core::Launch,
    frames: watch::Receiver<Arc<Frame>>,
    side_events: broadcast::Sender<blitz_terminal::SessionEvent>,
    viewers: usize,
    ended: bool,
    order: u64,
}

/// What the connection writer sends, in order. Updates carry the frames and are diffed by the
/// writer, off the view that queued them.
enum Outgoing {
    Reply(Box<Reply>),
    Update {
        id: SessionId,
        previous: Option<Arc<Frame>>,
        next: Arc<Frame>,
        /// Tells the view this update left, so it may queue the next.
        written: oneshot::Sender<()>,
    },
}

impl Outgoing {
    fn reply(reply: Reply) -> Self {
        Self::Reply(Box::new(reply))
    }
}

/// A request whose answer may wait on a terminal worker, handled off the connection reader.
/// One task consumes these in order, so replies keep request order while input stays free.
type SlowSender = mpsc::Sender<Slow>;

#[allow(clippy::large_enum_variant)]
enum Slow {
    Reply(Reply),
    Export {
        id: SessionId,
        session: Arc<blitz_terminal::Session>,
        pending: async_channel::Receiver<blitz_terminal::Export>,
        deadline: TokioInstant,
    },
    Text {
        id: SessionId,
        session: Arc<blitz_terminal::Session>,
        pending: async_channel::Receiver<String>,
        deadline: TokioInstant,
    },
}

#[derive(Default)]
struct State {
    sessions: HashMap<SessionId, Entry>,
    created: u64,
    clients: usize,
    served: bool,
    /// Signalled when the last of something that keeps the server running may have gone, or
    /// the first arrived.
    changed: Arc<Notify>,
}

impl State {
    fn remove(&mut self, id: SessionId) -> Option<Entry> {
        let entry = self.sessions.remove(&id);
        self.changed.notify_one();
        entry
    }
}

/// Counts one frontend for as long as its connection is served, however that ends.
struct Connected(Shared);

impl Connected {
    fn new(state: Shared) -> Self {
        {
            let mut state = lock(&state);
            state.clients += 1;
            state.served = true;
            state.changed.notify_one();
        }
        Self(state)
    }
}

impl Drop for Connected {
    fn drop(&mut self) {
        let mut state = lock(&self.0);
        state.clients -= 1;
        state.changed.notify_one();
    }
}

type Shared = Arc<Mutex<State>>;

fn lock(state: &Shared) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn serve(options: Options) -> io::Result<()> {
    let listener = match options.client {
        Some(_) => options.endpoint.bind_elevated()?,
        None => options.endpoint.bind()?,
    };
    let state = Shared::default();
    let changed = lock(&state).changed.clone();
    tokio::spawn(accept(listener, state.clone(), options.client));
    loop {
        let (idle, served) = {
            let state = lock(&state);
            (
                state.sessions.is_empty() && state.clients == 0,
                state.served,
            )
        };
        // A change stored while this was read ends the wait below at once.
        if !idle {
            changed.notified().await;
            continue;
        }
        let grace = match (served, options.client) {
            (false, _) => options.startup_grace,
            // A server that serves one frontend leaves with it.
            (true, Some(_)) => Duration::ZERO,
            (true, None) => options.idle_grace,
        };
        // Any change starts the grace over.
        if tokio::time::timeout(grace, changed.notified())
            .await
            .is_err()
        {
            return Ok(());
        }
    }
}

async fn accept(mut listener: Listener, state: Shared, client: Option<u32>) {
    let gate = listener.gate();
    loop {
        match listener.accept().await {
            Ok((stream, peer)) => {
                // A server for one frontend refuses every other process that finds its pipe.
                if let Some(expected) = client
                    && peer != Some(expected)
                {
                    continue;
                }
                tokio::spawn(connection(stream, gate.clone(), state.clone()));
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
        }
    }
}

/// One frontend: a handshake, then requests until the connection drops.
async fn connection(stream: Stream, gate: Gate, state: Shared) {
    let (mut reader, mut writer) = tokio::io::split(stream);
    let hello = tokio::time::timeout(
        Duration::from_secs(5),
        protocol::read::<_, Request>(&mut reader),
    )
    .await;
    // A wrong token gets no answer at all.
    let Ok(Ok(Request::Hello { version, token })) = hello else {
        return;
    };
    if !gate.admits(&token) {
        diag::event(Log::HandshakeRejected);
        return;
    }
    if version != VERSION {
        diag::event(Log::ProtocolMismatch);
        let reason = format!(
            "This Blitz speaks session protocol {version}, but the running session server \
             speaks {VERSION}. Close every Blitz window to update the server."
        );
        let _ = protocol::write(&mut writer, &Reply::Refused { reason }).await;
        return;
    }
    if protocol::write(&mut writer, &Reply::Welcome { version: VERSION })
        .await
        .is_err()
    {
        return;
    }
    diag::event(Log::ClientConnected);
    let _connected = Connected::new(state.clone());
    let (out, mut outgoing) = mpsc::channel::<Outgoing>(64);
    let writing = tokio::spawn(async move {
        let mut buf = Vec::new();
        while let Some(message) = outgoing.recv().await {
            let (result, sent) = match message {
                Outgoing::Reply(reply) => {
                    let stage = match &*reply {
                        Reply::Update { id, .. } => Some(*id),
                        _ => None,
                    };
                    let result = protocol::write_with(&mut writer, &*reply, &mut buf).await;
                    (result, stage)
                }
                Outgoing::Update {
                    id,
                    previous,
                    next,
                    written,
                } => {
                    let update = Update::between(previous.as_deref(), &next);
                    let reply = Reply::Update { id, update };
                    let result = protocol::write_with(&mut writer, &reply, &mut buf).await;
                    // The view may have detached meanwhile.
                    let _ = written.send(());
                    (result, Some(id))
                }
            };
            if result.is_err() {
                diag::event(Log::IpcWriteFailed);
                break;
            }
            if let Some(id) = sent {
                diag::stage(id, Stage::FrameSent);
            }
        }
    });
    let (slow, slow_rx) = mpsc::channel::<Slow>(protocol::SLOW_BACKLOG);
    let slow_task = tokio::spawn(serve_slow(slow_rx, out.clone()));
    let mut views = HashMap::new();
    let mut read_buf = Vec::new();
    while let Ok(request) = protocol::read_with::<_, Request>(&mut reader, &mut read_buf).await {
        handle(request, &state, &out, &slow, &mut views).await;
    }
    diag::event(Log::ClientDisconnected);
    slow_task.abort();
    writing.abort();
    for (id, view) in views {
        view.abort();
        detach(&state, id);
    }
}

async fn serve_slow(mut requests: mpsc::Receiver<Slow>, out: mpsc::Sender<Outgoing>) {
    while let Some(request) = requests.recv().await {
        let reply = match request {
            Slow::Reply(reply) => reply,
            Slow::Export {
                id,
                session,
                pending,
                deadline,
            } => {
                let export = tokio::time::timeout_at(deadline, pending.recv())
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default();
                drop(session);
                Reply::Exported {
                    id,
                    history: export.history,
                    cwd: export.cwd,
                }
            }
            Slow::Text {
                id,
                session,
                pending,
                deadline,
            } => {
                let text = tokio::time::timeout_at(deadline, pending.recv())
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default();
                drop(session);
                Reply::Text { id, text }
            }
        };
        if out.send(Outgoing::reply(reply)).await.is_err() {
            return;
        }
    }
}

async fn handle(
    request: Request,
    state: &Shared,
    out: &mpsc::Sender<Outgoing>,
    slow: &SlowSender,
    views: &mut HashMap<SessionId, AbortHandle>,
) {
    match request {
        Request::Hello { .. } => {}
        Request::List => {
            let _ = out
                .send(Outgoing::reply(Reply::Sessions(list(state))))
                .await;
        }
        Request::Spawn {
            id,
            launch,
            cols,
            rows,
            history,
        } => {
            spawn(state, id, launch, (cols, rows), history);
            attach(state, id, out, views).await;
        }
        Request::Export { id } => {
            let pending = lock(state).sessions.get(&id).map(|entry| {
                let session = entry.session.clone();
                let pending = session.export();
                (session, pending)
            });
            let request = match pending {
                Some((session, pending)) => Slow::Export {
                    id,
                    session,
                    pending,
                    deadline: TokioInstant::now() + EXPORT_TIMEOUT,
                },
                None => Slow::Reply(Reply::Exported {
                    id,
                    history: String::new(),
                    cwd: None,
                }),
            };
            let _ = slow.send(request).await;
        }
        Request::Text { id, start, end } => {
            let pending = lock(state).sessions.get(&id).map(|entry| {
                let session = entry.session.clone();
                let pending = session.text(start, end);
                (session, pending)
            });
            let request = match pending {
                Some((session, pending)) => Slow::Text {
                    id,
                    session,
                    pending,
                    deadline: TokioInstant::now() + EXPORT_TIMEOUT,
                },
                None => Slow::Reply(Reply::Text {
                    id,
                    text: String::new(),
                }),
            };
            let _ = slow.send(request).await;
        }
        Request::Attach { id } => attach(state, id, out, views).await,
        Request::Detach { id } => {
            if let Some(view) = views.remove(&id) {
                view.abort();
                detach(state, id);
            }
        }
        Request::Input { id, bytes } => {
            if lock(state)
                .sessions
                .get(&id)
                .is_some_and(|entry| entry.session.input(bytes))
            {
                diag::stage(id, Stage::InputAccepted);
            } else {
                diag::session(id, Log::InputRejected);
            }
        }
        Request::Key { id, key, mods } => {
            if lock(state)
                .sessions
                .get(&id)
                .is_some_and(|entry| entry.session.key(key, mods))
            {
                diag::stage(id, Stage::InputAccepted);
            } else {
                diag::session(id, Log::InputRejected);
            }
        }
        Request::Resize {
            id,
            cols,
            rows,
            cell,
        } => {
            if let Some(entry) = lock(state).sessions.get(&id) {
                match cell {
                    Some(cell) => entry.session.resize_with_cell(cols, rows, cell),
                    None => entry.session.resize(cols, rows),
                };
            }
        }
        Request::Find { id, pattern, step } => {
            if let Some(entry) = lock(state).sessions.get(&id) {
                entry.session.find(pattern, step);
            }
        }
        Request::Scroll { id, lines, at } => {
            if let Some(entry) = lock(state).sessions.get(&id) {
                entry.session.scroll(lines, at);
            }
        }
        Request::Mouse {
            id,
            action,
            button,
            col,
            row,
            mods,
            any_pressed,
        } => {
            if let Some(entry) = lock(state).sessions.get(&id) {
                entry
                    .session
                    .mouse(action, button, col, row, mods, any_pressed);
            }
        }
        Request::Close { id } => {
            diag::session(id, Log::SessionClosed);
            if let Some(view) = views.remove(&id) {
                view.abort();
            }
            // Dropping the session ends its shell.
            let entry = lock(state).remove(id);
            drop(entry);
        }
    }
}

fn list(state: &Shared) -> Vec<SessionInfo> {
    let state = lock(state);
    let mut entries: Vec<_> = state.sessions.iter().collect();
    entries.sort_by_key(|(_, entry)| entry.order);
    entries
        .into_iter()
        .map(|(id, entry)| SessionInfo {
            id: *id,
            launch: entry.launch.clone(),
            title: entry.frames.borrow().title.clone(),
            attached: entry.viewers > 0,
            ended: entry.ended,
        })
        .collect()
}

/// How long an export or a text may take before the session counts as lost.
const EXPORT_TIMEOUT: Duration = Duration::from_secs(3);

fn spawn(
    state: &Shared,
    id: SessionId,
    launch: blitz_core::Launch,
    (cols, rows): (u16, u16),
    history: Option<String>,
) {
    let mut guard = lock(state);
    if guard.sessions.contains_key(&id) {
        return;
    }
    diag::session(id, Log::SpawnReceived);
    let (session, updates, side_rx) =
        blitz_terminal::Session::spawn_with_events(id, launch.clone(), cols, rows, history);
    let session = Arc::new(session);
    let (frames, latest) = watch::channel(Arc::<Frame>::default());
    let (side_events, _) = broadcast::channel(64);
    guard.created += 1;
    let order = guard.created;
    guard.changed.notify_one();
    guard.sessions.insert(
        id,
        Entry {
            session,
            launch,
            frames: latest,
            side_events: side_events.clone(),
            viewers: 0,
            ended: false,
            order,
        },
    );
    tokio::spawn(pump(state.clone(), id, updates, frames));
    tokio::spawn(pump_events(side_rx, side_events));
}

async fn pump_events(
    events: async_channel::Receiver<blitz_terminal::SessionEvent>,
    tx: broadcast::Sender<blitz_terminal::SessionEvent>,
) {
    while let Ok(event) = events.recv().await {
        let _ = tx.send(event);
    }
}

/// Keeps a session's latest frame, whether or not anyone is watching, and notices its end.
async fn pump(
    state: Shared,
    id: SessionId,
    updates: async_channel::Receiver<Arc<Frame>>,
    frames: watch::Sender<Arc<Frame>>,
) {
    while let Ok(frame) = updates.recv().await {
        frames.send_replace(frame);
    }
    let mut state = lock(&state);
    if let Some(entry) = state.sessions.get_mut(&id) {
        entry.ended = true;
        if entry.viewers == 0 {
            state.remove(id);
        }
    }
}

async fn attach(
    state: &Shared,
    id: SessionId,
    out: &mpsc::Sender<Outgoing>,
    views: &mut HashMap<SessionId, AbortHandle>,
) {
    if views.contains_key(&id) {
        return;
    }
    let info = lock(state).sessions.get_mut(&id).map(|entry| {
        entry.viewers += 1;
        (entry.frames.clone(), entry.side_events.subscribe())
    });
    match info {
        Some((frames, events)) => {
            diag::session(id, Log::Attached);
            let task = tokio::spawn(view(id, frames, events, out.clone()));
            views.insert(id, task.abort_handle());
        }
        None => {
            let _ = out.send(Outgoing::reply(Reply::Gone { id })).await;
        }
    }
}

fn detach(state: &Shared, id: SessionId) {
    diag::session(id, Log::Detached);
    let mut state = lock(state);
    if let Some(entry) = state.sessions.get_mut(&id) {
        entry.viewers = entry.viewers.saturating_sub(1);
        if entry.ended && entry.viewers == 0 {
            state.remove(id);
        }
    }
}

/// Sends one attachment its frames and side-channel events: all rows first, then the rows that
/// changed. One update is in flight at a time, so while the connection is busy newer frames
/// replace older ones instead of queueing.
/// The pixels of an image go ahead of the first frame that places it.
async fn view(
    id: SessionId,
    mut frames: watch::Receiver<Arc<Frame>>,
    mut events: broadcast::Receiver<blitz_terminal::SessionEvent>,
    out: mpsc::Sender<Outgoing>,
) {
    let event_out = out.clone();
    let event_task = tokio::spawn(async move {
        loop {
            let reply = match events.recv().await {
                Ok(blitz_terminal::SessionEvent::ClipboardWrite { text }) => {
                    Reply::ClipboardWrite { id, text }
                }
                Ok(blitz_terminal::SessionEvent::ClipboardRead { selection }) => {
                    Reply::ClipboardRead { id, selection }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => return,
            };
            if event_out.send(Outgoing::reply(reply)).await.is_err() {
                return;
            }
        }
    });
    let mut last: Option<Arc<Frame>> = None;
    // The images the frontend holds: those the last frame placed.
    let mut sent: Vec<(u64, Arc<ImageData>)> = Vec::new();
    'frames: loop {
        let Ok(mut permit) = out.reserve().await else {
            break;
        };
        let frame = frames.borrow_and_update().clone();
        if last.as_ref().is_none_or(|last| !Arc::ptr_eq(last, &frame)) {
            let mut placed: Vec<(u64, Arc<ImageData>)> = Vec::new();
            for placement in &frame.images {
                let Some(data) = &placement.data else {
                    continue;
                };
                if placed.iter().any(|(image, _)| *image == placement.id) {
                    continue;
                }
                placed.push((placement.id, data.clone()));
                if sent
                    .iter()
                    .any(|(image, held)| *image == placement.id && Arc::ptr_eq(held, data))
                {
                    continue;
                }
                permit.send(Outgoing::reply(Reply::Image {
                    id,
                    image_id: placement.id,
                    data: data.clone(),
                }));
                let Ok(next) = out.reserve().await else {
                    break 'frames;
                };
                permit = next;
            }
            sent = placed;
            let (written, leaving) = oneshot::channel();
            permit.send(Outgoing::Update {
                id,
                previous: last.replace(frame.clone()),
                next: frame,
                written,
            });
            diag::stage(id, Stage::FrameQueued);
            // An error means the writer is gone, which the next reserve notices.
            let _ = leaving.await;
        } else {
            drop(permit);
        }
        if frames.changed().await.is_err() {
            break;
        }
    }
    event_task.abort();
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_waits_for_capacity_and_keeps_the_delta_chain() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("the test runtime builds");
        runtime.block_on(async {
            let (out, mut queue) = mpsc::channel(1);
            out.send(Outgoing::reply(Reply::Sessions(Vec::new())))
                .await
                .expect("the filler fits");
            let (updates, watched) = watch::channel(Arc::new(Frame::default()));
            let (_events_tx, events_rx) = broadcast::channel(4);
            let task = tokio::spawn(view(SessionId(1), watched, events_rx, out.clone()));
            tokio::task::yield_now().await;

            let first = Frame {
                title: "first".into(),
                ..Frame::default()
            };
            updates.send_replace(Arc::new(first));
            let second = Frame {
                title: "second".into(),
                ..Frame::default()
            };
            updates.send_replace(Arc::new(second));

            assert!(matches!(queue.recv().await, Some(Outgoing::Reply(_))));
            let Some(Outgoing::Update {
                id,
                previous,
                next,
                written,
            }) = queue.recv().await
            else {
                panic!("the view sends an update after capacity returns");
            };
            assert_eq!(id, SessionId(1));
            assert!(previous.is_none());
            assert_eq!(next.title, "second");

            // Frames that arrive while an update is in flight wait, and only the newest goes.
            for title in ["third", "fourth"] {
                updates.send_replace(Arc::new(Frame {
                    title: title.into(),
                    ..Frame::default()
                }));
                tokio::task::yield_now().await;
                assert!(queue.try_recv().is_err());
            }
            written.send(()).expect("the view waits");
            let Some(Outgoing::Update { previous, next, .. }) = queue.recv().await else {
                panic!("the view sends the next update");
            };
            let previous = previous.expect("a delta follows the previous frame");
            assert_eq!(previous.title, "second");
            assert_eq!(next.title, "fourth");
            task.abort();
        });
    }
}
