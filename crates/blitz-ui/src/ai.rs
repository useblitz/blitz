//! Ask AI: one question at the cursor, one command back. Off unless a mode is chosen.
//!
//! Nothing is sent before the user presses Enter on a question, and nothing is run: an answer
//! goes to the prompt without a line feed, or to the clipboard when Blitz cannot tell what is
//! already typed there.

use crate::{
    Blitz, TabId, TextEdit,
    builtin::{Builtin, Phase},
    i18n::Text,
    line::{Input, Line},
    selection::Copied,
    settings::{Field, Target},
};
use blitz_ai::{Answer, Cancel, Endpoint, Error, Question};
use blitz_core::{Key, Mods};
use blitz_settings::AiMode;
use gpui::{AppContext, Bounds, ClipboardItem, Context, Pixels, SharedString, Task, Window};
use std::{
    io,
    time::{Duration, Instant},
};
use unicode_segmentation::UnicodeSegmentation;

pub(crate) const SHORTCUT: &str = if cfg!(target_os = "macos") {
    "Cmd+I"
} else {
    "Ctrl+Shift+I"
};

/// How long a shell gets to delete the typed line before the answer replaces it.
const ERASE_POLLS: usize = 40;
const ERASE_POLL: Duration = Duration::from_millis(25);

/// How an answer gets to the prompt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Insertion {
    /// Type this behind what is there.
    Append(String),
    /// Delete this many characters first, then type the command.
    Replace(usize),
}

/// The smallest change from the typed line to the command, or nothing when only the clipboard
/// is safe.
fn insertion(line: Option<&str>, answer: &Answer) -> Option<Insertion> {
    let line = line.filter(|_| answer.single_line())?;
    Some(match answer.command.strip_prefix(line) {
        Some(rest) => Insertion::Append(rest.to_owned()),
        None if line.trim().is_empty() => Insertion::Append(answer.command.clone()),
        None => Insertion::Replace(line.graphemes(true).count()),
    })
}

/// A model ID without the organization or path before it.
pub(crate) fn model_name(id: &str) -> &str {
    id.rsplit('/').find(|part| !part.is_empty()).unwrap_or(id)
}

pub(crate) enum State {
    Idle,
    /// Dropping the task discards a late answer.
    Thinking(#[allow(dead_code)] Task<()>),
    Answered(Answer, Option<Insertion>),
    Failed(SharedString),
}

/// The open panel.
pub(crate) struct Ask {
    pub id: TabId,
    pub query: TextEdit,
    pub state: State,
    /// The text on screen the panel belongs to, in window coordinates.
    pub anchor: Bounds<Pixels>,
    /// Selected terminal output to send along.
    pub output: Option<String>,
    /// What was typed at the prompt when the panel opened.
    pub line: Option<String>,
    pub opened: Instant,
    /// When the state last changed, for its animation.
    pub changed: Instant,
    /// Why an answer could not be inserted.
    pub notice: Option<Text>,
    /// The question the answer belongs to.
    asked: String,
    _insert: Option<Task<()>>,
    /// Stops the request this panel started, when one is in flight.
    cancel: Option<Cancel>,
}

impl Ask {
    fn set(&mut self, state: State) {
        self.state = state;
        self.changed = Instant::now();
    }

    fn cancel_request(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.cancel();
        }
    }

    /// Whether Enter takes the answer. Once the text changes, Enter asks again.
    pub fn ready(&self) -> bool {
        matches!(
            &self.state,
            State::Answered(answer, _) if !answer.command.is_empty() || !answer.settings.is_empty()
        ) && self.query.text == self.asked
    }
}

/// Whether an OpenRouter key is stored. The key itself is only read to send a question.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum KeyState {
    #[default]
    Unknown,
    Checking,
    Missing,
    Saved,
}

/// The models one server offers.
#[derive(Default)]
struct Models {
    /// The mode and address they belong to.
    source: String,
    names: Vec<String>,
    loading: Option<Task<()>>,
    cancel: Option<Cancel>,
}

#[derive(Default)]
pub(crate) struct Ai {
    pub ask: Option<Ask>,
    /// The panel on its way out. It is only drawn and takes no input.
    pub closing: Option<Ask>,
    pub key: KeyState,
    models: Models,
    /// When the user last typed into a shell, to start the built-in model while idle.
    last_input: Option<Instant>,
}

