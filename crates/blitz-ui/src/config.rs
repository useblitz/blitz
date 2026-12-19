//! Settings and preferences as the window sees them, kept in sync with the files.
//!
//! The settings file is polled for changes twice a second off the UI thread. Polling needs no
//! extra dependency and survives editors that save by replacing the file, which defeats naive
//! file watches.

use std::{path::PathBuf, time::Duration};

use blitz_settings::{LoadError, Loaded, Prefs, Settings, Stamp};
use gpui::{AppContext, Context, Window};

use crate::{
    Blitz,
    i18n::{Notice, NoticeKind},
};

const POLL: Duration = Duration::from_millis(500);

/// Why the settings file as a whole was rejected.
#[derive(Clone, Debug)]
pub(crate) enum ConfigError {
    /// The file could not be read.
    Io(String),
    /// The file is not valid TOML.
    Syntax {
        line: usize,
        column: usize,
        message: String,
    },
}

impl From<LoadError> for ConfigError {
    fn from(err: LoadError) -> Self {
        match err {
            LoadError::Io(err) => Self::Io(err.to_string()),
            LoadError::Syntax(err) => Self::Syntax {
                line: err.line,
                column: err.column,
                message: err.message,
            },
        }
    }
}

/// The shell a new profile starts with, from the bundled Nushell plugin.
const DEFAULT_SHELL: &str = "blitz.nushell/nu";

/// The effective settings, what could not be applied, and where the files live.
#[derive(Clone)]
pub(crate) struct Config {
    pub first_run: bool,
    pub settings: Settings,
    /// Values that fell back to defaults or were ignored.
    pub problems: Vec<blitz_settings::Problem>,
    /// Why the file as a whole is not applied, such as a syntax error. The last valid settings
    /// stay in force meanwhile.
    pub error: Option<ConfigError>,
    pub settings_path: Option<PathBuf>,
    prefs_path: Option<PathBuf>,
    pub prefs: Prefs,
}

impl Config {
    /// Reads both files, writing the commented settings template on first launch. Called once
    /// before the window opens; the files are small.
    pub fn load() -> Self {
        let dir = blitz_settings::config_dir();
        let settings_path = dir.as_ref().map(|dir| dir.join("settings.toml"));
        let prefs_path = dir.as_ref().map(|dir| dir.join("prefs.json"));
        let fresh = settings_path
            .iter()
            .chain(&prefs_path)
            .all(|path| matches!(path.try_exists(), Ok(false)))
            && settings_path.is_some();
        // settings.toml is created before the first window. Remember interrupted setup.
        let first_run = dir.as_ref().is_some_and(|dir| {
            let marker = dir.join("onboarding.pending");
            if fresh
                && let Err(err) =
                    std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&marker, []))
            {
                eprintln!("blitz: could not mark onboarding pending: {err}");
            }
            fresh || marker.exists()
        });
        let mut config = Self {
            first_run,
            settings: Settings::default(),
            problems: Vec::new(),
            error: None,
            prefs: prefs_path.as_deref().map(Prefs::load).unwrap_or_default(),
            settings_path,
            prefs_path,
        };
        // A new profile starts with Nushell; onboarding offers the others. Saved now, so an
        // interrupted onboarding comes back with the same choice.
        if fresh {
            config.prefs.shell = Some(DEFAULT_SHELL.to_owned());
            if let Some(path) = &config.prefs_path
                && let Err(err) = config.prefs.save(path)
            {
                eprintln!("blitz: could not save {}: {err}", path.display());
            }
        }
        if let Some(path) = &config.settings_path {
            if let Err(err) = blitz_settings::create(path) {
                eprintln!("blitz: could not create {}: {err}", path.display());
            }
            let result = blitz_settings::load(path);
            // A file broken before this start leaves nothing in force yet: use the last copy
            // that parsed, if there is one, rather than every default.
            if result.is_err()
                && let Some(settings) = blitz_settings::last_valid(path)
            {
                config.settings = settings;
            }
            config.apply(result);
        }
        config
    }

    pub(crate) fn apply(&mut self, result: Result<Loaded, LoadError>) {
        match result {
            Ok(loaded) => {
                self.settings = loaded.settings;
                self.problems = loaded.problems;
                self.error = None;
            }
            Err(err) => self.error = Some(err.into()),
        }
    }

    /// Stores preferences off the UI thread. A failed write only loses the choice for the next
    /// launch.
    pub fn save_prefs(&self, cx: &mut Context<Blitz>) {
        let (Some(path), prefs) = (self.prefs_path.clone(), self.prefs.clone()) else {
            return;
        };
        cx.background_spawn(async move {
            if let Err(err) = prefs.save(&path) {
                eprintln!("blitz: could not save {}: {err}", path.display());
            }
        })
        .detach();
    }
}

impl Blitz {
    /// Everything the settings warning lists: file, theme, language and font problems.
    pub(crate) fn problems(&self) -> Vec<Notice> {
        let settings = &self.config.settings;
        let mut problems: Vec<Notice> = self
            .config
            .problems
            .iter()
            .cloned()
            .map(|problem| Notice {
                key: problem.key,
                line: problem.line,
                kind: NoticeKind::Settings(problem.kind),
            })
            .collect();
        if self.shells.theme(&settings.ui.theme).is_none() {
            problems.push(Notice {
                key: "ui.theme".into(),
                line: None,
                kind: NoticeKind::UnknownTheme {
                    theme: settings.ui.theme.clone(),
                    fallback: blitz_settings::DEFAULT_THEME.into(),
                },
            });
        }
        let language = settings.ui.language.trim();
        if !language.is_empty()
            && !language.eq_ignore_ascii_case(blitz_settings::DEFAULT_LANGUAGE)
            && self.shells.locale(language).is_none()
        {
            problems.push(Notice {
                key: "ui.language".into(),
                line: None,
                kind: NoticeKind::UnknownLanguage {
                    language: settings.ui.language.clone(),
                    fallback: blitz_settings::DEFAULT_LANGUAGE.into(),
                },
            });
        }
        problems.extend(self.fonts.problems(settings));
        problems
    }

    /// Reloads settings whenever the file changes, until the window closes.
    pub(crate) fn watch_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.config.settings_path.clone() else {
            return;
        };
        cx.spawn_in(w, async move |view, cx| {
            let mut last: Option<Stamp> = blitz_settings::stamp(&path);
            loop {
                cx.background_executor().timer(POLL).await;
                let file = path.clone();
                let stamp = cx
                    .background_spawn(async move { blitz_settings::stamp(&file) })
                    .await;
                if stamp == last {
                    continue;
                }
                let Ok(revision) = view.read_with(cx, |app, _| app.settings.revision) else {
                    break;
                };
                let file = path.clone();
                let result = cx
                    .background_spawn(async move { blitz_settings::load(&file) })
                    .await;
                let applied = view.update_in(cx, |app, _, cx| {
                    // A form save can finish during the read. Retry next poll instead of
                    // replacing a newer value with an older snapshot.
                    if app.settings.revision != revision || app.settings.writing() {
                        return;
                    }
                    last = stamp;
                    app.config.apply(result);
                    if !app.config.settings.terminal.history
                        && app.menu.as_ref().is_some_and(|menu| menu.history())
                    {
                        app.menu = None;
                    }
                    app.refresh_language();
                    // Saving the file is how a failed font download is retried.
                    app.fonts.retry();
                    app.fetch_fonts(cx);
                    cx.notify();
                });
                if applied.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}
