//! A model server on this computer that Blitz starts, owns and stops.
//!
//! The server listens on the loopback interface only, at a free port, and accepts requests
//! that carry a key made for this run. The key goes through the environment, which other
//! users cannot read, rather than the command line, which they can. Its log stays in memory
//! and is shown only when the server fails to start.

use crate::Endpoint;
use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader},
    net::{Ipv4Addr, TcpListener},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Log lines kept to explain a failed start.
const LOG_LINES: usize = 12;

/// How often a starting server is asked whether it is ready.
const POLL: Duration = Duration::from_millis(250);

/// What to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerConfig {
    /// The server program, beside the libraries it loads.
    pub program: PathBuf,
    /// The model file.
    pub model: PathBuf,
    /// Context length in tokens.
    pub context: u32,
    /// Arguments that tune the model.
    pub args: Vec<String>,
}

/// Why a server did not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// The program could not be run.
    #[error("the server could not run: {0}")]
    Spawn(io::Error),
    /// It stopped before it was ready, with the end of its log.
    #[error("the server stopped: {0}")]
    Exited(String),
    /// It was not ready in time.
    #[error("the server took too long to load the model")]
    TimedOut,
    /// It was stopped before it became ready.
    #[error("the server was stopped before it was ready")]
    Cancelled,
}

/// A running server. Dropping it stops the process.
pub struct Server {
    child: Child,
    endpoint: Endpoint,
    // Ends the server with Blitz even when Blitz cannot stop it itself.
    #[cfg(windows)]
    _job: Option<crate::job::Job>,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("pid", &self.child.id())
            .field("endpoint", &self.endpoint)
            .finish()
    }
}

/// A port nothing listens on right now.
fn free_port() -> io::Result<u16> {
    Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()?
        .port())
}

