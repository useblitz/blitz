//! The built-in model for Ask AI: downloaded, verified and started in the background, once
//! for every window, and stopped with Blitz.
//!
//! The first runnable model a plugin contributes is used. Its runtime and file come through
//! the plugin download store, pinned like every other download. Nothing starts until the user
//! chooses the built-in source; then preparation begins once a window has been idle for a
//! moment, or at once when a question is asked.

use blitz_ai::{
    Cancel as AiCancel, Endpoint,
    local::{Server, ServerConfig, StartError},
};
use blitz_plugins::{Catalog, Model, ModelRuntime};
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

/// How long a model may take to load once its files are in place.
const LOAD_TIMEOUT: Duration = Duration::from_secs(300);

/// Where the built-in model is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Nothing has started.
    Idle,
    /// The runtime and model are on their way, in bytes of the model.
    Downloading { done: u64, total: u64 },
    /// The model is loading into memory.
    Starting,
    /// It answers questions.
    Ready,
    /// It could not be prepared or stopped working. Asking again retries.
    Failed(String),
}

#[derive(Clone)]
struct Stop {
    download: blitz_fetch::Cancel,
    loading: AiCancel,
}

impl Stop {
    fn new() -> Self {
        Self {
            download: blitz_fetch::Cancel::new(),
            loading: AiCancel::new(),
        }
    }

    fn cancel(&self) {
        self.download.cancel();
        self.loading.cancel();
    }

    fn is_cancelled(&self) -> bool {
        self.download.is_cancelled() || self.loading.is_cancelled()
    }
}

#[derive(Default)]
struct State {
    phase: Option<Phase>,
    server: Option<Server>,
    stop: Option<Stop>,
    /// Bumped on every start and stop, so a stale preparation discards its result.
    generation: u64,
}

/// The process-wide model service. Cloning shares it.
#[derive(Clone)]
pub(crate) struct Builtin {
    model: Option<Arc<(Model, ModelRuntime)>>,
    state: Arc<Mutex<State>>,
}

impl gpui::Global for Builtin {}

