//! Where the session server listens and how a client proves it belongs to the same user.
//!
//! The endpoint is a directory private to the user. The server writes a fresh random token
//! there each time it starts, and every connection must present it. On Windows the server
//! listens on a named pipe that refuses remote clients and whose name is derived from the
//! directory. Elsewhere it listens on a Unix socket inside the directory, which is created
//! with mode 0700.

use std::{
    fs, io,
    path::{Path, PathBuf},
};
use tokio::io::{AsyncRead, AsyncWrite};

/// A connected byte stream, in either direction.
pub type Stream = Box<dyn Duplex>;

/// The traits a [`Stream`] needs, so pipes and sockets look alike.
pub trait Duplex: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Duplex for T {}

/// A session server's address and secret, rooted in one directory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Endpoint {
    dir: PathBuf,
    /// An unguessable value mixed into the Windows pipe name, shared with an elevated server.
    #[cfg(windows)]
    nonce: Option<String>,
}

impl Endpoint {
    /// An endpoint in `dir`, for tests and for a server told where to listen.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            #[cfg(windows)]
            nonce: None,
        }
    }

    /// Makes this endpoint's Windows pipe name depend on `nonce`, so it cannot be squatted
    /// before the server starts. The elevated server receives the same value on its command
    /// line. Other platforms ignore it.
    pub fn with_pipe_nonce(self, nonce: &str) -> Self {
        #[cfg(windows)]
        {
            Self {
                nonce: Some(nonce.to_owned()),
                ..self
            }
        }
        #[cfg(not(windows))]
        {
            let _ = nonce;
            self
        }
    }

    /// The user's endpoint: `BLITZ_SERVER_DIR` if set, otherwise a per-user directory (the
    /// local data folder on Windows, the runtime or temporary folder elsewhere).
    pub fn locate() -> io::Result<Self> {
        if let Some(dir) = std::env::var_os("BLITZ_SERVER_DIR").filter(|d| !d.is_empty()) {
            return Ok(Self::new(dir));
        }
        default_dir().map(Self::new)
    }

    /// The directory holding the token, and on Unix the socket.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The endpoint of the elevated session server, beside this one under a distinct name,
    /// so its pipe or socket is distinct too. Fails when the directory has no name.
    pub fn elevated(&self) -> io::Result<Self> {
        let name = self.dir.file_name().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "the endpoint has no folder name",
            )
        })?;
        let mut elevated = name.to_os_string();
        elevated.push("-elevated");
        Ok(Self::new(self.dir.with_file_name(elevated)))
    }

    fn token_path(&self) -> PathBuf {
        self.dir.join("token")
    }

    /// The pipe's name, unique to the endpoint directory.
    #[cfg(windows)]
    fn address(&self) -> String {
        let base = self.dir.to_string_lossy().to_lowercase();
        let key = match &self.nonce {
            Some(nonce) => format!("{base}\n{nonce}"),
            None => base,
        };
        format!(r"\\.\pipe\blitz-server-{:016x}", fnv1a(key.as_bytes()))
    }

    #[cfg(unix)]
    fn address(&self) -> PathBuf {
        self.dir.join("server.sock")
    }

    /// Creates the directory, private to the user, and refuses one that others can enter.
    fn prepare(&self) -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.dir)?;
            let mode = fs::metadata(&self.dir)?.permissions().mode();
            if mode & 0o077 != 0 {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    format!("{} is open to other users", self.dir.display()),
                ));
            }
            Ok(())
        }
        #[cfg(not(unix))]
        fs::create_dir_all(&self.dir)
    }

    /// Writes a fresh token for this server run and returns it.
    fn issue_token(&self) -> io::Result<String> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes).map_err(|err| io::Error::other(err.to_string()))?;
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let partial = self.dir.join("token.partial");
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        io::Write::write_all(&mut options.open(&partial)?, token.as_bytes())?;
        fs::rename(&partial, self.token_path())?;
        Ok(token)
    }

    /// The token of the server now running, as the client presents it.
    pub(crate) fn read_token(&self) -> io::Result<String> {
        Ok(fs::read_to_string(self.token_path())?.trim().to_owned())
    }

    /// Starts listening and issues the token. Fails with [`io::ErrorKind::AddrInUse`] when
    /// another server already serves this endpoint.
    pub fn bind(&self) -> io::Result<Listener> {
        self.bind_with(false)
    }

    /// Starts listening for a server of elevated shells. On Windows its pipe accepts the
    /// user's non-elevated processes, which the default descriptor would refuse; elsewhere
    /// it is the same as [`Endpoint::bind`].
    pub fn bind_elevated(&self) -> io::Result<Listener> {
        self.bind_with(true)
    }

    fn bind_with(&self, elevated: bool) -> io::Result<Listener> {
        self.prepare()?;
        let mut listener = Listener::bind(self, elevated)?;
        listener.gate = Gate(self.issue_token()?.into());
        Ok(listener)
    }

    /// Connects to a running server. [`io::ErrorKind::NotFound`] or
    /// [`io::ErrorKind::ConnectionRefused`] mean none is running.
    pub async fn connect(&self) -> io::Result<Stream> {
        #[cfg(windows)]
        {
            use tokio::net::windows::named_pipe::ClientOptions;
            const ERROR_PIPE_BUSY: i32 = 231;
            let name = self.address();
            for _ in 0..100 {
                match ClientOptions::new().open(&name) {
                    Ok(pipe) => return Ok(Box::new(pipe)),
                    Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                    Err(err) => return Err(err),
                }
            }
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "the session server is busy",
            ))
        }
        #[cfg(unix)]
        {
            let stream = tokio::net::UnixStream::connect(self.address()).await?;
            Ok(Box::new(stream))
        }
    }
}

