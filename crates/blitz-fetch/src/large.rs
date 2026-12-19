//! Files too large to hold in memory, such as language models: streamed to disk, resumed after
//! an interruption and verified before use.

use std::{
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};

use crate::{Error, Store, large_agent};

/// One request asks for at most this much, so its time limit allows slow connections.
const SEGMENT: u64 = 64 << 20;

/// How long one bounded segment request may take to receive its body.
const SEGMENT_TIMEOUT: Duration = Duration::from_secs(300);

/// One pinned file to download whole.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LargeFile<'a> {
    /// An `https` URL of the file.
    pub url: &'a str,
    /// Lowercase hex SHA-256 of the file.
    pub sha256: &'a str,
    /// Its exact size in bytes.
    pub size: u64,
}

/// Bytes are written and hashed in pieces this large.
const CHUNK: usize = 1 << 20;

/// A signal that stops an in-progress large download and releases its connection.
#[derive(Clone)]
pub struct Cancel {
    inner: Arc<CancelInner>,
}

struct CancelInner {
    cancelled: AtomicBool,
    agents: Mutex<Vec<(u64, ureq::Agent)>>,
    children: Mutex<Vec<Weak<CancelInner>>>,
}

impl Default for Cancel {
    fn default() -> Self {
        Self {
            inner: Arc::new(CancelInner {
                cancelled: AtomicBool::new(false),
                agents: Mutex::new(Vec::new()),
                children: Mutex::new(Vec::new()),
            }),
        }
    }
}

static NEXT_AGENT: AtomicU64 = AtomicU64::new(1);

impl Cancel {
    /// A new signal that has not been cancelled.
    pub fn new() -> Self {
        Self::default()
    }

    /// Stops the download, interrupting a request in flight. Safe to call more than once.
    pub fn cancel(&self) {
        self.inner.cancelled.store(true, Ordering::SeqCst);
        let agents = {
            let mut agents = self.lock_agents();
            std::mem::take(&mut *agents)
        };
        for (_, agent) in agents {
            agent.shutdown();
        }
        // Children (such as one batch of runtime layers) stop with their parent, without
        // cancelling it when they finish or fail on their own.
        let children = {
            let mut children = self.lock_children();
            std::mem::take(&mut *children)
        };
        for child in children {
            if let Some(child) = child.upgrade() {
                Cancel { inner: child }.cancel();
            }
        }
    }

    /// A signal cancelled when this one is, and independently otherwise: cancelling the
    /// child does not cancel the parent. A child of an already cancelled parent starts
    /// cancelled.
    pub(crate) fn child(&self) -> Self {
        let child = Self::new();
        {
            let mut children = self.lock_children();
            children.retain(|weak| weak.upgrade().is_some());
            children.push(Arc::downgrade(&child.inner));
        }
        // Rechecked after registering, so a parent cancelled between the checks still
        // cancels the child.
        if self.is_cancelled() {
            child.cancel();
        }
        child
    }

    fn lock_children(&self) -> MutexGuard<'_, Vec<Weak<CancelInner>>> {
        self.inner
            .children
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Whether the signal has been cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    fn lock_agents(&self) -> MutexGuard<'_, Vec<(u64, ureq::Agent)>> {
        self.inner
            .agents
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn lock_file(&self, file: &fs::File) -> Result<(), Error> {
        while !self.is_cancelled() {
            match file.try_lock() {
                Ok(()) => return Ok(()),
                Err(fs::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(50)),
                Err(fs::TryLockError::Error(err)) => return Err(Error::Io(err)),
            }
        }
        Err(Error::Cancelled)
    }

    pub(crate) fn attach(&self, agent: &ureq::Agent) -> Option<Attachment<'_>> {
        let mut agents = self.lock_agents();
        if self.is_cancelled() {
            drop(agents);
            agent.clone().shutdown();
            return None;
        }
        let id = NEXT_AGENT.fetch_add(1, Ordering::Relaxed);
        agents.push((id, agent.clone()));
        Some(Attachment { cancel: self, id })
    }

    fn detach(&self, id: u64) {
        self.lock_agents().retain(|(other, _)| *other != id);
    }
}

pub(crate) struct Attachment<'a> {
    cancel: &'a Cancel,
    id: u64,
}

impl Drop for Attachment<'_> {
    fn drop(&mut self) {
        self.cancel.detach(self.id);
    }
}

impl Store {
    /// The path of a large file, downloading and verifying it first if needed. `progress`
    /// hears the bytes present so far and the total. A download that stopped partway resumes
    /// where it ended, when the server allows. Hashing several gigabytes takes seconds, so a
    /// verified file is remembered by its size and modification time.
    pub fn fetch_large(
        &self,
        plugin: &str,
        name: &str,
        file: &LargeFile<'_>,
        progress: &dyn Fn(u64, u64),
    ) -> Result<PathBuf, Error> {
        self.fetch_large_cancellable(plugin, name, file, progress, &Cancel::new())
    }

