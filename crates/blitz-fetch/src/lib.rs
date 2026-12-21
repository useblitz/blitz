//! Verified downloads: the one way Blitz fetches plugin files, and its own updates, from the
//! network.
//!
//! Every file is pinned by its SHA-256 in the plugin's manifest and is checked before it is
//! kept, so the transport only has to be available, not trusted. A file can be fetched
//! directly or taken from an archive. For a font ZIP, only its index and the wanted members
//! are read, through HTTP range requests, so a font inside a 150 MB release download costs a
//! few megabytes. Shell packages verify the full ZIP or tar.gz before extraction. Files are
//! cached under the user's local data folder and written atomically.

mod executable;
mod large;
pub mod release;
mod remote;
mod runtime;

pub use executable::{Layer, Runtime, install_executable, install_executable_cancellable};
pub use large::{Cancel, LargeFile};
pub use runtime::{Parts, runtime_pin, runtime_sha256};

use sha2::{Digest, Sha256};
use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

pub use remote::{Ranged, read_member, read_members};

/// The largest file Blitz downloads.
const MAX_FILE: u64 = 256 << 20;

/// One pinned file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Asset<'a> {
    /// An `https` URL of the file, or of the zip archive holding it.
    pub url: &'a str,
    /// The file's path inside the archive, when `url` is a zip.
    pub member: Option<&'a str>,
    /// Lowercase hex SHA-256 of the file itself.
    pub sha256: &'a str,
}

/// One pinned file inside a zip archive.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Member<'a> {
    /// The path inside the archive.
    pub path: &'a str,
    /// Lowercase hex SHA-256 of the file.
    pub sha256: &'a str,
}

impl Member<'_> {
    /// The name it is stored under: the last part of its path.
    pub fn name(&self) -> &str {
        self.path.rsplit(['/', '\\']).next().unwrap_or(self.path)
    }
}

/// Why a download failed.
#[derive(Debug)]
pub enum Error {
    /// The server could not be reached or refused.
    Network(String),
    /// The archive is unreadable or lacks the member.
    Archive(String),
    /// The bytes are not the pinned ones.
    Mismatch {
        /// The pinned hash.
        expected: String,
        /// The hash of what arrived.
        actual: String,
    },
    /// The cache could not be written.
    Io(io::Error),
    /// The download was cancelled.
    Cancelled,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(err) => write!(f, "the download failed: {err}"),
            Self::Archive(err) => write!(f, "the archive could not be read: {err}"),
            Self::Mismatch { .. } => f.write_str("the download did not match its pinned checksum"),
            Self::Io(err) => write!(f, "the file could not be saved: {err}"),
            Self::Cancelled => f.write_str("the download was cancelled"),
        }
    }
}

impl std::error::Error for Error {}

/// Lowercase hex SHA-256.
pub fn sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// A digest as lowercase hex, the form pins are written in.
pub(crate) fn hex(digest: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    digest
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 15])
        .map(|nibble| char::from(DIGITS[usize::from(nibble)]))
        .collect()
}

/// Checks bytes against a pinned hash.
pub fn verify(bytes: &[u8], expected: &str) -> Result<(), Error> {
    let actual = sha256(bytes);
    if actual == expected {
        Ok(())
    } else {
        Err(Error::Mismatch {
            expected: expected.to_owned(),
            actual,
        })
    }
}

/// Downloads and verifies one file.
pub fn download(asset: &Asset<'_>) -> Result<Vec<u8>, Error> {
    let bytes = fetch_unverified(asset)?;
    verify(&bytes, asset.sha256)?;
    Ok(bytes)
}

/// Downloads a file without checking it, to learn a new pin. Only for maintainers.
pub fn fetch_unverified(asset: &Asset<'_>) -> Result<Vec<u8>, Error> {
    fetch_inner(asset, None)
}

fn fetch_with_cancel(asset: &Asset<'_>, cancel: &Cancel) -> Result<Vec<u8>, Error> {
    fetch_inner(asset, Some(cancel))
}

/// Ordinary downloads reuse the shared agent's connection pool. A cancellable download
/// uses its scope's own pool instead (`Cancel::agent`): cancelling shuts down every
/// agent attached to the signal, ureq clones share one pool, and shutting down the
/// shared pool would break every other download in the process. Downloads under one
/// scope (an install's archive and layers) still reuse its connections.
fn fetch_inner(asset: &Asset<'_>, cancel: Option<&Cancel>) -> Result<Vec<u8>, Error> {
    if !asset.url.starts_with("https://") {
        return Err(Error::Network(format!("{} is not https", asset.url)));
    }
    let source = match cancel {
        Some(cancel) => {
            remote::Http::with_agent(asset.url, cancel.agent().ok_or(Error::Cancelled)?)
        }
        None => remote::Http::new(asset.url),
    };
    let _transfer = match cancel {
        Some(cancel) => Some(cancel.attach(&source.agent).ok_or(Error::Cancelled)?),
        None => None,
    };
    let result = match asset.member {
        None => source.whole(),
        Some(member) => read_member(source, member),
    };
    if cancel.is_some_and(Cancel::is_cancelled) {
        Err(Error::Cancelled)
    } else {
        result
    }
}