/// A key nobody else can guess.
fn new_key() -> io::Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes).map_err(|err| io::Error::other(err.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

impl Server {
    /// Starts the server and waits until the model is loaded. Blocks.
    pub fn start(config: &ServerConfig, timeout: Duration) -> Result<Self, StartError> {
        Self::start_cancellable(config, timeout, &crate::Cancel::new())
    }

    /// Like [`Self::start`], stopping the process and returning [`StartError::Cancelled`] when
    /// `cancel` is cancelled before the model is ready. Blocks.
    pub fn start_cancellable(
        config: &ServerConfig,
        timeout: Duration,
        cancel: &crate::Cancel,
    ) -> Result<Self, StartError> {
        if cancel.is_cancelled() {
            return Err(StartError::Cancelled);
        }
        let port = free_port().map_err(StartError::Spawn)?;
        let key = new_key().map_err(StartError::Spawn)?;
        let dir = config
            .program
            .parent()
            .map(PathBuf::from)
            .unwrap_or_default();
        let mut command = Command::new(&config.program);
        command
            .arg("--model")
            .arg(&config.model)
            .args(["--host", "127.0.0.1", "--port", &port.to_string()])
            .args(["--ctx-size", &config.context.to_string()])
            // No chat page, no other downloads, no slot inspection.
            .args(["--no-webui", "--offline", "--no-slots"])
            .args(&config.args)
            .env("LLAMA_API_KEY", &key)
            .current_dir(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        library_path(&mut command, &dir);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            // The terminal stays responsive while the model thinks.
            const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
            command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        }
        if cancel.is_cancelled() {
            return Err(StartError::Cancelled);
        }
        let mut child = command.spawn().map_err(StartError::Spawn)?;
        let log = Arc::new(Mutex::new(VecDeque::new()));
        if let Some(stderr) = child.stderr.take() {
            let log = Arc::clone(&log);
            // Reads until the server exits, so it never blocks on a full pipe.
            std::thread::spawn(move || {
                for line in BufReader::new(stderr).lines() {
                    let Ok(line) = line else { break };
                    if let Ok(mut log) = log.lock() {
                        if log.len() == LOG_LINES {
                            log.pop_front();
                        }
                        log.push_back(line);
                    }
                }
            });
        }
        let mut server = Self {
            #[cfg(windows)]
            _job: crate::job::Job::adopt(&child).ok(),
            child,
            endpoint: Endpoint::loopback(port, key),
        };
        let deadline = Instant::now() + timeout;
        loop {
            if cancel.is_cancelled() {
                return Err(StartError::Cancelled);
            }
            if let Ok(Some(_)) = server.child.try_wait() {
                // Give the reader a moment to collect the last words.
                std::thread::sleep(POLL);
                let log = log.lock().map(|log| tail(&log)).unwrap_or_default();
                return Err(StartError::Exited(log));
            }
            if cancel.is_cancelled() {
                return Err(StartError::Cancelled);
            }
            if server.endpoint.models_cancellable(cancel).is_ok() {
                if cancel.is_cancelled() {
                    return Err(StartError::Cancelled);
                }
                return Ok(server);
            }
            if cancel.is_cancelled() {
                return Err(StartError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(StartError::TimedOut);
            }
            std::thread::sleep(POLL);
        }
    }

    /// Where to send questions.
    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// Whether the process has ended, for example after a crash.
    pub fn exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The last meaningful log lines in one line, for an error message.
fn tail(log: &VecDeque<String>) -> String {
    let lines: Vec<_> = log
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect();
    let text = lines[lines.len().saturating_sub(3)..].join(" ");
    let text = if text.is_empty() {
        "no reason given".to_owned()
    } else {
        text
    };
    crate::answer::plain(&text, 300)
}

/// Lets the program find the libraries beside it, whatever its own search path says.
fn library_path(command: &mut Command, dir: &std::path::Path) {
    let name = if cfg!(target_os = "macos") {
        "DYLD_LIBRARY_PATH"
    } else if cfg!(unix) {
        "LD_LIBRARY_PATH"
    } else {
        return;
    };
    let mut paths = vec![dir.to_path_buf()];
    if let Some(old) = std::env::var_os(name) {
        paths.extend(std::env::split_paths(&old));
    }
    if let Ok(joined) = std::env::join_paths(paths) {
        command.env(name, joined);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_start_reports_the_end_of_the_log() {
        let log: VecDeque<String> = ["loading", "", "error: unknown model architecture", "exit"]
            .map(String::from)
            .into();
        assert_eq!(tail(&log), "loading error: unknown model architecture exit");
        assert_eq!(tail(&VecDeque::new()), "no reason given");
    }

    #[test]
    fn a_missing_program_cannot_start() {
        let config = ServerConfig {
            program: std::env::temp_dir().join("blitz-no-such-server"),
            model: PathBuf::from("model.gguf"),
            context: 4096,
            args: Vec::new(),
        };
        assert!(matches!(
            Server::start(&config, Duration::from_secs(1)),
            Err(StartError::Spawn(_))
        ));
    }

    #[test]
    fn a_cancelled_start_does_not_spawn() {
        let cancel = crate::Cancel::new();
        cancel.cancel();
        let config = ServerConfig {
            program: std::env::temp_dir().join("blitz-no-such-server"),
            model: PathBuf::from("model.gguf"),
            context: 4096,
            args: Vec::new(),
        };
        assert!(matches!(
            Server::start_cancellable(&config, Duration::from_secs(1), &cancel),
            Err(StartError::Cancelled)
        ));
    }

    /// Starts a real server: set `BLITZ_TEST_SERVER` to a `llama-server` and
    /// `BLITZ_TEST_MODEL` to a small chat model, then run with `--ignored`.
    #[test]
    #[ignore = "needs a llama-server and a model"]
    fn a_real_server_answers_only_with_its_key() {
        let (Some(program), Some(model)) = (
            std::env::var_os("BLITZ_TEST_SERVER"),
            std::env::var_os("BLITZ_TEST_MODEL"),
        ) else {
            return;
        };
        let config = ServerConfig {
            program: program.into(),
            model: model.into(),
            context: 2048,
            args: vec!["--jinja".into()],
        };
        let mut server = Server::start(&config, Duration::from_secs(120)).expect("a server");
        assert!(!server.exited());
        let answer = server.endpoint().ask(
            crate::FIRST_MODEL,
            &crate::Question {
                text: "list files".into(),
                os: "linux".into(),
                shell: "bash".into(),
                ..crate::Question::default()
            },
        );
        // A tiny model may not manage the JSON, but it must be heard.
        assert!(!matches!(
            answer,
            Err(crate::Error::Unauthorized | crate::Error::Unreachable)
        ));
        let base = server.endpoint().base.clone();
        let stranger = Endpoint::local(&base);
        assert!(matches!(stranger.models(), Err(crate::Error::Unauthorized)));
        drop(server);
        assert!(matches!(
            Endpoint::local(&base).models(),
            Err(crate::Error::Unreachable)
        ));
    }

    #[test]
    fn keys_are_long_and_differ() {
        let (a, b) = (new_key().expect("a key"), new_key().expect("a key"));
        assert_eq!(a.len(), 48);
        assert_ne!(a, b);
        assert_ne!(free_port().expect("a port"), 0);
    }
}