/// How long nobody types before the built-in model starts.
const IDLE: Duration = Duration::from_secs(5);

/// How often an active preparation is checked and its progress redrawn.
const IDLE_POLL: Duration = Duration::from_secs(1);
/// How often idle state is checked when there is no model work to watch.
const REST_POLL: Duration = Duration::from_secs(5);
const WAIT_POLL: Duration = Duration::from_millis(250);

/// Why a question has no answer.
enum Failure {
    Ask(Error),
    /// The built-in model could not be prepared, in the service's words.
    Builtin(String),
    NoBuiltin,
    Cancelled,
}

impl Ai {
    /// Closes the panel, stopping its request, and leaves the picture to fade out.
    pub fn dismiss(&mut self) -> bool {
        let Some(mut ask) = self.ask.take() else {
            return false;
        };
        ask.cancel_request();
        if matches!(ask.state, State::Thinking(_)) {
            ask.state = State::Thinking(Task::ready(()));
        }
        ask._insert = None;
        self.closing = Some(ask);
        true
    }
}

/// The credential holding the OpenRouter key. Like the history key, each data folder has its
/// own, so a test profile never touches the real one.
fn credential() -> io::Result<keyring::Entry> {
    let dir = blitz_fetch::Store::data_dir()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no data folder"))?;
    let user = format!("openrouter-key {}", dir.display());
    keyring::Entry::new("Blitz", &user).map_err(io::Error::other)
}

fn read_key() -> Option<String> {
    let secret = credential().ok()?.get_secret().ok()?;
    String::from_utf8(secret).ok().filter(|key| !key.is_empty())
}

fn write_key(key: Option<&str>) -> io::Result<()> {
    let entry = credential()?;
    match key {
        Some(key) => entry.set_secret(key.as_bytes()).map_err(io::Error::other),
        None if entry.get_secret().is_err() => Ok(()),
        None => entry.delete_credential().map_err(io::Error::other),
    }
}

impl Blitz {
    pub fn ai_mode(&self) -> AiMode {
        self.config.settings.ai.mode
    }

    /// Whether Ask AI is offered for the active tab (a terminal session or Settings).
    pub fn can_ask(&self) -> bool {
        self.ai_mode() != AiMode::Off
            && (self.session().is_some() || self.strip.active() == Some(crate::SETTINGS))
    }

    /// The panel, while its pane has focus.
    pub fn ask(&self) -> Option<&Ask> {
        self.ai
            .ask
            .as_ref()
            .filter(|ask| self.strip.active() == Some(ask.id))
    }

    /// Notes input for the focused shell before it is sent.
    pub fn track_line(&mut self, input: Input) {
        self.ai.last_input = Some(Instant::now());
        if let Some(tab) = self.strip.active().and_then(|id| self.live.get_mut(&id)) {
            tab.line.input(&tab.frame, input);
        }
    }

    /// What is typed at a pane's prompt, as far as Blitz can tell.
    fn typed_line(&self, id: TabId) -> Option<String> {
        let tab = self.live.get(&id)?;
        tab.line.read(&tab.frame, usize::from(tab.grid.0))
    }