    /// Like [`Self::fetch_large`], stopping promptly when `cancel` is cancelled and keeping
    /// the partial file so a later attempt can resume it.
    pub fn fetch_large_cancellable(
        &self,
        plugin: &str,
        name: &str,
        file: &LargeFile<'_>,
        progress: &dyn Fn(u64, u64),
        cancel: &Cancel,
    ) -> Result<PathBuf, Error> {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let path = self.path(plugin, name);
        let dir = path
            .parent()
            .ok_or_else(|| Error::Archive("missing download directory".into()))?;
        fs::create_dir_all(dir).map_err(Error::Io)?;
        // Two windows asking at once share one download.
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(suffixed(&path, ".lock"))
            .map_err(Error::Io)?;
        cancel.lock_file(&lock)?;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mark = suffixed(&path, ".verified");
        if stamp(&path, file).is_some_and(|stamp| fs::read_to_string(&mark).ok() == Some(stamp)) {
            progress(file.size, file.size);
            return Ok(path);
        }
        if path.exists() {
            match hash_file(&path, file.size, cancel) {
                Ok(hash) if hash == file.sha256 => {
                    remember(&path, &mark, file);
                    progress(file.size, file.size);
                    return Ok(path);
                }
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                _ => {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        if !file.url.starts_with("https://") {
            return Err(Error::Network(format!("{} is not https", file.url)));
        }
        let partial = suffixed(&path, ".partial");
        download(&partial, file, progress, cancel)?;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        fs::rename(&partial, &path).map_err(Error::Io)?;
        remember(&path, &mark, file);
        Ok(path)
    }
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// What identifies a verified copy: its pin, size and modification time.
fn stamp(path: &Path, file: &LargeFile<'_>) -> Option<String> {
    let meta = path.metadata().ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    (meta.is_file() && meta.len() == file.size)
        .then(|| format!("{} {} {}", file.sha256, meta.len(), modified.as_nanos()))
}

fn remember(path: &Path, mark: &Path, file: &LargeFile<'_>) {
    if let Some(stamp) = stamp(path, file) {
        let _ = fs::write(mark, stamp);
    }
}

fn hash_file(path: &Path, size: u64, cancel: &Cancel) -> Result<String, Error> {
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let mut file = fs::File::open(path).map_err(Error::Io)?;
    if file.metadata().map_err(Error::Io)?.len() != size {
        return Err(Error::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            "wrong size",
        )));
    }
    let mut hash = Sha256::new();
    let mut buffer = vec![0; CHUNK];
    let mut left = size;
    while left > 0 {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let want = left.min(buffer.len() as u64) as usize;
        let read = file.read(&mut buffer[..want]).map_err(Error::Io)?;
        if read == 0 {
            return Err(Error::Io(io::ErrorKind::UnexpectedEof.into()));
        }
        hash.update(&buffer[..read]);
        left -= read as u64;
    }
    Ok(format!("{:x}", hash.finalize()))
}

/// Completes `partial`, hashing what is already there first, and checks the result.
fn download(
    partial: &Path,
    file: &LargeFile<'_>,
    progress: &dyn Fn(u64, u64),
    cancel: &Cancel,
) -> Result<(), Error> {
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let mut out = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(partial)
        .map_err(Error::Io)?;
    let mut have = out.metadata().map_err(Error::Io)?.len();
    if have > file.size {
        out.set_len(0).map_err(Error::Io)?;
        have = 0;
    }
    let mut hash = Sha256::new();
    let mut buffer = vec![0; CHUNK];
    if have > 0 {
        out.seek(SeekFrom::Start(0)).map_err(Error::Io)?;
        let mut left = have;
        while left > 0 {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let want = left.min(buffer.len() as u64) as usize;
            let read = out.read(&mut buffer[..want]).map_err(Error::Io)?;
            if read == 0 {
                return Err(Error::Io(io::ErrorKind::UnexpectedEof.into()));
            }
            hash.update(&buffer[..read]);
            left -= read as u64;
        }
    }
    let network = |err: ureq::Error| {
        if cancel.is_cancelled() {
            Error::Cancelled
        } else {
            Error::Network(err.to_string())
        }
    };
    // One agent reuses its connection across segments, while a bounded request timeout still
    // lets the next attempt resume after a stalled segment.
    let http = large_agent();
    let _attachment = cancel.attach(&http).ok_or(Error::Cancelled)?;
    progress(have, file.size);
    // Pieces of a bounded size, each with a time limit, so a stalled connection fails and the
    // next attempt resumes. Without range support, the whole file comes in one response.
    // Model hubs redirect each request to a short-lived signed address, so every piece starts
    // from the pinned URL.
    let url = file.url;
    while have < file.size {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let end = (have + SEGMENT).min(file.size);
        let response = http
            .get(url)
            .config()
            .timeout_recv_body(Some(SEGMENT_TIMEOUT))
            .build()
            .header("Range", format!("bytes={have}-{}", end - 1))
            .call()
            .map_err(network)?;
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let whole = response.status() != 206;
        if whole {
            out.set_len(0).map_err(Error::Io)?;
            have = 0;
            hash = Sha256::new();
        }
        let body = if whole {
            drop(response);
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            http.get(url).call().map_err(network)?.into_body()
        } else {
            response.into_body()
        };
        let limit = if whole { file.size } else { end - have };
        let mut body = body.into_with_config().limit(limit).reader();
        out.seek(SeekFrom::Start(have)).map_err(Error::Io)?;
        loop {
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            let read = match body.read(&mut buffer) {
                Ok(read) => read,
                Err(_) if cancel.is_cancelled() => return Err(Error::Cancelled),
                Err(err) => return Err(Error::Network(err.to_string())),
            };
            if read == 0 {
                break;
            }
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            hash.update(&buffer[..read]);
            out.write_all(&buffer[..read]).map_err(Error::Io)?;
            have += read as u64;
            progress(have, file.size);
        }
        if whole || have < end {
            break;
        }
    }
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    out.sync_all().map_err(Error::Io)?;
    drop(out);
    let actual = format!("{:x}", hash.finalize());
    if have != file.size || actual != file.sha256 {
        // A complete file with the wrong bytes cannot be resumed; start over next time.
        if have >= file.size {
            let _ = fs::remove_file(partial);
        }
        return Err(Error::Mismatch {
            expected: file.sha256.to_owned(),
            actual,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sha256;

    #[test]
    fn a_kept_file_is_verified_once_and_a_changed_one_is_refused() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::new(dir.path());
        let pin = sha256(b"weights");
        let file = LargeFile {
            url: "http://example.com/model.gguf",
            sha256: &pin,
            size: 7,
        };
        let path = store.path("blitz.test", "model.gguf");
        fs::create_dir_all(path.parent().expect("a folder"))?;
        fs::write(&path, b"weights")?;
        let seen = std::cell::Cell::new(0);
        let found = store.fetch_large("blitz.test", "model.gguf", &file, &|have, _| seen.set(have));
        assert_eq!(found.ok(), Some(path.clone()));
        assert_eq!(seen.get(), 7);
        assert!(suffixed(&path, ".verified").is_file());
        // A damaged copy is removed and, without https, cannot be fetched again.
        fs::write(&path, b"weightz")?;
        assert!(matches!(
            store.fetch_large("blitz.test", "model.gguf", &file, &|_, _| {}),
            Err(Error::Network(_))
        ));
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn cancellation_interrupts_a_contended_lock() -> io::Result<()> {
        let file = tempfile::NamedTempFile::new()?;
        file.as_file().lock()?;
        let other = file.reopen()?;
        let cancel = Cancel::new();
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| cancel.lock_file(&other));
            std::thread::sleep(Duration::from_millis(75));
            cancel.cancel();
            assert!(matches!(waiter.join(), Ok(Err(Error::Cancelled))));
        });
        Ok(())
    }

    #[test]
    fn a_child_cancel_follows_its_parent_but_not_the_reverse() {
        // Arrange
        let parent = Cancel::new();
        let child = parent.child();
        let sibling = parent.child();
        // Act & assert: cancelling the child leaves the parent and its other child alone.
        child.cancel();
        assert!(child.is_cancelled());
        assert!(!parent.is_cancelled());
        assert!(!sibling.is_cancelled());
        // Act & assert: cancelling the parent cancels every child, including later ones.
        parent.cancel();
        assert!(sibling.is_cancelled());
        assert!(parent.child().is_cancelled());
    }

    #[test]
    fn a_cancelled_download_keeps_its_partial_file() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::new(dir.path());
        let pin = sha256(b"weights");
        let file = LargeFile {
            url: "https://example.com/model.gguf",
            sha256: &pin,
            size: 7,
        };
        let path = store.path("blitz.test", "model.gguf");
        let partial = suffixed(&path, ".partial");
        fs::create_dir_all(path.parent().expect("a folder"))?;
        fs::write(&partial, b"wea")?;
        let cancel = Cancel::new();
        cancel.cancel();
        let found =
            store.fetch_large_cancellable("blitz.test", "model.gguf", &file, &|_, _| {}, &cancel);
        assert!(matches!(found, Err(Error::Cancelled)));
        assert_eq!(fs::read(&partial)?, b"wea");
        assert!(!path.exists());
        Ok(())
    }
}
