//! Starting shells in new tabs, on the session server or the elevated one.

use crate::{Blitz, LiveTab, ai, elevate, i18n::Text, line, next_tab_id};
use blitz_core::{Frame, Launch, TabId};
use blitz_ipc::{Client, Frames, Session, SessionInfo};
use blitz_plugins::ManagedProgram;
use gpui::{Context, Task, Window};
use std::{
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

pub(crate) enum FrameSource {
    Connected(Frames),
    /// A managed shell to verify before it starts.
    Install(ManagedProgram),
    /// Starts the shell on the elevated session server, once the user consents.
    Elevate(Option<ManagedProgram>),
}

/// How long to wait for an elevated server that should already be running before prompting.
const ELEVATION_PROBE: Duration = Duration::from_millis(300);

/// How long the elevated server may take to answer once the user consented.
const ELEVATION_TIMEOUT: Duration = Duration::from_secs(5);

/// A connection to the elevated session server: an existing one for this frontend, or a new
/// one started through the consent prompt. Blocks while the prompt is open, so call it off
/// the UI thread.
async fn elevation_client() -> Result<Client, blitz_ipc::ElevateError> {
    let failed = blitz_ipc::ElevateError::Failed;
    let nonce = elevation_nonce();
    let endpoint = blitz_ipc::Endpoint::locate()
        .and_then(|endpoint| endpoint.elevated())
        .map(|endpoint| endpoint.with_pipe_nonce(nonce))
        .map_err(|err| failed(err.to_string()))?;
    // Another window of this frontend may have started the server already.
    if let Ok((client, _)) = reach(endpoint.clone(), ELEVATION_PROBE).await {
        return Ok(client);
    }
    let server = std::env::current_exe()
        .map(|exe| exe.with_file_name(format!("blitz-server{}", std::env::consts::EXE_SUFFIX)))
        .map_err(|err| failed(err.to_string()))?;
    blitz_ipc::elevate::start_server(&server, endpoint.dir(), std::process::id(), nonce)?;
    reach(endpoint, ELEVATION_TIMEOUT)
        .await
        .map(|(client, _)| client)
        .map_err(|reason| failed(format!("the elevated server did not answer: {reason}")))
}

/// A random value kept for the lifetime of this frontend, so the elevated pipe's name is
/// not predictable before the consent prompt.
fn elevation_nonce() -> &'static str {
    static NONCE: OnceLock<String> = OnceLock::new();
    NONCE.get_or_init(|| {
        let mut bytes = [0u8; 16];
        if getrandom::fill(&mut bytes).is_err() {
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |duration| duration.as_nanos() as u64)
                ^ (u64::from(std::process::id()) << 32);
            bytes[..8].copy_from_slice(&seed.to_le_bytes());
            bytes[8..].copy_from_slice(&seed.rotate_left(32).to_le_bytes());
        }
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    })
}

/// Connects to a server that should already be running, never starting one.
async fn reach(
    endpoint: blitz_ipc::Endpoint,
    timeout: Duration,
) -> Result<(Client, Vec<SessionInfo>), String> {
    let (client, ready) = Client::start(blitz_ipc::Options {
        endpoint,
        server: None,
        timeout,
    });
    match ready.recv().await {
        Ok(Ok(sessions)) => Ok((client, sessions)),
        Ok(Err(reason)) => Err(reason),
        Err(_) => Err("the client stopped".into()),
    }
}

impl Blitz {
    /// Chooses the shell for new tabs and remembers it for the next launch.
    pub(crate) fn choose_shell(&mut self, choice: Option<usize>, cx: &mut Context<Self>) {
        self.shell = choice;
        self.config.prefs.shell = choice.map(|i| self.shells.shells[i].id.clone());
        self.config.save_prefs(cx);
    }

    /// Opens the settings file in the system's editor for TOML files.
    pub(crate) fn open_settings_file(&self, cx: &mut Context<Self>) {
        if let Some(path) = &self.config.settings_path {
            cx.open_with_system(path);
        }
    }

    /// What a new tab runs: the chosen shell, or the system default, starting in the focused
    /// tab's working directory when that preference is on.
    pub(crate) fn launch(&self) -> Launch {
        let mut launch = self
            .shell
            .and_then(|i| self.shells.shells.get(i))
            .map_or_else(blitz_plugins::system_default, |shell| shell.launch.clone());
        if self.config.prefs.current_directory
            && let Some(cwd) = self.frame().cwd.clone()
        {
            launch.cwd = Some(cwd);
        }
        launch
    }

