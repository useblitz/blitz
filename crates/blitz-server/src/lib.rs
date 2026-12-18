//! The per-user session server (ADR 0001).
//!
//! It owns every shell, PTY and Ghostty terminal, so a frontend can close, crash or restart
//! without ending them. Frontends attach to sessions by ID. Each attachment receives a full
//! frame and then only the rows that changed; frames a slow frontend has not taken yet are
//! coalesced, so it always catches up to the latest state. A dropped connection detaches its
//! sessions, which stay running as orphans until a frontend attaches again. A session ends
//! when a frontend closes it or its shell exits with nobody watching. The server exits once
//! it has no sessions and no frontends.

use blitz_core::{Frame, SessionId};
use blitz_diagnostics::{self as diag, Event as Log, Stage};
use blitz_ipc::{
    Endpoint, Gate, Listener, SessionInfo, Stream,
    protocol::{self, Reply, Request, Update, VERSION},
};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, watch},
    task::AbortHandle,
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
    session: blitz_terminal::Session,
    launch: blitz_core::Launch,
    frames: watch::Receiver<Arc<Frame>>,
    viewers: usize,
    ended: bool,
    order: u64,
}

#[derive(Default)]
struct State {
    sessions: HashMap<SessionId, Entry>,
    created: u64,
    clients: usize,
    served: bool,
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
    tokio::spawn(accept(listener, state.clone(), options.client));
    let mut idle_since: Option<Instant> = None;
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let (idle, served) = {
            let state = lock(&state);
            (
                state.sessions.is_empty() && state.clients == 0,
                state.served,
            )
        };
        if !idle {
            idle_since = None;
            continue;
        }
        let grace = match (served, options.client) {
            (false, _) => options.startup_grace,
            // A server that serves one frontend leaves with it.
            (true, Some(_)) => Duration::ZERO,
            (true, None) => options.idle_grace,
        };
        if idle_since.get_or_insert_with(Instant::now).elapsed() >= grace {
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
    {
        let mut state = lock(&state);
        diag::event(Log::ClientConnected);
        state.clients += 1;
        state.served = true;
    }
    let (out, mut outgoing) = mpsc::channel::<Reply>(64);
    let writing = tokio::spawn(async move {
        while let Some(reply) = outgoing.recv().await {
            if protocol::write(&mut writer, &reply).await.is_err() {
                diag::event(Log::IpcWriteFailed);
                break;
            }
            if let Reply::Update { id, .. } = reply {
                diag::stage(id, Stage::FrameSent);
            }
        }
    });
    let mut views = HashMap::new();
    while let Ok(request) = protocol::read::<_, Request>(&mut reader).await {
        handle(request, &state, &out, &mut views).await;
    }
    diag::event(Log::ClientDisconnected);
    for (id, view) in views {
        view.abort();
        detach(&state, id);
    }
    lock(&state).clients -= 1;
    writing.abort();
}

async fn handle(
    request: Request,
    state: &Shared,
    out: &mpsc::Sender<Reply>,
    views: &mut HashMap<SessionId, AbortHandle>,
) {
    match request {
        Request::Hello { .. } => {}
        Request::List => {
            let _ = out.send(Reply::Sessions(list(state))).await;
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
            let pending = lock(state).sessions.get(&id).map(|e| e.session.export());
            let export = match pending {
                Some(pending) => tokio::time::timeout(EXPORT_TIMEOUT, pending.recv())
                    .await
                    .ok()
                    .and_then(Result::ok),
                None => None,
            };
            let export = export.unwrap_or_default();
            let reply = Reply::Exported {
                id,
                history: export.history,
                cwd: export.cwd,
            };
            let _ = out.send(reply).await;
        }
        Request::Text { id, start, end } => {
            let pending = lock(state)
                .sessions
                .get(&id)
                .map(|entry| entry.session.text(start, end));
            let text = match pending {
                Some(pending) => tokio::time::timeout(EXPORT_TIMEOUT, pending.recv())
                    .await
                    .ok()
                    .and_then(Result::ok),
                None => None,
            };
            let text = text.unwrap_or_default();
            let _ = out.send(Reply::Text { id, text }).await;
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
        Request::Resize { id, cols, rows } => {
            if let Some(entry) = lock(state).sessions.get(&id) {
                entry.session.resize(cols, rows);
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
        Request::Close { id } => {
            diag::session(id, Log::SessionClosed);
            if let Some(view) = views.remove(&id) {
                view.abort();
            }
            // Dropping the session ends its shell.
            let entry = lock(state).sessions.remove(&id);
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
    let (session, updates) =
        blitz_terminal::Session::spawn_tracked(id, launch.clone(), cols, rows, history);
    let (frames, latest) = watch::channel(Arc::<Frame>::default());
    guard.created += 1;
    let order = guard.created;
    guard.sessions.insert(
        id,
        Entry {
            session,
            launch,
            frames: latest,
            viewers: 0,
            ended: false,
            order,
        },
    );
    tokio::spawn(pump(state.clone(), id, updates, frames));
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
            state.sessions.remove(&id);
        }
    }
}

async fn attach(
    state: &Shared,
    id: SessionId,
    out: &mpsc::Sender<Reply>,
    views: &mut HashMap<SessionId, AbortHandle>,
) {
    if views.contains_key(&id) {
        return;
    }
    let frames = lock(state).sessions.get_mut(&id).map(|entry| {
        entry.viewers += 1;
        entry.frames.clone()
    });
    match frames {
        Some(frames) => {
            diag::session(id, Log::Attached);
            let task = tokio::spawn(view(id, frames, out.clone()));
            views.insert(id, task.abort_handle());
        }
        None => {
            let _ = out.send(Reply::Gone { id }).await;
        }
    }
}

fn detach(state: &Shared, id: SessionId) {
    diag::session(id, Log::Detached);
    let mut state = lock(state);
    if let Some(entry) = state.sessions.get_mut(&id) {
        entry.viewers = entry.viewers.saturating_sub(1);
        if entry.ended && entry.viewers == 0 {
            state.sessions.remove(&id);
        }
    }
}

/// Sends one attachment its frames: all rows first, then the rows that changed. While the
/// connection is busy, newer frames replace older ones instead of queueing.
async fn view(id: SessionId, mut frames: watch::Receiver<Arc<Frame>>, out: mpsc::Sender<Reply>) {
    let mut last: Option<Arc<Frame>> = None;
    loop {
        let frame = frames.borrow_and_update().clone();
        if last.as_ref().is_none_or(|last| !Arc::ptr_eq(last, &frame)) {
            let update = Update::between(last.as_deref(), &frame);
            if out.send(Reply::Update { id, update }).await.is_err() {
                return;
            }
            diag::stage(id, Stage::FrameQueued);
            last = Some(frame);
        }
        if frames.changed().await.is_err() {
            return;
        }
    }
}