    /// Opens the panel for the focused pane or Settings tab. A question that was
    /// already typed elsewhere is asked right away.
    pub fn open_ask(&mut self, question: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.strip.active().filter(|_| self.can_ask()) else {
            return;
        };
        self.tab_search.blur();
        let anchor = if id == crate::SETTINGS {
            let vw = f32::from(w.viewport_size().width);
            let left = ((vw - 440.) / 2.).max(8.);
            Bounds::new(
                gpui::point(gpui::px(left), gpui::px(76.)),
                gpui::size(gpui::px(0.), gpui::px(0.)),
            )
        } else {
            let Some(anchor) = crate::ui::ask_anchor(self, id) else {
                return;
            };
            anchor
        };
        let now = Instant::now();
        let mut ask = Ask {
            id,
            query: TextEdit::new(question.clone().unwrap_or_default()),
            state: State::Idle,
            anchor,
            output: None,
            line: self.typed_line(id),
            opened: now,
            changed: now,
            notice: None,
            asked: String::new(),
            _insert: None,
            cancel: None,
        };
        match self.selection().and_then(|s| s.text(&self.frame())) {
            Some(Copied::Visible(text)) => ask.output = Some(text),
            Some(Copied::Beyond(start, end)) => {
                if let Some(session) = self.session() {
                    let text = session.text(start, end);
                    cx.spawn(async move |view, cx| {
                        let Ok(text) = text.recv().await else {
                            return;
                        };
                        let _ = view.update(cx, |app, cx| {
                            if let Some(ask) = app.ai.ask.as_mut().filter(|ask| ask.opened == now) {
                                ask.output = Some(text).filter(|text| !text.is_empty());
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
            }
            None => {}
        }
        if let Some(mut old) = self.ai.ask.take() {
            old.cancel_request();
        }
        self.ai.closing = None;
        self.ai.ask = Some(ask);
        if question.is_some() {
            self.submit_ask(cx);
        }
        w.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    pub fn close_ask(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.ai.dismiss() {
            w.notify_text_input_changed(&self.focus);
            cx.notify();
        }
    }

    /// Enter in the panel: takes a ready answer, or asks.
    pub fn accept_ask(&mut self, cx: &mut Context<Self>) {
        if self.ask().is_some_and(Ask::ready) {
            self.take_answer(cx);
        } else {
            self.submit_ask(cx);
        }
    }

    fn submit_ask(&mut self, cx: &mut Context<Self>) {
        let settings = self.config.settings.ai.clone();
        let Some(id) = self.ask().map(|ask| ask.id) else {
            return;
        };
        let shell = self.live.get(&id).and_then(|tab| {
            let name = tab.launch.program.file_stem()?;
            Some(name.to_string_lossy().into_owned())
        });
        // Only a folder the shell reported: the start folder may be long left, or on another
        // computer over SSH.
        let cwd = self.live.get(&id).and_then(|tab| {
            let cwd = tab.frame.cwd.as_ref()?;
            Some(cwd.display().to_string())
        });
        let line = self.typed_line(id);
        let explain = self.tr(Text::AiExplain).to_string();
        let settings_context = self.settings_context();
        let Some(ask) = &mut self.ai.ask else {
            return;
        };
        let typed = ask.query.text.trim().to_owned();
        let text = match (typed.is_empty(), &ask.output) {
            (false, _) => typed,
            (true, Some(_)) => explain,
            (true, None) => return,
        };
        ask.cancel_request();
        // A new question while an answer shows refines that answer.
        let previous = match std::mem::replace(&mut ask.state, State::Idle) {
            State::Answered(answer, _) => Some((ask.asked.clone(), answer)),
            _ => None,
        };
        ask.asked.clone_from(&ask.query.text);
        ask.line.clone_from(&line);
        ask.notice = None;
        let output = ask.output.clone();
        let opened = ask.opened;
        let cancel = Cancel::new();
        ask.cancel = Some(cancel.clone());
        let question = Question {
            text,
            os: std::env::consts::OS.into(),
            shell: shell.unwrap_or_default(),
            cwd,
            line,
            output,
            settings: Some(settings_context),
            previous,
        };
        let builtin = (settings.mode == AiMode::Builtin).then(|| cx.global::<Builtin>().clone());
        let task = cx.spawn(async move |view, cx| {
            // A question starts the built-in model at once, and waits while it gets ready.
            let own = match builtin {
                None => Ok(None),
                Some(builtin) => {
                    builtin.start();
                    loop {
                        if cancel.is_cancelled() {
                            break Err(Failure::Cancelled);
                        }
                        match builtin.phase() {
                            Phase::Ready => {
                                if let Some(endpoint) = builtin.endpoint() {
                                    break Ok(Some(endpoint));
                                }
                            }
                            Phase::Failed(error) => break Err(Failure::Builtin(error)),
                            Phase::Idle => break Err(Failure::NoBuiltin),
                            Phase::Downloading { .. } | Phase::Starting => {}
                        }
                        cx.background_executor().timer(WAIT_POLL).await;
                    }
                }
            };
            let result = match own {
                Err(failure) => Err(failure),
                Ok(own) => {
                    let request_cancel = cancel.clone();
                    cx.background_spawn(async move {
                        let result = match (settings.mode, own) {
                            (AiMode::Builtin, Some(endpoint)) => endpoint.ask_cancellable(
                                blitz_ai::FIRST_MODEL,
                                &question,
                                &request_cancel,
                            ),
                            (AiMode::Off | AiMode::Builtin, _) => Err(Error::Unreachable),
                            (AiMode::Local, _) => Endpoint::local(&settings.local_url)
                                .ask_cancellable(&settings.local_model, &question, &request_cancel),
                            (AiMode::OpenRouter, _) => {
                                let key = read_key().ok_or(Error::Unauthorized)?;
                                Endpoint::openrouter(Some(key)).ask_cancellable(
                                    &settings.openrouter_model,
                                    &question,
                                    &request_cancel,
                                )
                            }
                        };
                        if request_cancel.is_cancelled() {
                            Err(Error::Cancelled)
                        } else {
                            result
                        }
                    })
                    .await
                    .map_err(Failure::Ask)
                }
            };
            let _ = view.update(cx, |app, cx| {
                let state = match result {
                    Ok(answer) => {
                        let line = app.ai.ask.as_ref().and_then(|ask| ask.line.as_deref());
                        let insertion = insertion(line, &answer);
                        State::Answered(answer, insertion)
                    }
                    Err(Failure::Cancelled | Failure::Ask(Error::Cancelled)) => return,
                    Err(Failure::Ask(error)) => State::Failed(app.ai_error(&error)),
                    Err(Failure::Builtin(error)) => {
                        let model = app.builtin_name().unwrap_or_default();
                        State::Failed(
                            app.format(
                                Text::AiBuiltinFailed,
                                &[("model", &model), ("error", &error)],
                            )
                            .into(),
                        )
                    }
                    Err(Failure::NoBuiltin) => State::Failed(app.tr(Text::AiNoBuiltin)),
                };
                if let Some(ask) = app.ai.ask.as_mut().filter(|ask| ask.opened == opened) {
                    // Typing over the question refines it.
                    if ask.query.text == ask.asked {
                        ask.query.move_to(0, false);
                        ask.query.move_to(ask.query.text.len(), true);
                    }
                    ask.cancel = None;
                    ask.set(state);
                    cx.notify();
                }
            });
        });
        ask.set(State::Thinking(task));
        cx.notify();
    }

    /// The selected built-in model's name, if this computer can run one.
    pub fn builtin_name(&self) -> Option<String> {
        let id = &self.config.settings.ai.builtin_model;
        let selected = if id == blitz_ai::FIRST_MODEL {
            self.shells.runnable_models().next()
        } else {
            self.shells
                .runnable_models()
                .find(|(model, _)| model.id == *id)
                .or_else(|| self.shells.runnable_models().next())
        };
        selected.map(|(model, _)| model.spec.name.clone())
    }

    /// IDs of every built-in model that can run on this computer.
    pub fn builtin_models(&self) -> Vec<String> {
        self.shells
            .runnable_models()
            .map(|(model, _)| model.id.clone())
            .collect()
    }

    /// Display label for a built-in model setting value (`auto` or a model ID).
    pub fn builtin_model_label(&self, value: &str) -> String {
        let model = if value == blitz_ai::FIRST_MODEL {
            self.shells.runnable_models().next()
        } else {
            self.shells
                .runnable_models()
                .find(|(model, _)| model.id == value)
                .or_else(|| self.shells.runnable_models().next())
        };
        match model {
            Some((model, _)) => {
                let gb = model.spec.size as f64 / 1_000_000_000.0;
                format!("{} · {gb:.1} GB", model.spec.name)
            }
            None => value.to_owned(),
        }
    }

    /// What the panel says while it waits. Downloads show in the ribbon's download indicator.
    pub fn ai_progress(&self, cx: &gpui::App) -> SharedString {
        if self.ai_mode() == AiMode::Builtin {
            let builtin = cx.global::<Builtin>();
            if builtin.phase() == Phase::Starting {
                let model = builtin.name().unwrap_or_default();
                return self.format(Text::AiStarting, &[("model", &model)]).into();
            }
        }
        self.tr(Text::AiThinking)
    }

    /// The built-in model's name and bytes so far, while it downloads.
    pub fn builtin_download(&self, cx: &gpui::App) -> Option<(String, u64, u64)> {
        if self.ai_mode() != AiMode::Builtin {
            return None;
        }
        let builtin = cx.global::<Builtin>();
        match builtin.phase() {
            Phase::Downloading { done, total } => Some((builtin.name()?, done, total)),
            _ => None,
        }
    }

    /// Starts the built-in model once this window has been quiet for a moment, and stops it
    /// when another source is chosen. A failed start waits for the next question to retry.
    pub fn watch_idle(&mut self, cx: &mut Context<Self>) {
        let opened = Instant::now();
        cx.spawn(async move |view, cx| {
            let mut pause = IDLE_POLL;
            loop {
                cx.background_executor().timer(pause).await;
                let checked = view.update(cx, |app, cx| {
                    let builtin = cx.global::<Builtin>();
                    builtin.configure(
                        &app.config.settings.ai.builtin_model,
                        app.config.settings.ai.reasoning,
                    );
                    let phase = builtin.phase();
                    if app.ai_mode() != AiMode::Builtin {
                        if phase != Phase::Idle {
                            builtin.stop();
                            return IDLE_POLL;
                        }
                        return REST_POLL;
                    }
                    match phase {
                        Phase::Downloading { .. } | Phase::Starting => {
                            // The download indicator moves on, even with motion reduced.
                            cx.notify();
                            IDLE_POLL
                        }
                        Phase::Idle
                            if app.settings.setup.is_none()
                                && !(app.config.first_run && !app.restored) =>
                        {
                            let elapsed = app.ai.last_input.unwrap_or(opened).elapsed();
                            if elapsed >= IDLE {
                                builtin.start();
                                IDLE_POLL
                            } else {
                                IDLE - elapsed
                            }
                        }
                        Phase::Idle | Phase::Ready => IDLE_POLL,
                        Phase::Failed(_) => REST_POLL,
                    }
                });
                match checked {
                    Ok(wait) => pause = wait,
                    Err(_) => return,
                }
            }
        })
        .detach();
    }

    fn ai_error(&self, error: &Error) -> SharedString {
        let openrouter = self.ai_mode() == AiMode::OpenRouter;
        match error {
            Error::Unreachable if openrouter => self.tr(Text::AiOffline),
            Error::Unreachable if self.ai_mode() == AiMode::Builtin => {
                let model = self.builtin_name().unwrap_or_default();
                let error = error.to_string();
                self.format(
                    Text::AiBuiltinFailed,
                    &[("model", &model), ("error", &error)],
                )
                .into()
            }
            Error::Unreachable => self
                .format(
                    Text::AiUnreachable,
                    &[("url", &self.config.settings.ai.local_url)],
                )
                .into(),
            Error::TimedOut => self.tr(Text::AiTimedOut),
            Error::Unauthorized if openrouter => self.tr(Text::AiBadKey),
            Error::Unauthorized => self.tr(Text::AiRefused),
            Error::NoCredit => self.tr(Text::AiNoCredit),
            Error::RateLimited => self.tr(Text::AiRateLimited),
            Error::NoModel => self.tr(Text::AiNoModel),
            Error::Refused(message) => self
                .format(Text::AiServerSaid, &[("message", message)])
                .into(),
            Error::Unreadable => self.tr(Text::AiUnreadable),
            Error::Cancelled => error.to_string().into(),
        }
    }

    /// Formats all Blitz settings with their schema, current values, and every available option
    /// (themes, fonts, languages, sound packs, shells, plugins) so the model has no blindspots.
    fn settings_context(&self) -> String {
        let mut out = blitz_settings::describe();
        out.push_str("\nCurrent values and available options:\n");
        for field in crate::settings::FIELDS {
            let value = self.settings.value(field, &self.config.settings);
            let options = field.options(self);
            if options.is_empty() {
                out.push_str(&format!("- {} = {}\n", field.key(), value));
            } else {
                out.push_str(&format!(
                    "- {} = {} (available: {})\n",
                    field.key(),
                    value,
                    options.join(", ")
                ));
            }
        }
        let fallback_fonts: Vec<&str> = self
            .shells
            .fonts
            .iter()
            .map(|font| font.family.as_str())
            .collect();
        if !fallback_fonts.is_empty() {
            out.push_str(&format!(
                "\nCatalog fonts (for terminal.font_family and terminal.font_fallbacks): {}\n",
                fallback_fonts.join(", ")
            ));
        }
        if !self.shells.shells.is_empty() {
            let shells: Vec<String> = self
                .shells
                .shells
                .iter()
                .map(|shell| format!("{} ({})", shell.name, shell.id))
                .collect();
            out.push_str(&format!("Available shells: {}\n", shells.join(", ")));
        }
        let plugins: Vec<String> = self
            .managed_plugins()
            .into_iter()
            .map(|(_, plugin)| {
                let state = if self.config.prefs.plugin_enabled(&plugin.id) {
                    "on"
                } else {
                    "off"
                };
                format!("{} ({state})", plugin.name)
            })
            .collect();
        if !plugins.is_empty() {
            out.push_str(&format!("Installed plugins: {}\n", plugins.join(", ")));
        }
        out
    }

    /// Current value of a `section.key` setting for displaying proposed diffs.
    pub(crate) fn setting_value(&self, key: &str) -> Option<String> {
        let field = crate::settings::FIELDS
            .iter()
            .copied()
            .find(|field| field.key() == key)?;
        Some(self.settings.value(field, &self.config.settings))
    }

    /// Applies proposed setting changes after the user clicks Apply or presses Enter.
    pub fn apply_ai_settings(&mut self, cx: &mut Context<Self>) {
        let Some(ask) = self.ask() else {
            return;
        };
        let State::Answered(answer, _) = &ask.state else {
            return;
        };
        if answer.settings.is_empty() {
            return;
        }
        let changes = answer.settings.clone();
        let Some(path) = self.config.settings_path.clone() else {
            let message = self.tr(Text::NoConfigDir);
            if let Some(ask) = &mut self.ai.ask {
                ask.set(State::Failed(message));
                cx.notify();
            }
            return;
        };
        let mut failed: Option<String> = None;
        for change in changes {
            match blitz_settings::update(&path, &change.key, Some(&change.value)) {
                Ok(loaded) => {
                    self.config.apply(Ok(loaded));
                }
                Err(err) => {
                    failed = Some(self.format(
                        Text::CouldNotSave,
                        &[("setting", &change.key), ("error", &err.to_string())],
                    ));
                    break;
                }
            }
        }
        self.refresh_language();
        self.fonts.retry();
        self.fetch_fonts(cx);
        if let Some(message) = failed {
            if let Some(ask) = &mut self.ai.ask {
                ask.set(State::Failed(message.into()));
            }
        } else {
            self.ai.dismiss();
        }
        cx.notify();
    }

    /// Puts the answer on the prompt, applies proposed settings, or copies to the clipboard.
    pub fn take_answer(&mut self, cx: &mut Context<Self>) {
        let Some(ask) = self.ask() else {
            return;
        };
        let State::Answered(answer, insertion) = &ask.state else {
            return;
        };
        if answer.command.is_empty() && !answer.settings.is_empty() {
            return self.apply_ai_settings(cx);
        }
        let (id, command, insertion) = (ask.id, answer.command.clone(), insertion.clone());
        if ask._insert.is_some() {
            return;
        }
        let Some(insertion) = insertion else {
            return self.copy_answer(cx);
        };
        // Output may have arrived since, or the shell may have changed the line.
        if self.typed_line(id) != ask.line {
            return self.keep_answer(cx);
        }
        match insertion {
            Insertion::Append(rest) => {
                self.ai.dismiss();
                self.paste_text(&rest);
                cx.notify();
            }
            Insertion::Replace(count) => {
                let Some(session) = self.session() else {
                    return;
                };
                for _ in 0..count {
                    session.key(Key::Backspace, Mods::default());
                }
                let opened = ask.opened;
                let task = cx.spawn(async move |view, cx| {
                    for _ in 0..ERASE_POLLS {
                        cx.background_executor().timer(ERASE_POLL).await;
                        let done = view.update(cx, |app, cx| {
                            if app.ask().is_none_or(|ask| ask.opened != opened) {
                                return true;
                            }
                            let erased = app.typed_line(id).as_deref() == Some("");
                            if erased {
                                app.ai.dismiss();
                                app.paste_text(&command);
                                cx.notify();
                            }
                            erased
                        });
                        if !matches!(done, Ok(false)) {
                            return;
                        }
                    }
                    let _ = view.update(cx, |app, cx| {
                        if app.ask().is_some_and(|ask| ask.opened == opened) {
                            app.keep_answer(cx);
                        }
                    });
                });
                if let Some(ask) = &mut self.ai.ask {
                    ask._insert = Some(task);
                }
            }
        }
    }

    /// Offers the clipboard after all, because the prompt is not what the answer was for.
    fn keep_answer(&mut self, cx: &mut Context<Self>) {
        if let Some(ask) = &mut self.ai.ask {
            if let State::Answered(_, insertion) = &mut ask.state {
                *insertion = None;
            }
            ask._insert = None;
            ask.notice = Some(Text::AiLineChanged);
            cx.notify();
        }
    }

    pub fn copy_answer(&mut self, cx: &mut Context<Self>) {
        if let Some(State::Answered(answer, _)) = self.ask().map(|ask| &ask.state)
            && !answer.command.is_empty()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(answer.command.clone()));
            self.ai.dismiss();
            cx.notify();
        }
    }

    /// The model and where it runs, shown before anything is sent.
    pub fn ai_source(&self) -> String {
        let ai = &self.config.settings.ai;
        let (model, place) = match ai.mode {
            AiMode::OpenRouter => (ai.openrouter_model.clone(), "OpenRouter".into()),
            AiMode::Builtin => (
                self.builtin_name().unwrap_or_default(),
                self.tr(Text::AiBuiltin).to_string(),
            ),
            _ => {
                let endpoint = Endpoint::local(&ai.local_url);
                let place = if endpoint.on_this_computer() {
                    self.tr(Text::AiLocal).to_string()
                } else {
                    endpoint.host().to_owned()
                };
                (Field::AiModel.display(&ai.local_model, self), place)
            }
        };
        format!("{} · {place}", model_name(&model))
    }
    /// Looks up whether a key is stored, once the settings page shows its row.
    pub fn check_ai_key(&mut self, cx: &mut Context<Self>) {
        if self.ai.key != KeyState::Unknown {
            return;
        }
        self.ai.key = KeyState::Checking;
        cx.spawn(async move |view, cx| {
            let saved = cx
                .background_spawn(async move { read_key().is_some() })
                .await;
            let _ = view.update(cx, |app, cx| {
                if app.ai.key == KeyState::Checking {
                    app.ai.key = if saved {
                        KeyState::Saved
                    } else {
                        KeyState::Missing
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Stores the OpenRouter key in the system's credential store, or removes it.
    pub fn save_ai_key(&mut self, key: Option<String>, cx: &mut Context<Self>) {
        self.settings.error = None;
        let before = self.ai.key;
        self.ai.key = KeyState::Checking;
        cx.spawn(async move |view, cx| {
            let saved = key.is_some();
            let result = cx
                .background_spawn(async move { write_key(key.as_deref()) })
                .await;
            let _ = view.update(cx, |app, cx| {
                app.ai.key = match result {
                    Ok(()) if saved => KeyState::Saved,
                    Ok(()) => KeyState::Missing,
                    Err(error) => {
                        let setting = app.tr(Text::AiKeyTitle).to_string();
                        let error = error.to_string();
                        app.settings.error = Some(app.format(
                            Text::CouldNotSave,
                            &[("setting", &setting), ("error", &error)],
                        ));
                        before
                    }
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Opens the AI page of the settings.
    pub fn open_ai_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.ai.dismiss();
        self.execute(crate::Command::OpenSettings, w, cx);
        self.settings.select_group(crate::settings::AI_GROUP);
    }

    fn models_source(&self) -> String {
        let ai = &self.config.settings.ai;
        format!("{:?} {}", ai.mode, ai.local_url)
    }

    /// The models to choose from, once loaded.
    pub fn ai_models(&self) -> Vec<String> {
        let first = match self.ai_mode() {
            AiMode::OpenRouter => "openrouter/auto",
            _ => blitz_ai::FIRST_MODEL,
        };
        let names = self.ai.models.names.iter().filter(|name| *name != first);
        std::iter::once(first.to_owned())
            .chain(names.cloned())
            .collect()
    }

    pub fn loading_models(&self) -> bool {
        self.ai.models.loading.is_some()
    }

    /// Opens the model menu, asking the server for its models first. If it does not answer,
    /// the name can be typed instead.
    pub fn choose_model(&mut self, field: Field, cx: &mut Context<Self>) {
        let source = self.models_source();
        if self.ai.models.source == source && !self.ai.models.names.is_empty() {
            let anchor = self.settings.anchors[field as usize].get();
            self.menu = Some(self.choices(field, anchor));
            return;
        }
        if let Some(cancel) = self.ai.models.cancel.take() {
            cancel.cancel();
        }
        self.ai.models.loading = None;
        let endpoint = match self.ai_mode() {
            AiMode::OpenRouter => Endpoint::openrouter(None),
            _ => Endpoint::local(&self.config.settings.ai.local_url),
        };
        let cancel = Cancel::new();
        self.ai.models.cancel = Some(cancel.clone());
        self.settings.error = None;
        let task = cx.spawn(async move |view, cx| {
            let result = cx
                .background_spawn(async move { endpoint.models_cancellable(&cancel) })
                .await;
            let _ = view.update(cx, |app, cx| {
                app.ai.models.loading = None;
                app.ai.models.cancel = None;
                // The answer may come after the user moved on.
                let waiting = app.strip.active() == Some(crate::SETTINGS)
                    && app.settings.focus == Target::Control(field)
                    && app.menu.is_none();
                match result {
                    Ok(mut names) if !names.is_empty() => {
                        names.sort_unstable();
                        app.ai.models.names = names;
                        app.ai.models.source = source;
                        if waiting {
                            let anchor = app.settings.anchors[field as usize].get();
                            app.menu = Some(app.choices(field, anchor));
                        }
                    }
                    Err(Error::Cancelled) => {}
                    result => {
                        let error = result.err().unwrap_or(Error::NoModel);
                        app.settings.error = Some(app.ai_error(&error).to_string());
                        if waiting {
                            app.edit_setting(field);
                        }
                    }
                }
                cx.notify();
            });
        });
        self.ai.models.loading = Some(task);
    }
}

/// A new shell waits at an empty prompt.
pub(crate) fn fresh_line() -> Line {
    Line::Fresh(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_change_as_little_of_the_typed_line_as_possible() {
        let answer = |command: &str| Answer {
            command: command.into(),
            explanation: String::new(),
            settings: Vec::new(),
        };
        let append = |text: &str| Some(Insertion::Append(text.into()));
        let full = answer("yt-dlp URL --download-archive a.txt");
        assert_eq!(
            insertion(Some("yt-dlp URL "), &full),
            append("--download-archive a.txt")
        );
        assert_eq!(insertion(Some(""), &answer("ls")), append("ls"));
        assert_eq!(insertion(Some("  "), &answer("ls")), append("ls"));
        assert_eq!(
            insertion(Some("gti e\u{301}"), &answer("git e")),
            Some(Insertion::Replace(5))
        );
        // Without knowing the line, or with several lines, only the clipboard is safe.
        assert_eq!(insertion(None, &full), None);
        assert_eq!(insertion(Some(""), &answer("cd /\nls")), None);
        assert_eq!(insertion(Some(""), &answer("")), None);
    }

    #[test]
    fn dismissing_a_question_cancels_its_request() {
        let cancel = Cancel::new();
        let now = Instant::now();
        let mut ai = Ai {
            ask: Some(Ask {
                id: TabId(1),
                query: TextEdit::new("ask".into()),
                state: State::Idle,
                anchor: gpui::Bounds::default(),
                output: None,
                line: None,
                opened: now,
                changed: now,
                notice: None,
                asked: String::new(),
                _insert: None,
                cancel: Some(cancel.clone()),
            }),
            ..Ai::default()
        };
        assert!(ai.dismiss());
        assert!(cancel.is_cancelled());
        assert!(ai.closing.as_ref().is_some_and(|ask| ask.cancel.is_none()));
    }

    #[test]
    fn model_names_leave_out_the_organization() {
        assert_eq!(
            model_name("deepseek/deepseek-chat:free"),
            "deepseek-chat:free"
        );
        assert_eq!(model_name("hf.co/org/model-GGUF:Q4"), "model-GGUF:Q4");
        assert_eq!(model_name("qwen3:8b"), "qwen3:8b");
    }
}