    /// Applies launch-time shell helpers enabled by current settings, and plugin tools.
    pub(crate) fn spawn_launch(&self, base: &Launch) -> Launch {
        let mut launch = base.clone();
        if self.config.settings.terminal.open_command {
            blitz_plugins::open_command::apply(&mut launch, self.open_bin.as_deref());
        }
        self.apply_tools(&mut launch);
        blitz_plugins::rulesets::apply(&mut launch, self.config.settings.terminal.tool_rulesets);
        launch
    }

    pub(crate) fn open(
        &mut self,
        name: Option<String>,
        launch: Launch,
        grid: (u16, u16),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        let id = self.open_with(name, launch, grid, None, w, cx);
        if self.restored {
            self.tab_sound();
        }
        id
    }

    /// Opens a tab whose new shell starts above `history` from an earlier session.
    pub(crate) fn open_with(
        &mut self,
        name: Option<String>,
        launch: Launch,
        grid: (u16, u16),
        history: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        // Retries a tool whose download failed; tools already checked cost nothing.
        self.prepare_tools(cx);
        // Duplicated and reopened tabs keep their own launch even after the menu choice changes.
        let managed = self
            .shells
            .shells
            .iter()
            .find(|shell| shell.launch.program == launch.program && shell.managed.is_some())
            .and_then(|shell| shell.managed.clone());
        let Some(program) = managed else {
            return self.open_prepared(name, launch, grid, history, w, cx);
        };
        let id = self.add(
            name,
            (launch, grid),
            None,
            FrameSource::Install(program),
            w,
            cx,
        );
        if let Some(tab) = self.live.get_mut(&id) {
            tab.history = history;
            tab.line = ai::fresh_line();
        }
        id
    }

    /// The launch is a system shell or its managed package has already been verified.
    pub(crate) fn open_prepared(
        &mut self,
        name: Option<String>,
        launch: Launch,
        grid: (u16, u16),
        history: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        let spawn = self.spawn_launch(&launch);
        let (session, updates) = self.client.restore(spawn, grid, history);
        let id = self.add(
            name,
            (launch, grid),
            Some(session),
            FrameSource::Connected(updates),
            w,
            cx,
        );
        if let Some(tab) = self.live.get_mut(&id) {
            tab.line = ai::fresh_line();
        }
        id
    }

    /// Opens one administrator shell: the system launcher in front of the shell on Unix, or
    /// the shell on the elevated session server on Windows. Neither changes the chosen shell.
    pub(crate) fn admin(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(method) = elevate::method() else {
            return;
        };
        let shell = self.launch();
        let id = match &method {
            elevate::Method::Launcher(_) => {
                let launch = elevate::launch(&method, &shell);
                self.open(None, launch, self.grid, w, cx)
            }
            elevate::Method::Server => {
                if self.prompting.is_some() {
                    return;
                }
                let id = self.open_elevated(shell, w, cx);
                self.tab_sound();
                self.prompting = Some(id);
                id
            }
        };
        if let Some(tab) = self.live.get_mut(&id) {
            tab.elevated = true;
        }
        self.select(id);
    }

    /// Opens a tab whose shell starts on the elevated session server, asking for consent
    /// first when no server of this frontend is running.
    pub(crate) fn open_elevated(
        &mut self,
        launch: Launch,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        let managed = self
            .shells
            .shells
            .iter()
            .find(|shell| shell.launch.program == launch.program && shell.managed.is_some())
            .and_then(|shell| shell.managed.clone());
        self.add(
            None,
            (launch, self.grid),
            None,
            FrameSource::Elevate(managed),
            w,
            cx,
        )
    }