/// Checks the token a client presents against the one this server run issued.
#[derive(Clone)]
pub struct Gate(std::sync::Arc<str>);

impl Gate {
    /// Whether a client presented this run's token. The comparison takes the same time
    /// wherever the first difference is.
    pub fn admits(&self, token: &str) -> bool {
        let (a, b) = (self.0.as_bytes(), token.as_bytes());
        a.len() == b.len() && a.iter().zip(b).fold(0, |acc, (x, y)| acc | (x ^ y)) == 0
    }
}

/// A bound server endpoint that accepts connections.
pub struct Listener {
    gate: Gate,
    #[cfg(windows)]
    name: String,
    /// Whether every pipe instance carries the descriptor that admits the user's other
    /// processes.
    #[cfg(windows)]
    elevated: bool,
    #[cfg(windows)]
    next: tokio::net::windows::named_pipe::NamedPipeServer,
    #[cfg(unix)]
    socket: tokio::net::UnixListener,
    #[cfg(unix)]
    path: PathBuf,
}

impl Listener {
    #[cfg(windows)]
    fn bind(endpoint: &Endpoint, elevated: bool) -> io::Result<Self> {
        const ERROR_ACCESS_DENIED: i32 = 5;
        let name = endpoint.address();
        let next = crate::win::create_pipe(&name, true, elevated).map_err(|err| {
            if err.raw_os_error() == Some(ERROR_ACCESS_DENIED) {
                io::Error::new(io::ErrorKind::AddrInUse, "a session server is running")
            } else {
                err
            }
        })?;
        Ok(Self {
            gate: Gate(std::sync::Arc::from("")),
            name,
            elevated,
            next,
        })
    }

    #[cfg(unix)]
    fn bind(endpoint: &Endpoint, _elevated: bool) -> io::Result<Self> {
        let path = endpoint.address();
        if path.exists() {
            if std::os::unix::net::UnixStream::connect(&path).is_ok() {
                return Err(io::Error::new(
                    io::ErrorKind::AddrInUse,
                    "a session server is running",
                ));
            }
            fs::remove_file(&path)?;
        }
        let socket = tokio::net::UnixListener::bind(&path)?;
        Ok(Self {
            gate: Gate(std::sync::Arc::from("")),
            socket,
            path,
        })
    }