/// Lists an archive's members without downloading it whole. Only for maintainers.
pub fn list_members(url: &str) -> Result<Vec<String>, Error> {
    remote::list(remote::Http::new(url))
}

/// Downloaded files, kept per plugin.
#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// A store rooted at `dir`.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The user's store: `BLITZ_DATA_DIR/downloads` if set, otherwise the platform's local
    /// data folder, such as `%LOCALAPPDATA%\Blitz\downloads` on Windows.
    pub fn locate() -> Option<Self> {
        Some(Self::new(Self::data_dir()?.join("downloads")))
    }

    /// Application data root. Persistent profiles live outside the disposable download cache.
    pub fn data_dir() -> Option<PathBuf> {
        let root = match std::env::var_os("BLITZ_DATA_DIR").filter(|dir| !dir.is_empty()) {
            Some(dir) => PathBuf::from(dir),
            None => {
                let name = if cfg!(any(windows, target_os = "macos")) {
                    "Blitz"
                } else {
                    "blitz"
                };
                dirs::data_local_dir()?.join(name)
            }
        };
        Some(root)
    }

    /// Where a plugin's file is kept.
    pub fn path(&self, plugin: &str, name: &str) -> PathBuf {
        self.dir.join(plugin).join(name)
    }

    /// The file if it was stored before and still matches its pin. A stale or damaged copy,
    /// such as one left by an older pin, counts as missing.
    pub fn cached(&self, plugin: &str, name: &str, sha256: &str) -> Option<Vec<u8>> {
        let bytes = fs::read(self.path(plugin, name)).ok()?;
        verify(&bytes, sha256).is_ok().then_some(bytes)
    }

    /// The file, downloading and storing it first if needed.
    pub fn fetch(&self, plugin: &str, name: &str, asset: &Asset<'_>) -> Result<Vec<u8>, Error> {
        if let Some(bytes) = self.cached(plugin, name, asset.sha256) {
            return Ok(bytes);
        }
        let bytes = download(asset)?;
        write_atomically(&self.path(plugin, name), &bytes).map_err(Error::Io)?;
        Ok(bytes)
    }

    /// Members of one zip archive, in the order given. Stored copies are used where they
    /// match, and the rest are downloaded in one pass over the archive, verified and stored
    /// under their file names.
    pub fn fetch_members(
        &self,
        plugin: &str,
        url: &str,
        members: &[Member<'_>],
    ) -> Result<Vec<Vec<u8>>, Error> {
        let mut found: Vec<_> = members
            .iter()
            .map(|m| self.cached(plugin, m.name(), m.sha256))
            .collect();
        let missing: Vec<_> = (0..members.len()).filter(|&i| found[i].is_none()).collect();
        if !missing.is_empty() {
            if !url.starts_with("https://") {
                return Err(Error::Network(format!("{url} is not https")));
            }
            let paths: Vec<_> = missing.iter().map(|&i| members[i].path).collect();
            let downloaded = remote::read_members(remote::Http::new(url), &paths)?;
            for (&i, bytes) in missing.iter().zip(downloaded) {
                verify(&bytes, members[i].sha256)?;
                write_atomically(&self.path(plugin, members[i].name()), &bytes)
                    .map_err(Error::Io)?;
                found[i] = Some(bytes);
            }
        }
        Ok(found.into_iter().flatten().collect())
    }

    /// Forgets a stored file, such as one the platform could not load.
    pub fn remove(&self, plugin: &str, name: &str) {
        let _ = fs::remove_file(self.path(plugin, name));
    }
}

fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    fs::write(&partial, bytes)?;
    fs::rename(&partial, path)
}

/// The one agent ordinary downloads share, so sequential files from the same host reuse a
/// connection instead of paying a TCP and TLS handshake each time. It must never be attached
/// to a [`Cancel`]: `Cancel::cancel` shuts its agents down, and ureq clones share one pool,
/// so a cancelled download would close connections every other download relies on.
static SHARED_AGENT: OnceLock<ureq::Agent> = OnceLock::new();

fn shared_agent() -> ureq::Agent {
    SHARED_AGENT
        .get_or_init(|| agent_with(Some(Duration::from_secs(300))))
        .clone()
}

/// A fresh agent for one cancellation scope, so cancelling it cannot shut down the
/// shared pool. Cancellable downloads under the scope reuse its connections while it
/// runs. Created lazily by `Cancel::agent`, never attached to a scope it does not own.
fn scoped_agent() -> ureq::Agent {
    agent_with(Some(Duration::from_secs(300)))
}