impl Builtin {
    pub fn new(catalog: &Catalog) -> Self {
        let model = catalog
            .runnable_models()
            .next()
            .map(|(model, runtime)| Arc::new((model.clone(), runtime.clone())));
        Self {
            model,
            state: Arc::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while holding the lock leaves plain data behind, still safe to use.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The model's name, if this computer can run one.
    pub fn name(&self) -> Option<&str> {
        self.model.as_ref().map(|model| model.0.spec.name.as_str())
    }

    /// Where things stand. A server that died since it was ready counts as failed.
    pub fn phase(&self) -> Phase {
        let mut state = self.lock();
        if state.server.as_mut().is_some_and(Server::exited) {
            state.server = None;
            state.phase = Some(Phase::Failed("the model stopped".into()));
        }
        state.phase.clone().unwrap_or(Phase::Idle)
    }

    /// Where to ask, once ready.
    pub fn endpoint(&self) -> Option<Endpoint> {
        (self.phase() == Phase::Ready)
            .then(|| self.lock().server.as_ref().map(|s| s.endpoint().clone()))
            .flatten()
    }

    /// Prepares and starts the model unless that is underway or done. Retries after a failure.
    pub fn start(&self) {
        let Some(model) = self.model.clone() else {
            return;
        };
        if matches!(
            self.phase(),
            Phase::Downloading { .. } | Phase::Starting | Phase::Ready
        ) {
            return;
        }
        let stop = Stop::new();
        let generation = {
            let mut state = self.lock();
            state.generation += 1;
            state.stop = Some(stop.clone());
            state.phase = Some(Phase::Downloading {
                done: 0,
                total: model.0.spec.size,
            });
            state.generation
        };
        let this = self.clone();
        let spawned = std::thread::Builder::new()
            .name("blitz-model".into())
            .spawn(move || {
                let result = this.prepare(&model, generation, &stop);
                let mut state = this.lock();
                if state.generation != generation {
                    return;
                }
                state.stop = None;
                match result {
                    Ok(server) => {
                        state.server = Some(server);
                        state.phase = Some(Phase::Ready);
                    }
                    Err(error) => state.phase = Some(Phase::Failed(error)),
                }
            });
        if let Err(error) = spawned {
            let mut state = self.lock();
            state.stop = None;
            state.phase = Some(Phase::Failed(error.to_string()));
        }
    }

    /// Stops the model, frees its memory and cancels any download or model load in progress.
    pub fn stop(&self) {
        let (server, stop) = {
            let mut state = self.lock();
            state.generation += 1;
            state.phase = None;
            (state.server.take(), state.stop.take())
        };
        if let Some(stop) = stop {
            stop.cancel();
        }
        drop(server);
    }

    /// Updates the phase, unless a newer start or a stop replaced this one.
    fn set(&self, generation: u64, phase: Phase) -> bool {
        let mut state = self.lock();
        let current = state.generation == generation;
        if current {
            state.phase = Some(phase);
        }
        current
    }

    /// Blocks: installs the runtime, downloads the model and starts the server.
    fn prepare(
        &self,
        model: &(Model, ModelRuntime),
        generation: u64,
        stop: &Stop,
    ) -> Result<Server, String> {
        let (model, runtime) = model;
        if stop.is_cancelled() {
            return Err("stopped".into());
        }
        runtime
            .prepare_cancellable(&stop.download)
            .map_err(|error| error.to_string())?;
        if stop.is_cancelled() {
            return Err("stopped".into());
        }
        let store = blitz_fetch::Store::locate().ok_or("there is no data folder")?;
        let spec = &model.spec;
        let file = blitz_fetch::LargeFile {
            url: &spec.file,
            sha256: &spec.sha256,
            size: spec.size,
        };
        let shown = std::cell::Cell::new(0);
        let path = store
            .fetch_large_cancellable(
                &model.plugin,
                spec.file_name(),
                &file,
                &|done, total| {
                    // Coarse steps keep the lock quiet during a fast download.
                    if done == total || done >= shown.get() + (8 << 20) {
                        shown.set(done);
                        self.set(generation, Phase::Downloading { done, total });
                    }
                },
                &stop.download,
            )
            .map_err(|error| error.to_string())?;
        if stop.is_cancelled() || !self.set(generation, Phase::Starting) {
            return Err("stopped".into());
        }
        let config = ServerConfig {
            program: runtime.program().to_path_buf(),
            model: path,
            context: spec.context,
            args: spec.args.clone(),
        };
        match Server::start_cancellable(&config, LOAD_TIMEOUT, &stop.loading) {
            Ok(server) => Ok(server),
            Err(StartError::Cancelled) => Err("stopped".into()),
            Err(error) => Err(error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_discards_a_preparation_that_finishes_later() {
        let builtin = Builtin::new(&Catalog::default());
        assert_eq!(builtin.name(), None);
        // Without a model, nothing starts.
        builtin.start();
        assert_eq!(builtin.phase(), Phase::Idle);
        let generation = {
            let mut state = builtin.lock();
            state.generation += 1;
            state.generation
        };
        assert!(builtin.set(generation, Phase::Starting));
        builtin.stop();
        assert!(!builtin.set(generation, Phase::Ready));
        assert_eq!(builtin.phase(), Phase::Idle);
        assert!(builtin.endpoint().is_none());
    }

    #[test]
    fn stopping_cancels_download_and_model_loading() {
        let builtin = Builtin::new(&Catalog::default());
        let stop = Stop::new();
        let download = stop.download.clone();
        let loading = stop.loading.clone();
        builtin.lock().stop = Some(stop);
        builtin.stop();
        assert!(download.is_cancelled());
        assert!(loading.is_cancelled());
        assert_eq!(builtin.phase(), Phase::Idle);
        assert!(builtin.lock().stop.is_none());
    }
}