    /// The check for this run's token, to hand to connection tasks.
    pub fn gate(&self) -> Gate {
        self.gate.clone()
    }

    /// Waits for the next client, and reports the process on the far end of its pipe where
    /// the platform can tell.
    pub async fn accept(&mut self) -> io::Result<(Stream, Option<u32>)> {
        #[cfg(windows)]
        {
            self.next.connect().await?;
            let fresh = crate::win::create_pipe(&self.name, false, self.elevated)?;
            let client = std::mem::replace(&mut self.next, fresh);
            let pid = crate::win::client_process_id(&client);
            Ok((Box::new(client), pid))
        }
        #[cfg(unix)]
        {
            let (stream, _) = self.socket.accept().await?;
            Ok((Box::new(stream), None))
        }
    }
}

#[cfg(unix)]
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(windows)]
fn default_dir() -> io::Result<PathBuf> {
    dirs::data_local_dir()
        .map(|dir| dir.join("Blitz").join("server"))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no local data folder"))
}

#[cfg(unix)]
fn default_dir() -> io::Result<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    if let Some(dir) = dirs::runtime_dir() {
        return Ok(dir.join("blitz"));
    }
    // The temporary folder may be shared, so the directory name carries the user's ID.
    let home = dirs::home_dir()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no home folder"))?;
    let uid = fs::metadata(home)?.uid();
    Ok(std::env::temp_dir().join(format!("blitz-server-{uid}")))
}

/// A stable 64-bit FNV-1a hash, so every build derives the same pipe name.
#[cfg(any(windows, test))]
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, b| {
        (hash ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_hash_is_fixed_across_builds() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn the_elevated_endpoint_sits_beside_the_normal_one() -> io::Result<()> {
        let endpoint = Endpoint::new(std::env::temp_dir().join("blitz-server"));
        let elevated = endpoint.elevated()?;
        assert_eq!(
            elevated.dir().file_name(),
            Some(std::ffi::OsStr::new("blitz-server-elevated"))
        );
        #[cfg(windows)]
        {
            assert_ne!(elevated.address(), endpoint.address());
            assert_ne!(
                elevated.clone().with_pipe_nonce("one").address(),
                elevated.clone().with_pipe_nonce("two").address()
            );
        }
        assert!(
            Endpoint::new(std::env::temp_dir().join(".."))
                .elevated()
                .is_err()
        );
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn a_connected_pipe_names_the_process_on_the_far_end() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("blitz-ipc-peer-{}", std::process::id()));
        let endpoint = Endpoint::new(&dir);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let _guard = runtime.enter();
        let mut listener = endpoint.bind_elevated()?;
        let name = endpoint.address();
        runtime.block_on(async {
            let accepting = tokio::spawn(async move { listener.accept().await });
            let client = tokio::net::windows::named_pipe::ClientOptions::new().open(&name)?;
            let (stream, pid) = accepting.await.expect("accept task")?;
            assert_eq!(pid, Some(std::process::id()));
            drop(stream);
            drop(client);
            Ok::<_, io::Error>(())
        })?;
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn only_the_issued_token_is_admitted() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("blitz-ipc-token-{}", std::process::id()));
        let endpoint = Endpoint::new(&dir);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let _guard = runtime.enter();
        let listener = endpoint.bind()?;
        let token = endpoint.read_token()?;
        assert_eq!(token.len(), 64);
        let gate = listener.gate();
        assert!(gate.admits(&token));
        assert!(!gate.admits(&token[1..]));
        let other = if token.ends_with('0') { '1' } else { '0' };
        assert!(!gate.admits(&format!("{}{other}", &token[..63])));
        assert!(!gate.admits(""));
        let second = endpoint.bind();
        assert_eq!(
            second.err().map(|e| e.kind()),
            Some(io::ErrorKind::AddrInUse)
        );
        // A refused second server must not replace the running server's token.
        assert_eq!(endpoint.read_token()?, token);
        drop(listener);
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