/// One agent for ordinary requests: the OS TLS stack and roots on macOS and Windows, rustls
/// with Mozilla's roots elsewhere, and timeouts so a stalled server fails instead of hanging.
/// Never attach this to a [`Cancel`]; use the scope's own agent (`Cancel::agent`) instead.
fn agent() -> ureq::Agent {
    shared_agent()
}

/// An agent for files that take longer than any fixed limit on a slow connection. A stalled
/// connection still fails, by the operating system's own timeouts. Always private, because
/// large downloads are cancellable.
fn large_agent() -> ureq::Agent {
    agent_with(None)
}

fn agent_with(body: Option<Duration>) -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    let tls = if cfg!(any(target_os = "macos", windows)) {
        TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
    } else {
        TlsConfig::builder().provider(TlsProvider::Rustls)
    };
    ureq::Agent::config_builder()
        .tls_config(tls.build())
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_recv_body(body)
        // Concurrent downloads (runtime layers, fonts) may hold several connections to one
        // host at once; keep a few idle afterwards for the next sequential file.
        .max_idle_connections(32)
        .max_idle_connections_per_host(8)
        .max_idle_age(Duration::from_secs(90))
        .build()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verification_compares_the_pinned_hash() {
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        assert_eq!(sha256(b""), empty);
        assert!(verify(b"", empty).is_ok());
        assert!(matches!(
            verify(b"x", empty),
            Err(Error::Mismatch { actual, .. }) if actual != empty
        ));
    }

    #[test]
    fn cancelling_a_scoped_download_leaves_the_shared_agent_usable() {
        // Arrange: the shared agent ordinary downloads reuse, the scoped agent a
        // cancellable download uses and attaches to its signal, and that signal.
        let shared = shared_agent();
        assert_eq!(shared.config().max_idle_connections_per_host(), 8);
        assert_eq!(shared.config().max_idle_age(), Duration::from_secs(90));
        let cancel = Cancel::new();
        let scoped = cancel.agent().expect("agent before cancel");
        assert_eq!(scoped.config().max_idle_connections_per_host(), 8);
        assert_eq!(scoped.config().max_idle_age(), Duration::from_secs(90));
        let _transfer = cancel.attach(&scoped).expect("attached before cancel");
        // A cancelled cancellable download is refused before any request is made.
        let asset = Asset {
            url: "https://127.0.0.1:1/file",
            member: None,
            sha256: "",
        };
        let pre_cancelled = Cancel::new();
        pre_cancelled.cancel();
        assert!(matches!(
            fetch_with_cancel(&asset, &pre_cancelled),
            Err(Error::Cancelled)
        ));
        // Act: cancel, which shuts down every agent attached to the signal.
        cancel.cancel();
        // Assert: the scoped agent really was shut down, so it refuses new requests
        // without connecting, while the shared pool still tries a real connection
        // (refused on this loopback port) instead of reporting itself shut down. The
        // cancelled scope also refuses to hand out an agent or start a download again.
        let refused = |agent: &ureq::Agent| match agent.get("https://127.0.0.1:1/").call() {
            Err(ureq::Error::Io(err)) => err.kind(),
            other => panic!("expected a refused loopback connection, got {other:?}"),
        };
        assert_eq!(refused(&scoped), io::ErrorKind::NotConnected);
        assert!(cancel.agent().is_none());
        assert!(matches!(
            fetch_with_cancel(&asset, &cancel),
            Err(Error::Cancelled)
        ));
        assert_eq!(refused(&shared), io::ErrorKind::ConnectionRefused);
        assert_eq!(refused(&shared_agent()), io::ErrorKind::ConnectionRefused);
    }

    #[test]
    fn the_store_serves_files_it_kept_and_refuses_plain_http() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("blitz-fetch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = Store::new(&dir);
        let pin = sha256(b"font");
        assert_eq!(store.cached("blitz.test", "a.ttf", &pin), None);
        let insecure = Asset {
            url: "http://example.com/a.ttf",
            member: None,
            sha256: &pin,
        };
        assert!(matches!(
            store.fetch("blitz.test", "a.ttf", &insecure),
            Err(Error::Network(_))
        ));
        write_atomically(&store.path("blitz.test", "a.ttf"), b"font")?;
        let bytes = store.fetch("blitz.test", "a.ttf", &insecure);
        assert_eq!(bytes.ok().as_deref(), Some(&b"font"[..]));
        let member = Member {
            path: "ttf/a.ttf",
            sha256: &pin,
        };
        let members = store.fetch_members("blitz.test", "http://example.com/a.zip", &[member]);
        assert_eq!(members.ok(), Some(vec![b"font".to_vec()]));
        // A copy that no longer matches its pin is not served.
        let stale = sha256(b"other");
        assert_eq!(store.cached("blitz.test", "a.ttf", &stale), None);
        store.remove("blitz.test", "a.ttf");
        assert_eq!(store.cached("blitz.test", "a.ttf", &pin), None);
        fs::remove_dir_all(&dir)
    }
}