    /// Shows a session in a new tab.
    pub(crate) fn add(
        &mut self,
        name: Option<String>,
        (launch, grid): (Launch, (u16, u16)),
        session: Option<Session>,
        source: FrameSource,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> TabId {
        let id = next_tab_id();
        let elevated = matches!(&source, FrameSource::Elevate(_));
        if matches!(
            &source,
            FrameSource::Install(_) | FrameSource::Elevate(Some(_))
        ) {
            let name = self
                .shells
                .shells
                .iter()
                .find(|shell| shell.launch.program == launch.program)
                .map(|shell| shell.name.clone())
                .unwrap_or_default();
            self.installing.push((id, name));
        }
        let task = cx.spawn_in(w, async move |view, cx| {
            let updates = match source {
                FrameSource::Connected(frames) => frames,
                FrameSource::Install(program) => {
                    let result = cx
                        .background_executor()
                        .spawn(async move { program.prepare() })
                        .await;
                    let Ok(Some(frames)) = view.update_in(cx, |app, _, cx| {
                        app.installing.retain(|(tab, _)| *tab != id);
                        if let Err(err) = result {
                            let error = err.to_string();
                            let message = app.format(Text::ShellSetupFailed, &[("error", &error)]);
                            app.fail(id, message, cx);
                            return None;
                        }
                        let tab = app.live.get_mut(&id)?;
                        let (base, grid, history) =
                            (tab.launch.clone(), tab.grid, tab.history.take());
                        let spawn = app.spawn_launch(&base);
                        let (session, frames) = app.client.restore(spawn, grid, history);
                        let tab = app.live.get_mut(&id)?;
                        tab.session = Some(session);
                        app.persist();
                        cx.notify();
                        Some(frames)
                    }) else {
                        return;
                    };
                    frames
                }
                FrameSource::Elevate(managed) => {
                    if let Some(program) = managed {
                        let result = cx
                            .background_executor()
                            .spawn(async move { program.prepare() })
                            .await;
                        let _ = view.update(cx, |app, cx| {
                            app.installing.retain(|(tab, _)| *tab != id);
                            cx.notify();
                        });
                        if let Err(err) = result {
                            let error = err.to_string();
                            let _ = view.update_in(cx, |app, _, cx| {
                                app.end_prompt(id);
                                let message =
                                    app.format(Text::ShellSetupFailed, &[("error", &error)]);
                                app.fail(id, message, cx);
                            });
                            return;
                        }
                    }
                    let result = cx
                        .background_executor()
                        .spawn(async move { elevation_client().await })
                        .await;
                    let client = match result {
                        Ok(client) => client,
                        Err(err) => {
                            let _ = view.update_in(cx, |app, _, cx| {
                                app.end_prompt(id);
                                let message = match err {
                                    blitz_ipc::ElevateError::Cancelled => {
                                        app.tr(Text::ElevationCancelled).to_string()
                                    }
                                    blitz_ipc::ElevateError::Failed(error) => {
                                        app.format(Text::ElevationFailed, &[("error", &error)])
                                    }
                                };
                                app.fail(id, message, cx);
                            });
                            return;
                        }
                    };
                    let Ok(Some(frames)) = view.update_in(cx, |app, _, cx| {
                        app.end_prompt(id);
                        let tab = app.live.get_mut(&id)?;
                        let (base, grid, history) =
                            (tab.launch.clone(), tab.grid, tab.history.take());
                        let spawn = app.spawn_launch(&base);
                        let (session, frames) = client.restore(spawn, grid, history);
                        let tab = app.live.get_mut(&id)?;
                        tab.session = Some(session);
                        app.persist();
                        cx.notify();
                        Some(frames)
                    }) else {
                        return;
                    };
                    frames
                }
            };
            while let Ok(frame) = updates.recv().await {
                let update = view.update_in(cx, |app, w, cx| app.receive(id, frame, w, cx));
                if update.is_err() {
                    break;
                }
            }
        });
        self.live.insert(
            id,
            LiveTab {
                loading: session.is_none(),
                opened: Instant::now(),
                session,
                frame: Arc::default(),
                launch,
                elevated,
                name,
                group_tint: None,
                tint: None,
                pinned: false,
                activity: false,
                grid,
                history: None,
                line: line::Line::default(),
                _updates: task,
            },
        );
        self.strip.open(id);
        id
    }

    /// Streams a session's frames into this window until the channel closes.
    pub(crate) fn watch_frames(
        id: TabId,
        updates: Frames,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn_in(w, async move |view, cx| {
            while let Ok(frame) = updates.recv().await {
                if view
                    .update_in(cx, |app, w, cx| app.receive(id, frame, w, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
    }

    /// Stops treating `id` as waiting for a consent prompt.
    pub(crate) fn end_prompt(&mut self, id: TabId) {
        if self.prompting == Some(id) {
            self.prompting = None;
        }
    }

    /// Shows why a tab could not start, in the tab itself.
    pub(crate) fn fail(&mut self, id: TabId, message: String, cx: &mut Context<Self>) {
        blitz_diagnostics::event(blitz_diagnostics::Event::LaunchFailed);
        if let Some(tab) = self.live.get_mut(&id) {
            tab.loading = false;
            tab.frame = Arc::new(Frame {
                error: Some(message),
                ..Default::default()
            });
        }
        cx.notify();
    }
}
