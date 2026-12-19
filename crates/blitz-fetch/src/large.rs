//! Files too large to hold in memory, such as language models: streamed to disk, resumed after
//! an interruption and verified before use.

use std::{
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};

use crate::{Error, Store, large_agent, scoped_agent};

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
    pool: Arc<Pool>,
}

/// The connection pool every ordinary download under one cancellation scope shares.
/// Children share their parent's pool, so an install's archive and its layers reuse one
/// connection. Cancelling a child shuts the pool down to interrupt its transfers and
/// clears it; the parent is not cancelled, so its next download creates a fresh pool
/// instead of reusing the shut-down one. A `Mutex<Option<_>>`, not a `OnceLock`, because
/// the pool must be replaceable after a child shuts it down.
struct Pool {
    agent: Mutex<Option<ureq::Agent>>,
}

impl Pool {
    fn new() -> Self {
        Self {
            agent: Mutex::new(None),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<ureq::Agent>> {
        self.agent
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Drops the current agent, if any, so the next caller creates a fresh pool. Shutting
    /// the returned agent down is the caller's job, outside the lock.
    fn take(&self) -> Option<ureq::Agent> {
        self.lock().take()
    }
}

impl Default for Cancel {
    fn default() -> Self {
        Self {
            inner: Arc::new(CancelInner {
                cancelled: AtomicBool::new(false),
                agents: Mutex::new(Vec::new()),
                children: Mutex::new(Vec::new()),
                pool: Arc::new(Pool::new()),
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
        // The scope's own pool stops too, interrupting downloads in flight under it. A
        // child shares its parent's pool, so cancelling a child also shuts that pool
        // down; clearing it lets the parent's next download start a fresh one.
        if let Some(agent) = self.inner.pool.take() {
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
        // The child shares the parent's pool (see [`Pool`]): its transfers reuse the
        // connections the parent already opened, and cancelling the child shuts the
        // pool down without cancelling the parent.
        let child = Self {
            inner: Arc::new(CancelInner {
                cancelled: AtomicBool::new(false),
                agents: Mutex::new(Vec::new()),
                children: Mutex::new(Vec::new()),
                pool: Arc::clone(&self.inner.pool),
            }),
        };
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

    /// The agent cancellable downloads under this scope share, created on first use with
    /// the shared agent's configuration. `None` once this scope is cancelled: a
    /// cancelled scope's agent is never reused, even though a parent whose child shut
    /// the shared pool down gets a fresh one here.
    pub(crate) fn agent(&self) -> Option<ureq::Agent> {
        let mut slot = self.inner.pool.lock();
        // Checked under the pool lock, so a scope cancelled while this waits cannot
        // have a fresh agent created for it after its pool was shut down.
        if self.is_cancelled() {
            return None;
        }
        if slot.is_none() {
            *slot = Some(scoped_agent());
        }
        slot.clone()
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

/// How many ranged requests may be in flight at once for one large file.
const MAX_WORKERS: usize = 4;

/// The number of segments of `segment` bytes needed for `size` bytes.
fn segment_count(size: u64, segment: u64) -> u64 {
    size / segment + u64::from(!size.is_multiple_of(segment))
}

/// The half-open byte range of segment `index`.
fn segment_bounds(size: u64, segment: u64, index: u64) -> (u64, u64) {
    let start = index * segment;
    (start, (start + segment).min(size))
}

/// The sidecar next to `partial` recording which of its segments are complete.
fn segments_path(partial: &Path) -> PathBuf {
    suffixed(partial, ".segments")
}

/// What a segment sidecar held, when it can be read.
enum Sidecar {
    /// No sidecar: a partial file from an older version may still hold a prefix.
    Missing,
    /// A sidecar that does not match this file or cannot be read: start over.
    Invalid,
    /// One flag per segment: whether the sidecar proves it complete.
    Ready(Vec<bool>),
}

/// Reads a segment sidecar, accepting only the exact file it was written for.
fn read_segments(path: &Path, file: &LargeFile, segment: u64) -> Sidecar {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Sidecar::Missing,
        Err(_) => return Sidecar::Invalid,
    };
    let mut lines = text.lines();
    if lines.next() != Some("blitz-large-segments-v1") {
        return Sidecar::Invalid;
    }
    let size = lines
        .next()
        .and_then(|line| line.strip_prefix("size="))
        .and_then(|value| value.parse().ok());
    let seg = lines
        .next()
        .and_then(|line| line.strip_prefix("segment="))
        .and_then(|value| value.parse().ok());
    let sha = lines
        .next()
        .and_then(|line| line.strip_prefix("sha256="))
        .map(str::to_owned);
    if size != Some(file.size) || seg != Some(segment) || sha.as_deref() != Some(file.sha256) {
        return Sidecar::Invalid;
    }
    let Some(done) = lines.next().and_then(|line| line.strip_prefix("done=")) else {
        return Sidecar::Invalid;
    };
    if lines.next().is_some() {
        return Sidecar::Invalid;
    }
    let total = usize::try_from(segment_count(file.size, segment)).unwrap_or(usize::MAX);
    let mut flags = vec![false; total];
    if done.is_empty() {
        return Sidecar::Ready(flags);
    }
    let mut previous: Option<usize> = None;
    for part in done.split(',') {
        let Ok(index) = part.parse::<usize>() else {
            return Sidecar::Invalid;
        };
        if index >= total || previous.is_some_and(|last| index <= last) {
            return Sidecar::Invalid;
        }
        previous = Some(index);
        flags[index] = true;
    }
    Sidecar::Ready(flags)
}

/// Records the complete segments atomically, so an interruption can never leave
/// a torn sidecar that a later attempt misreads as proof of completeness.
fn write_segments(path: &Path, file: &LargeFile, segment: u64, done: &[bool]) -> io::Result<()> {
    let mut text = format!(
        "blitz-large-segments-v1\nsize={}\nsegment={}\nsha256={}\ndone=",
        file.size, segment, file.sha256
    );
    let mut first = true;
    for (index, complete) in done.iter().enumerate() {
        if *complete {
            if !first {
                text.push(',');
            }
            first = false;
            text.push_str(&index.to_string());
        }
    }
    text.push('\n');
    let tmp = suffixed(path, ".tmp");
    let write = (|| {
        let mut out = fs::File::create(&tmp)?;
        out.write_all(text.as_bytes())?;
        out.sync_all()?;
        fs::rename(&tmp, path)
    })();
    if write.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    write
}

/// Writes at an offset without moving a shared file cursor, so workers never
/// disturb each other.
fn write_at(file: &fs::File, bytes: &[u8], offset: u64) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut written = 0;
        while written < bytes.len() {
            let count = file.seek_write(&bytes[written..], offset + written as u64)?;
            if count == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            written += count;
        }
        Ok(())
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.write_all_at(bytes, offset)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (file, bytes, offset);
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "positional writes are not supported on this platform",
        ))
    }
}

/// Completes `partial`, hashing what is already there first, and checks the result.
fn download(
    partial: &Path,
    file: &LargeFile,
    progress: &dyn Fn(u64, u64),
    cancel: &Cancel,
) -> Result<(), Error> {
    download_inner(
        partial,
        file,
        progress,
        cancel,
        SEGMENT,
        MAX_WORKERS,
        large_agent,
    )
}

/// Completes `partial` in segments of `segment` bytes, with at most `workers`
/// ranged requests in flight, and checks the result before it is published.
///
/// A file of fewer than two segments keeps the single-stream path. Larger
/// files record completed segments in a sidecar next to `partial`; a segment
/// is recorded only after all of its bytes were written and synced, so a
/// crash or cancellation can never let an incomplete segment count as done.
/// A partial file left by an older version has no sidecar: its contiguous
/// prefix counts as done, one segment at a time. If the server answers a
/// range request with a whole-file response, the download falls back to one
/// plain sequential stream, as it always has.
fn download_inner(
    partial: &Path,
    file: &LargeFile,
    progress: &dyn Fn(u64, u64),
    cancel: &Cancel,
    segment: u64,
    workers: usize,
    make_agent: fn() -> ureq::Agent,
) -> Result<(), Error> {
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let sidecar = segments_path(partial);
    let total = segment_count(file.size, segment);
    if total < 2 {
        // A sidecar can only come from a parallel attempt whose preallocated
        // file length says nothing about a contiguous prefix, so a small file
        // with one starts over rather than trusting that length.
        if sidecar.exists() {
            let _ = fs::remove_file(&sidecar);
            fs::File::create(partial).map_err(Error::Io)?;
        }
        return download_ranges(partial, file, progress, cancel, segment, make_agent);
    }
    let out = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(partial)
        .map_err(Error::Io)?;
    let mut have = out.metadata().map_err(Error::Io)?.len();
    if have > file.size {
        out.set_len(0).map_err(Error::Io)?;
        let _ = fs::remove_file(&sidecar);
        have = 0;
    }
    let mut done = match read_segments(&sidecar, file, segment) {
        Sidecar::Ready(mut flags) => {
            // A segment counts only if the file still holds all of its bytes.
            for (index, complete) in flags.iter_mut().enumerate() {
                let (_, end) = segment_bounds(file.size, segment, index as u64);
                if *complete && end > have {
                    *complete = false;
                }
            }
            flags
        }
        Sidecar::Invalid => {
            out.set_len(0).map_err(Error::Io)?;
            let _ = fs::remove_file(&sidecar);
            vec![false; total as usize]
        }
        Sidecar::Missing => (0..total)
            .map(|index| segment_bounds(file.size, segment, index).1 <= have)
            .collect(),
    };
    // Record what counts as done before preallocating: after that, the file
    // length alone cannot tell a complete segment from a zero-filled hole.
    write_segments(&sidecar, file, segment, &done).map_err(Error::Io)?;
    out.set_len(file.size).map_err(Error::Io)?;
    let mut present: u64 = done
        .iter()
        .enumerate()
        .filter(|(_, complete)| **complete)
        .map(|(index, _)| {
            let (start, end) = segment_bounds(file.size, segment, index as u64);
            end - start
        })
        .sum();
    progress(present, file.size);
    let pending: Vec<usize> = done
        .iter()
        .enumerate()
        .filter(|(_, complete)| !**complete)
        .map(|(index, _)| index)
        .collect();
    if !pending.is_empty() {
        match download_parallel(
            &out,
            &sidecar,
            file,
            progress,
            cancel,
            segment,
            workers,
            make_agent,
            &mut done,
            &pending,
            &mut present,
        )? {
            Parallel::Fallback => {
                let _ = fs::remove_file(&sidecar);
                return download_whole(partial, file, progress, cancel, make_agent);
            }
            Parallel::Done => {}
        }
    }
    // Every segment is on disk; hashing the whole file in order is the check
    // that the resumed and freshly fetched pieces agree with the pin.
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    out.sync_all().map_err(Error::Io)?;
    drop(out);
    let actual = hash_file(partial, file.size, cancel)?;
    if actual != file.sha256 {
        let _ = fs::remove_file(sidecar);
        let _ = fs::remove_file(partial);
        return Err(Error::Mismatch {
            expected: file.sha256.to_owned(),
            actual,
        });
    }
    let _ = fs::remove_file(&sidecar);
    Ok(())
}

/// Whether a parallel attempt finished, or the server refused ranges.
enum Parallel {
    Done,
    Fallback,
}

/// State shared by the segment workers of one parallel attempt.
struct ParallelShared {
    /// Segments still needed, in claim order.
    pending: Vec<usize>,
    /// Next pending segment to claim.
    cursor: AtomicUsize,
    /// One flag per segment, guarded so sidecar writes stay in segment order.
    done: Mutex<Vec<bool>>,
    /// The first real failure; later ones are consequences of cancelling it.
    failure: Mutex<Option<Error>>,
    /// A worker saw a whole-file response to a range request.
    fallback: AtomicBool,
    /// Bytes written so far, including segments already done.
    present: AtomicU64,
}

impl ParallelShared {
    fn lock_done(&self) -> MutexGuard<'_, Vec<bool>> {
        self.done
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Records the first failure and stops every other worker.
    fn fail(&self, internal: &Cancel, err: Error) {
        if !matches!(err, Error::Cancelled) {
            let mut failure = self
                .failure
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if failure.is_none() {
                *failure = Some(err);
            }
            drop(failure);
        }
        internal.cancel();
    }
}

/// Fetches the pending segments with up to `workers` ranged requests, each on
/// its own agent attached to both `cancel` and an internal signal that the
/// first failure (or a whole-file response) uses to stop the rest.
#[allow(clippy::too_many_arguments)]
fn download_parallel(
    file_handle: &fs::File,
    sidecar: &Path,
    file: &LargeFile,
    progress: &dyn Fn(u64, u64),
    cancel: &Cancel,
    segment: u64,
    workers: usize,
    make_agent: fn() -> ureq::Agent,
    done: &mut Vec<bool>,
    pending: &[usize],
    present: &mut u64,
) -> Result<Parallel, Error> {
    let internal = Cancel::new();
    let shared = ParallelShared {
        pending: pending.to_vec(),
        cursor: AtomicUsize::new(0),
        done: Mutex::new(std::mem::take(done)),
        failure: Mutex::new(None),
        fallback: AtomicBool::new(false),
        present: AtomicU64::new(*present),
    };
    let agents: Vec<ureq::Agent> = (0..workers.max(1).min(pending.len()))
        .map(|_| make_agent())
        .collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = agents
            .into_iter()
            .map(|agent| {
                scope.spawn(|| {
                    segment_worker(
                        agent,
                        file_handle,
                        sidecar,
                        file,
                        segment,
                        cancel,
                        &internal,
                        &shared,
                    )
                })
            })
            .collect();
        // Progress calls stay on this thread: the callback is not required to
        // be callable from several threads at once.
        while handles.iter().any(|handle| !handle.is_finished()) {
            progress(
                shared.present.load(Ordering::SeqCst).min(file.size),
                file.size,
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        for handle in handles {
            let _ = handle.join();
        }
    });
    *present = shared.present.load(Ordering::SeqCst).min(file.size);
    progress(*present, file.size);
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    let failure = shared
        .failure
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take();
    if let Some(err) = failure {
        return Err(err);
    }
    if shared.fallback.load(Ordering::SeqCst) {
        return Ok(Parallel::Fallback);
    }
    Ok(Parallel::Done)
}

/// Claims segments until none are left, the download is cancelled, a failure
/// stops the attempt, or the server refuses ranges.
#[allow(clippy::too_many_arguments)]
fn segment_worker(
    agent: ureq::Agent,
    file_handle: &fs::File,
    sidecar: &Path,
    pin: &LargeFile,
    segment: u64,
    cancel: &Cancel,
    internal: &Cancel,
    shared: &ParallelShared,
) {
    let Some(_outer) = cancel.attach(&agent) else {
        return;
    };
    let Some(_inner) = internal.attach(&agent) else {
        return;
    };
    let Ok(out) = file_handle.try_clone() else {
        shared.fail(
            internal,
            Error::Io(io::Error::new(
                io::ErrorKind::Unsupported,
                "cannot open the partial file",
            )),
        );
        return;
    };
    let mut buffer = vec![0; CHUNK];
    loop {
        let claim = shared.cursor.fetch_add(1, Ordering::SeqCst);
        let Some(&index) = shared.pending.get(claim) else {
            return;
        };
        match fetch_segment(
            &agent,
            &out,
            sidecar,
            pin,
            segment,
            index,
            cancel,
            internal,
            shared,
            &mut buffer,
        ) {
            Ok(SegmentOutcome::Done) => {}
            Ok(SegmentOutcome::Fallback) => {
                shared.fallback.store(true, Ordering::SeqCst);
                internal.cancel();
                return;
            }
            Err(err) => {
                shared.fail(internal, err);
                return;
            }
        }
    }
}

/// How one segment request ended.
enum SegmentOutcome {
    Done,
    /// The server answered a range request with the whole file.
    Fallback,
}

/// Fetches one segment from the pinned URL, so a short-lived signed redirect
/// is re-requested for every segment, and records it only once every byte is
/// written and synced. The segment is never marked done on any other path.
#[allow(clippy::too_many_arguments)]
fn fetch_segment(
    agent: &ureq::Agent,
    out: &fs::File,
    sidecar: &Path,
    pin: &LargeFile,
    segment: u64,
    index: usize,
    cancel: &Cancel,
    internal: &Cancel,
    shared: &ParallelShared,
    buffer: &mut [u8],
) -> Result<SegmentOutcome, Error> {
    let stopped = || cancel.is_cancelled() || internal.is_cancelled();
    let network = |err: ureq::Error| {
        if stopped() {
            Error::Cancelled
        } else {
            Error::Network(err.to_string())
        }
    };
    if stopped() {
        return Err(Error::Cancelled);
    }
    let (start, end) = segment_bounds(pin.size, segment, index as u64);
    // Model hubs redirect each request to a short-lived signed address, so
    // every segment starts from the pinned URL.
    let response = agent
        .get(pin.url)
        .config()
        .timeout_recv_body(Some(SEGMENT_TIMEOUT))
        .build()
        .header("Range", format!("bytes={start}-{}", end - 1))
        .call()
        .map_err(network)?;
    if stopped() {
        return Err(Error::Cancelled);
    }
    if response.status() != 206 {
        return Ok(SegmentOutcome::Fallback);
    }
    let mut body = response
        .into_body()
        .into_with_config()
        .limit(end - start)
        .reader();
    let mut offset = start;
    let mut left = end - start;
    loop {
        if stopped() {
            return Err(Error::Cancelled);
        }
        let read = match body.read(buffer) {
            Ok(read) => read,
            Err(_) if stopped() => return Err(Error::Cancelled),
            Err(err) => return Err(Error::Network(err.to_string())),
        };
        if read == 0 {
            break;
        }
        if stopped() {
            return Err(Error::Cancelled);
        }
        write_at(out, &buffer[..read], offset).map_err(|err| {
            if stopped() {
                Error::Cancelled
            } else {
                Error::Io(err)
            }
        })?;
        offset += read as u64;
        left -= read as u64;
        shared.present.fetch_add(read as u64, Ordering::SeqCst);
    }
    if left != 0 {
        return Err(Error::Network(format!(
            "segment {index} was short: {} of {} bytes arrived",
            end - start - left,
            end - start
        )));
    }
    if stopped() {
        return Err(Error::Cancelled);
    }
    out.sync_all().map_err(|err| {
        if stopped() {
            Error::Cancelled
        } else {
            Error::Io(err)
        }
    })?;
    // Only now, with every byte synced to disk, may the segment count as
    // done. The sidecar write is serialized so it never reorders segments.
    let mut done = shared.lock_done();
    done[index] = true;
    write_segments(sidecar, pin, segment, &done).map_err(Error::Io)?;
    Ok(SegmentOutcome::Done)
}

/// The original single-stream download, kept for files of fewer than two
/// segments: an existing partial file is hashed first, each piece is a ranged
/// request from the pinned URL, and a whole-file response restarts the file.
fn download_ranges(
    partial: &Path,
    file: &LargeFile,
    progress: &dyn Fn(u64, u64),
    cancel: &Cancel,
    segment: u64,
    make_agent: fn() -> ureq::Agent,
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
    let http = make_agent();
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
        let end = (have + segment).min(file.size);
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

/// The fallback for a server that ignores ranges: one plain sequential stream
/// from the start, hashed as it arrives, exactly as a whole-file response was
/// always handled. The segment sidecar goes first, so an interruption leaves
/// only a contiguous prefix that a later attempt may resume from.
fn download_whole(
    partial: &Path,
    file: &LargeFile,
    progress: &dyn Fn(u64, u64),
    cancel: &Cancel,
    make_agent: fn() -> ureq::Agent,
) -> Result<(), Error> {
    let _ = fs::remove_file(segments_path(partial));
    let mut out = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(partial)
        .map_err(Error::Io)?;
    out.set_len(0).map_err(Error::Io)?;
    let network = |err: ureq::Error| {
        if cancel.is_cancelled() {
            Error::Cancelled
        } else {
            Error::Network(err.to_string())
        }
    };
    let http = make_agent();
    let _attachment = cancel.attach(&http).ok_or(Error::Cancelled)?;
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    // No per-request body timeout here: a whole file may take far longer than
    // one bounded segment on a slow connection.
    let mut body = http
        .get(file.url)
        .call()
        .map_err(network)?
        .into_body()
        .into_with_config()
        .limit(file.size)
        .reader();
    let mut hash = Sha256::new();
    let mut buffer = vec![0; CHUNK];
    let mut have: u64 = 0;
    progress(0, file.size);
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
        out.seek(SeekFrom::Start(have)).map_err(Error::Io)?;
        out.write_all(&buffer[..read]).map_err(Error::Io)?;
        have += read as u64;
        progress(have, file.size);
    }
    if cancel.is_cancelled() {
        return Err(Error::Cancelled);
    }
    out.sync_all().map_err(Error::Io)?;
    drop(out);
    let actual = format!("{:x}", hash.finalize());
    if have != file.size || actual != file.sha256 {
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

    /// How a loopback request to `agent` fails: `NotConnected` if the agent was shut
    /// down, `ConnectionRefused` if it really tried to connect to the closed port.
    fn refused(agent: &ureq::Agent) -> io::ErrorKind {
        match agent.get("https://127.0.0.1:1/").call() {
            Err(ureq::Error::Io(err)) => err.kind(),
            other => panic!("expected a refused loopback connection, got {other:?}"),
        }
    }

    #[test]
    fn downloads_under_one_scope_and_its_children_share_one_pool() {
        // Arrange: a parent scope, a child scope, and one agent from each, plus a
        // second clone from the parent. Clones of one agent share a pool; separate
        // agents do not, so shutting the pool down through the child must refuse
        // requests on the parent's agents too.
        let parent = Cancel::new();
        let child = parent.child();
        let first = parent.agent().expect("parent agent");
        let second = parent.agent().expect("parent agent again");
        let child_agent = child.agent().expect("child agent");
        // Act: cancel only the child, as a failing layer batch does.
        child.cancel();
        // Assert: every agent above now refuses without connecting (one shared pool),
        // the child hands out no agent, but the parent is not cancelled and its next
        // agent is a fresh, usable pool that really tries to connect.
        assert_eq!(refused(&first), io::ErrorKind::NotConnected);
        assert_eq!(refused(&second), io::ErrorKind::NotConnected);
        assert_eq!(refused(&child_agent), io::ErrorKind::NotConnected);
        assert!(child.agent().is_none());
        assert!(!parent.is_cancelled());
        let fresh = parent.agent().expect("parent agent after child cancel");
        assert_eq!(refused(&fresh), io::ErrorKind::ConnectionRefused);
    }

    #[test]
    fn cancelling_one_scope_leaves_another_scope_usable() {
        // Arrange: two independent scopes, each with its agent already created.
        let cancelled = Cancel::new();
        let surviving = Cancel::new();
        let cancelled_agent = cancelled.agent().expect("cancelled scope agent");
        let surviving_agent = surviving.agent().expect("surviving scope agent");
        // Act
        cancelled.cancel();
        // Assert: the cancelled scope's agent refuses without connecting and the
        // scope hands out no new agent, while the other scope's agent still tries a
        // real connection and keeps handing out usable agents.
        assert_eq!(refused(&cancelled_agent), io::ErrorKind::NotConnected);
        assert!(cancelled.agent().is_none());
        assert_eq!(refused(&surviving_agent), io::ErrorKind::ConnectionRefused);
        let again = surviving.agent().expect("surviving scope agent again");
        assert_eq!(refused(&again), io::ErrorKind::ConnectionRefused);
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

    /// A plain HTTP server on a loopback port, so segment downloads can be
    /// tested without TLS. Production agents still refuse plain HTTP.
    struct TestServer {
        url: String,
        state: Arc<ServerState>,
        stop: Arc<AtomicBool>,
    }

    struct ServerState {
        data: Vec<u8>,
        ignore_range: AtomicBool,
        corrupt: AtomicBool,
        stall_from: Mutex<Option<u64>>,
        delay_ms: AtomicU64,
        requests: Mutex<Vec<String>>,
        sent: Mutex<Vec<u64>>,
        current: AtomicUsize,
        peak: AtomicUsize,
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
        }
    }

    fn test_agent() -> ureq::Agent {
        ureq::Agent::config_builder()
            .https_only(false)
            .timeout_connect(Some(Duration::from_secs(5)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .build()
            .into()
    }

    fn start_server(data: &[u8]) -> TestServer {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let url = format!(
            "http://{}/model",
            listener.local_addr().expect("an address")
        );
        let state = Arc::new(ServerState {
            data: data.to_vec(),
            ignore_range: AtomicBool::new(false),
            corrupt: AtomicBool::new(false),
            stall_from: Mutex::new(None),
            delay_ms: AtomicU64::new(0),
            requests: Mutex::new(Vec::new()),
            sent: Mutex::new(Vec::new()),
            current: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let accepted = Arc::clone(&state);
        let stopping = Arc::clone(&stop);
        std::thread::spawn(move || {
            while !stopping.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let state = Arc::clone(&accepted);
                        let stopping = Arc::clone(&stopping);
                        std::thread::spawn(move || handle_connection(stream, state, stopping));
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        TestServer { url, state, stop }
    }

    fn handle_connection(
        mut stream: std::net::TcpStream,
        state: Arc<ServerState>,
        stop: Arc<AtomicBool>,
    ) {
        let in_flight = state.current.fetch_add(1, Ordering::SeqCst) + 1;
        let mut peak = state.peak.load(Ordering::SeqCst);
        while in_flight > peak {
            match state.peak.compare_exchange_weak(
                peak,
                in_flight,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(seen) => peak = seen,
            }
        }
        // Accepted sockets inherit the listener's non-blocking mode on
        // Windows; handlers need blocking reads.
        let _ = stream.set_nonblocking(false);
        let _ = serve_connection(&mut stream, &state, &stop);
        state.current.fetch_sub(1, Ordering::SeqCst);
    }

    fn serve_connection(
        stream: &mut std::net::TcpStream,
        state: &ServerState,
        stop: &AtomicBool,
    ) -> io::Result<()> {
        use std::io::BufRead;
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        let mut reader = io::BufReader::new(stream.try_clone()?);
        // One connection serves requests until the client closes it, as a
        // real server would: closing after each response races a client
        // that reuses pooled connections.
        loop {
            let mut first = String::new();
            if reader.read_line(&mut first)? == 0 {
                break;
            }
            let mut range: Option<String> = None;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line)? == 0 || line.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.trim().eq_ignore_ascii_case("range")
                {
                    range = Some(value.trim().to_owned());
                }
            }
            state
                .requests
                .lock()
                .expect("requests")
                .push(range.clone().unwrap_or_else(|| "none".to_owned()));
            let parsed = range.as_deref().and_then(parse_range);
            let stall_from = *state.stall_from.lock().expect("stall");
            let stalled = stall_from.is_some_and(|from| {
                from == u64::MAX || parsed.is_some_and(|(start, _)| start == from)
            });
            let delay = state.delay_ms.load(Ordering::SeqCst);
            if delay > 0 {
                std::thread::sleep(Duration::from_millis(delay));
            }
            let ignore = state.ignore_range.load(Ordering::SeqCst);
            let (status, mut body, ranged) = match parsed {
                Some((start, end)) if !ignore => {
                    let end = end.min(state.data.len().saturating_sub(1) as u64);
                    let body = state.data[start as usize..=end as usize].to_vec();
                    ("206 Partial Content", body, Some((start, end)))
                }
                _ => ("200 OK", state.data.clone(), None),
            };
            if state.corrupt.load(Ordering::SeqCst)
                && let Some(first) = body.first_mut()
            {
                *first ^= 0xff;
            }
            let headers = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n",
                body.len()
            );
            stream.write_all(headers.as_bytes())?;
            if stalled {
                // Trickle the body a byte at a time: a slow connection whose
                // workers keep cycling through their cancellation checks.
                let byte = &body[..body.len().min(1)];
                stream.write_all(byte)?;
                stream.flush()?;
                let until = std::time::Instant::now() + Duration::from_secs(30);
                while !stop.load(Ordering::SeqCst) && std::time::Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(100));
                    if stream.write_all(byte).is_err() {
                        return Ok(());
                    }
                    if stream.flush().is_err() {
                        return Ok(());
                    }
                }
                return Ok(());
            }
            stream.write_all(&body)?;
            stream.flush()?;
            if let Some((start, _)) = ranged {
                state.sent.lock().expect("sent").push(start);
            }
        }
        Ok(())
    }

    fn parse_range(header: &str) -> Option<(u64, u64)> {
        let inner = header.strip_prefix("bytes=")?;
        let (start, end) = inner.split_once('-')?;
        Some((start.parse().ok()?, end.parse().ok()?))
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| ((i * 37 + 11) % 251) as u8).collect()
    }

    #[test]
    fn parallel_download_writes_the_right_bytes_at_the_right_offsets() -> io::Result<()> {
        // Arrange
        let data = pattern(117);
        let pin = sha256(&data);
        let server = start_server(&data);
        server.state.delay_ms.store(80, Ordering::SeqCst);
        let url = server.url.clone();
        let file = LargeFile {
            url: &url,
            sha256: &pin,
            size: data.len() as u64,
        };
        let dir = tempfile::tempdir()?;
        let partial = dir.path().join("model.partial");
        let progress: Arc<Mutex<u64>> = Arc::new(Mutex::new(0));
        let seen = Arc::clone(&progress);
        let report = move |done: u64, _: u64| {
            let mut seen = seen.lock().expect("progress");
            if done > *seen {
                *seen = done;
            }
        };
        // Act
        let result = download_inner(&partial, &file, &report, &Cancel::new(), 16, 4, test_agent);
        // Assert
        assert!(result.is_ok(), "download failed: {result:?}");
        assert_eq!(fs::read(&partial)?, data);
        assert!(!segments_path(&partial).exists());
        assert_eq!(*progress.lock().expect("progress"), data.len() as u64);
        assert!(
            server.state.peak.load(Ordering::SeqCst) >= 2,
            "requests did not overlap"
        );
        Ok(())
    }

    #[test]
    fn a_server_that_ignores_ranges_falls_back_to_one_stream() -> io::Result<()> {
        // Arrange
        let data = pattern(64);
        let pin = sha256(&data);
        let server = start_server(&data);
        server.state.ignore_range.store(true, Ordering::SeqCst);
        let url = server.url.clone();
        let file = LargeFile {
            url: &url,
            sha256: &pin,
            size: data.len() as u64,
        };
        let dir = tempfile::tempdir()?;
        let partial = dir.path().join("model.partial");
        // Act
        let result = download_inner(
            &partial,
            &file,
            &|_, _| {},
            &Cancel::new(),
            16,
            4,
            test_agent,
        );
        // Assert
        assert!(result.is_ok(), "download failed: {result:?}");
        assert_eq!(fs::read(&partial)?, data);
        assert!(
            server
                .state
                .requests
                .lock()
                .expect("requests")
                .iter()
                .any(|request| request == "none")
        );
        assert!(!segments_path(&partial).exists());
        Ok(())
    }

    #[test]
    fn cancellation_stops_all_workers_promptly() -> io::Result<()> {
        // Arrange
        let data = pattern(128);
        let pin = sha256(&data);
        let server = start_server(&data);
        *server.state.stall_from.lock().expect("stall") = Some(u64::MAX);
        let url = server.url.clone();
        let file = LargeFile {
            url: &url,
            sha256: &pin,
            size: data.len() as u64,
        };
        let dir = tempfile::tempdir()?;
        let partial = dir.path().join("model.partial");
        let cancel = Cancel::new();
        let report = |_: u64, _: u64| {};
        // Act
        let (result, elapsed) = std::thread::scope(|scope| {
            let waiter = scope
                .spawn(|| download_inner(&partial, &file, &report, &cancel, 16, 4, test_agent));
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while server.state.requests.lock().expect("requests").len() < 2
                && std::time::Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            let at_cancel = std::time::Instant::now();
            cancel.cancel();
            let outcome = waiter.join().expect("the download thread");
            (outcome, at_cancel.elapsed())
        });
        // Assert
        assert!(matches!(result, Err(Error::Cancelled)), "got {result:?}");
        assert!(elapsed < Duration::from_secs(3), "took {elapsed:?}");
        assert!(
            server.state.requests.lock().expect("requests").len() >= 2,
            "fewer than two workers were in flight"
        );
        assert!(partial.exists());
        assert!(segments_path(&partial).exists());
        Ok(())
    }

    #[test]
    fn an_interrupted_parallel_download_resumes_only_the_missing_segments() -> io::Result<()> {
        // Arrange
        let data = pattern(64);
        let pin = sha256(&data);
        let server = start_server(&data);
        *server.state.stall_from.lock().expect("stall") = Some(16);
        let url = server.url.clone();
        let file = LargeFile {
            url: &url,
            sha256: &pin,
            size: data.len() as u64,
        };
        let dir = tempfile::tempdir()?;
        let partial = dir.path().join("model.partial");
        let cancel = Cancel::new();
        let report = |_: u64, _: u64| {};
        // Act: stop after the first segment, with the second stalled.
        let interrupted = std::thread::scope(|scope| {
            let waiter = scope
                .spawn(|| download_inner(&partial, &file, &report, &cancel, 16, 2, test_agent));
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while !server.state.sent.lock().expect("sent").contains(&0)
                && std::time::Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(200));
            cancel.cancel();
            waiter.join().expect("the download thread")
        });
        // Assert: the first segment survived, the stalled one did not count.
        assert!(matches!(interrupted, Err(Error::Cancelled)));
        let Sidecar::Ready(flags) = read_segments(&segments_path(&partial), &file, 16) else {
            panic!("the sidecar should prove the first segment done");
        };
        assert!(flags[0] && !flags[1]);
        *server.state.stall_from.lock().expect("stall") = None;
        server.state.requests.lock().expect("requests").clear();
        // Act again, now that the server answers everyone.
        let resumed = download_inner(&partial, &file, &report, &Cancel::new(), 16, 2, test_agent);
        // Assert
        assert!(resumed.is_ok(), "resume failed: {resumed:?}");
        assert_eq!(fs::read(&partial)?, data);
        let requests = server.state.requests.lock().expect("requests").clone();
        assert!(!requests.iter().any(|r| r == "bytes=0-15"), "{requests:?}");
        assert!(requests.iter().any(|r| r == "bytes=16-31"), "{requests:?}");
        Ok(())
    }

    #[test]
    fn a_legacy_partial_prefix_resumes_without_a_sidecar() -> io::Result<()> {
        // Arrange: one whole segment and part of the next, written by an
        // older single-stream version that left no sidecar.
        let data = pattern(64);
        let pin = sha256(&data);
        let server = start_server(&data);
        let url = server.url.clone();
        let file = LargeFile {
            url: &url,
            sha256: &pin,
            size: data.len() as u64,
        };
        let dir = tempfile::tempdir()?;
        let partial = dir.path().join("model.partial");
        fs::write(&partial, &data[..21])?;
        // Act
        let result = download_inner(
            &partial,
            &file,
            &|_, _| {},
            &Cancel::new(),
            16,
            2,
            test_agent,
        );
        // Assert
        assert!(result.is_ok(), "download failed: {result:?}");
        assert_eq!(fs::read(&partial)?, data);
        let requests = server.state.requests.lock().expect("requests").clone();
        assert!(!requests.iter().any(|r| r == "bytes=0-15"), "{requests:?}");
        assert!(requests.iter().any(|r| r == "bytes=16-31"), "{requests:?}");
        Ok(())
    }

    #[test]
    fn a_hash_mismatch_publishes_nothing_and_forgets_the_partial() -> io::Result<()> {
        // Arrange
        let data = pattern(64);
        let pin = sha256(&data);
        let server = start_server(&data);
        server.state.corrupt.store(true, Ordering::SeqCst);
        let url = server.url.clone();
        let file = LargeFile {
            url: &url,
            sha256: &pin,
            size: data.len() as u64,
        };
        let dir = tempfile::tempdir()?;
        let partial = dir.path().join("model.partial");
        // Act
        let result = download_inner(
            &partial,
            &file,
            &|_, _| {},
            &Cancel::new(),
            16,
            4,
            test_agent,
        );
        // Assert
        assert!(
            matches!(result, Err(Error::Mismatch { .. })),
            "got {result:?}"
        );
        assert!(!partial.exists());
        assert!(!segments_path(&partial).exists());
        Ok(())
    }

    #[test]
    fn a_small_file_keeps_the_single_stream_path() -> io::Result<()> {
        // Arrange
        let data = pattern(10);
        let pin = sha256(&data);
        let server = start_server(&data);
        let url = server.url.clone();
        let file = LargeFile {
            url: &url,
            sha256: &pin,
            size: data.len() as u64,
        };
        let dir = tempfile::tempdir()?;
        let partial = dir.path().join("model.partial");
        // Act
        let result = download_inner(
            &partial,
            &file,
            &|_, _| {},
            &Cancel::new(),
            16,
            4,
            test_agent,
        );
        // Assert
        assert!(result.is_ok(), "download failed: {result:?}");
        assert_eq!(fs::read(&partial)?, data);
        let requests = server.state.requests.lock().expect("requests").clone();
        assert!(requests.iter().any(|r| r == "bytes=0-9"), "{requests:?}");
        Ok(())
    }
}
