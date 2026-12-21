//! The window's tabs and their output, kept across restarts.
//!
//! The layout (tabs, names, pins, splits, the focused tab, and each tab's session and folder)
//! is saved in plain JSON whenever it changes, so it survives a crash. It holds no output.
//!
//! Output is saved only when the window closes, and only with `terminal.restore_history` on.
//! It is sealed with ChaCha20-Poly1305 under a fresh random key for every save. The key lives
//! in the system's credential store (Credential Manager, Keychain or the Secret Service), so
//! only the same user account can read the file. The next start reads it, then deletes both
//! file and key. Without a credential store, output is not saved.

use blitz_core::{
    Launch, Panes, SessionId, TabId,
    panes::{Dir, Node},
};
use chacha20poly1305::{
    ChaCha20Poly1305, Key, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{SyncSender, sync_channel},
    },
    thread,
};

/// The first bytes of a history file, also bound into its seal.
const MAGIC: &[u8] = b"BLITZ-HISTORY-1\n";
const NONCE: usize = 12;
/// The name under which the credential store holds the key.
const SERVICE: &str = "Blitz";

/// A saved window.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub(crate) struct Layout {
    /// Tabs in strip order.
    pub tabs: Vec<SavedTab>,
    /// Each split's layout, by index into `tabs`.
    #[serde(default)]
    pub splits: Vec<SavedNode>,
    /// The focused tab, by index.
    #[serde(default)]
    pub active: Option<usize>,
}

/// A saved tab.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct SavedTab {
    /// The running session, which a frontend that crashed left on the server.
    #[serde(default)]
    pub session: Option<SessionId>,
    /// What a terminal tab runs, with the folder its shell last reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<Launch>,
    /// Catalog id of a WebAssembly plugin tab, such as `blitz.sqlite-browser/sqlite-browser`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub tint: Option<u8>,
    #[serde(default)]
    pub group_tint: Option<u8>,
}

/// A split's layout with tabs by index.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) enum SavedNode {
    Leaf(usize),
    Split {
        dir: Dir,
        ratio: f32,
        first: Box<SavedNode>,
        second: Box<SavedNode>,
    },
}

impl SavedNode {
    /// The layout with tabs by index, or None if it holds a tab not in `tabs`.
    pub fn save(node: &Node, tabs: &[TabId]) -> Option<Self> {
        Some(match node {
            Node::Leaf(id) => Self::Leaf(tabs.iter().position(|tab| tab == id)?),
            Node::Split {
                dir,
                ratio,
                first,
                second,
            } => Self::Split {
                dir: *dir,
                ratio: *ratio,
                first: Box::new(Self::save(first, tabs)?),
                second: Box::new(Self::save(second, tabs)?),
            },
        })
    }

    /// The layout with tab IDs, or None if an index is out of range.
    pub fn load(&self, tabs: &[TabId]) -> Option<Node> {
        Some(match self {
            Self::Leaf(i) => Node::Leaf(*tabs.get(*i)?),
            Self::Split {
                dir,
                ratio,
                first,
                second,
            } => Node::Split {
                dir: *dir,
                ratio: *ratio,
                first: Box::new(first.load(tabs)?),
                second: Box::new(second.load(tabs)?),
            },
        })
    }
}

/// Every split in `panes`, by index into `tabs`.
pub(crate) fn save_splits(panes: &Panes, tabs: &[TabId]) -> Vec<SavedNode> {
    panes
        .trees()
        .filter_map(|tree| SavedNode::save(tree, tabs))
        .collect()
}

/// The layout file, which holds every window of the workspace.
#[derive(Deserialize, Serialize)]
struct SavedWindows {
    windows: Vec<Layout>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum LayoutFile {
    Windows(SavedWindows),
    One(Layout),
}

/// Each window's saved output, by tab index.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum HistoryFile {
    Windows(Vec<Vec<Option<String>>>),
    One(Vec<Option<String>>),
}

/// Where the workspace files live.
#[derive(Clone)]
pub(crate) struct Workspace {
    dir: Option<PathBuf>,
}

impl Workspace {
    /// The workspace under the application data folder.
    pub fn locate() -> Self {
        Self {
            dir: blitz_fetch::Store::data_dir().map(|dir| dir.join("workspace")),
        }
    }

    fn layout_path(&self) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join("layout.json"))
    }

    fn history_path(&self) -> Option<PathBuf> {
        Some(self.dir.as_ref()?.join("history.bin"))
    }

    /// The saved layouts of every window. A missing or unreadable file gives an empty list,
    /// and Blitz starts afresh.
    pub fn load_layouts(&self) -> Vec<Layout> {
        let Some(text) = self.layout_path().and_then(|path| fs::read(path).ok()) else {
            return Vec::new();
        };
        let Ok(file) = serde_json::from_slice::<LayoutFile>(&text) else {
            return Vec::new();
        };
        match file {
            LayoutFile::Windows(saved) => saved.windows,
            LayoutFile::One(layout) => vec![layout],
        }
    }

    /// Replaces the saved layouts.
    pub fn save_layouts(&self, layouts: &[Layout]) -> io::Result<()> {
        let path = self.layout_path().ok_or_else(no_dir)?;
        let saved = SavedWindows {
            windows: layouts.to_vec(),
        };
        let json = serde_json::to_vec_pretty(&saved).map_err(io::Error::other)?;
        write_atomic(&path, &json)
    }

    /// Seals each window's output, by tab index, under a fresh key in the credential store.
    pub fn save_histories(&self, histories: &[Vec<Option<String>>]) -> io::Result<()> {
        let path = self.history_path().ok_or_else(no_dir)?;
        let key = random::<32>()?;
        let entry = self.key_entry()?;
        entry.set_secret(&key).map_err(io::Error::other)?;
        let file = HistoryFile::Windows(histories.to_vec());
        let json = serde_json::to_vec(&file).map_err(io::Error::other)?;
        write_atomic(&path, &seal(&key, &json)?)
    }

    /// The output saved at the last close, by window and tab index, after which it is
    /// deleted. Missing, tampered or undecryptable history gives nothing.
    pub fn take_histories(&self) -> Vec<Vec<Option<String>>> {
        let Some(path) = self.history_path() else {
            return Vec::new();
        };
        let Ok(sealed) = fs::read(&path) else {
            return Vec::new();
        };
        let entry = self.key_entry().ok();
        let key = entry.as_ref().and_then(|entry| entry.get_secret().ok());
        self.discard_history();
        key.and_then(|key| open(&key, &sealed))
            .and_then(|json| serde_json::from_slice::<HistoryFile>(&json).ok())
            .map(|file| match file {
                HistoryFile::Windows(histories) => histories,
                HistoryFile::One(history) => vec![history],
            })
            .unwrap_or_default()
    }

    /// Deletes saved output and its key.
    pub fn discard_history(&self) {
        if let Some(path) = self.history_path() {
            let _ = fs::remove_file(path);
        }
        if let Ok(entry) = self.key_entry() {
            let _ = entry.delete_credential();
        }
    }

    /// The credential holding this workspace's key. Each data folder has its own, so a test
    /// profile never touches the real one.
    fn key_entry(&self) -> io::Result<keyring::Entry> {
        let dir = self.dir.as_ref().ok_or_else(no_dir)?;
        let user = format!("history-key {}", dir.display());
        keyring::Entry::new(SERVICE, &user).map_err(io::Error::other)
    }
}

fn no_dir() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "no data folder")
}

/// The workspace shared by every window of this frontend. Each window owns a snapshot in
/// the order windows were opened, so saving one window keeps every other window's layout
/// and output intact.
///
/// Layouts are written on a thread of their own. Whoever writes holds `disk` and takes its
/// snapshot under it, so an older snapshot never lands on a newer one.
#[derive(Clone)]
pub(crate) struct SharedWorkspace {
    inner: Arc<Mutex<SharedState>>,
    disk: Arc<Mutex<()>>,
    /// Wakes the writer. One waiting message covers every change before it is taken.
    wake: SyncSender<()>,
}

struct SharedState {
    workspace: Workspace,
    next_key: u64,
    windows: Vec<WindowSnapshot>,
    /// Whether a layout changed since the last write.
    dirty: bool,
}

struct WindowSnapshot {
    key: u64,
    layout: Layout,
    /// Output from this window's last close; empty while it is open.
    history: Vec<Option<String>>,
}

impl SharedWorkspace {
    /// The workspace under the application data folder.
    pub fn locate() -> Self {
        Self::over(Workspace::locate())
    }

    fn over(workspace: Workspace) -> Self {
        let inner = Arc::new(Mutex::new(SharedState {
            workspace,
            next_key: 1,
            windows: Vec::new(),
            dirty: false,
        }));
        let disk = Arc::new(Mutex::new(()));
        let (wake, woken) = sync_channel(1);
        let (state, writing) = (inner.clone(), disk.clone());
        thread::spawn(move || {
            while woken.recv().is_ok() {
                if let Err(err) = write_changes(&writing, &state) {
                    eprintln!("blitz: could not save the window layout: {err}");
                }
            }
        });
        Self { inner, disk, wake }
    }

    fn lock(&self) -> MutexGuard<'_, SharedState> {
        lock(&self.inner)
    }

    /// Has the writer save the layouts.
    fn changed(&self, mut state: MutexGuard<'_, SharedState>) {
        state.dirty = true;
        drop(state);
        // Full means the writer is already due.
        let _ = self.wake.try_send(());
    }

    /// Writes any change still waiting for the writer, such as before Blitz quits.
    pub fn flush(&self) -> io::Result<()> {
        write_changes(&self.disk, &self.inner)
    }

    /// Registers a new empty window and returns its key.
    pub fn register_empty(&self) -> u64 {
        let mut state = self.lock();
        let key = state.next_key;
        state.next_key += 1;
        state.windows.push(WindowSnapshot {
            key,
            layout: Layout::default(),
            history: Vec::new(),
        });
        key
    }

    /// Reserves a snapshot for a saved window before its new window is built.
    pub fn reserve(&self, layout: &Layout) -> u64 {
        let mut state = self.lock();
        let key = state.next_key;
        state.next_key += 1;
        state.windows.push(WindowSnapshot {
            key,
            layout: layout.clone(),
            history: Vec::new(),
        });
        key
    }

    /// Drops a reserved window, such as one whose open request failed.
    pub fn discard(&self, key: u64) {
        let mut state = self.lock();
        state.windows.retain(|window| window.key != key);
        self.changed(state);
    }

    /// Sets a restored window's snapshot before its first save.
    pub fn place_layout(&self, key: u64, layout: &Layout) {
        let mut state = self.lock();
        if let Some(window) = state.windows.iter_mut().find(|window| window.key == key) {
            window.layout = layout.clone();
        }
    }

    /// Updates one window's layout and has every window's layout written.
    pub fn save_layout(&self, key: u64, layout: &Layout) {
        let mut state = self.lock();
        if let Some(window) = state.windows.iter_mut().find(|window| window.key == key) {
            window.layout = layout.clone();
        }
        self.changed(state);
    }

    /// Records a closing window's layout and output, and writes every window's snapshot before
    /// returning.
    pub fn save_close(
        &self,
        key: u64,
        layout: &Layout,
        history: &[Option<String>],
        keep_history: bool,
    ) -> io::Result<()> {
        let _writing = lock(&self.disk);
        let mut state = self.lock();
        state.dirty = false;
        if layout.tabs.is_empty() {
            state.windows.retain(|window| window.key != key);
        } else if let Some(window) = state.windows.iter_mut().find(|window| window.key == key) {
            window.layout = layout.clone();
            window.history = if keep_history {
                history.to_vec()
            } else {
                Vec::new()
            };
        }
        if !keep_history {
            for window in &mut state.windows {
                window.history.clear();
            }
        }
        state.save_all()
    }

    /// Reads every saved window's layout and output, deleting the output file as it is
    /// read. Call off the UI thread.
    pub fn load_saved(&self, keep_history: bool) -> Vec<(Layout, Vec<Option<String>>)> {
        let workspace = self.lock().workspace.clone();
        let layouts = workspace.load_layouts();
        let histories = if keep_history {
            workspace.take_histories()
        } else {
            workspace.discard_history();
            Vec::new()
        };
        let mut histories = histories.into_iter();
        layouts
            .into_iter()
            .filter(|layout| !layout.tabs.is_empty())
            .map(|layout| {
                let mut history = histories.next().unwrap_or_default();
                history.resize(layout.tabs.len(), None);
                (layout, history)
            })
            .collect()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Writes the layouts if they changed, holding `state` only while copying them.
fn write_changes(disk: &Mutex<()>, state: &Mutex<SharedState>) -> io::Result<()> {
    let _writing = lock(disk);
    let (workspace, layouts) = {
        let mut state = lock(state);
        if !std::mem::take(&mut state.dirty) {
            return Ok(());
        }
        (state.workspace.clone(), state.layouts())
    };
    write_layouts(&workspace, &layouts)
}

fn write_layouts(workspace: &Workspace, layouts: &[Layout]) -> io::Result<()> {
    if layouts.is_empty() {
        let path = workspace.layout_path().ok_or_else(no_dir)?;
        return match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(err),
        };
    }
    workspace.save_layouts(layouts)
}

impl SharedState {
    fn layouts(&self) -> Vec<Layout> {
        self.windows
            .iter()
            .filter(|window| !window.layout.tabs.is_empty())
            .map(|window| window.layout.clone())
            .collect()
    }

    fn save_all(&self) -> io::Result<()> {
        write_layouts(&self.workspace, &self.layouts())?;
        let histories: Vec<Vec<Option<String>>> = self
            .windows
            .iter()
            .filter(|window| !window.layout.tabs.is_empty())
            .map(|window| window.history.clone())
            .collect();
        if histories
            .iter()
            .any(|history| history.iter().any(Option::is_some))
        {
            if let Err(err) = self.workspace.save_histories(&histories) {
                self.workspace.discard_history();
                return Err(err);
            }
        } else {
            self.workspace.discard_history();
        }
        Ok(())
    }
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(bytes)
}

/// Writes through a temporary file, so a crash never leaves half a file behind.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension("tmp");
    fs::write(&temp, bytes)?;
    fs::rename(&temp, path)
}

/// `MAGIC`, a random nonce, then the ciphertext with its tag.
fn seal(key: &[u8; 32], plain: &[u8]) -> io::Result<Vec<u8>> {
    let nonce = random::<NONCE>()?;
    let cipher = ChaCha20Poly1305::new(&Key::from(*key));
    let payload = Payload {
        msg: plain,
        aad: MAGIC,
    };
    let sealed = cipher
        .encrypt(&Nonce::from(nonce), payload)
        .map_err(|_| io::Error::other("could not encrypt the history"))?;
    Ok([MAGIC, &nonce, &sealed].concat())
}

/// The plaintext, or None for a foreign, damaged or tampered file or a wrong key.
fn open(key: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let rest = sealed.strip_prefix(MAGIC)?;
    let (nonce, body) = rest.split_at_checked(NONCE)?;
    let nonce: [u8; NONCE] = nonce.try_into().ok()?;
    let key: [u8; 32] = key.try_into().ok()?;
    let cipher = ChaCha20Poly1305::new(&Key::from(key));
    let payload = Payload {
        msg: body,
        aad: MAGIC,
    };
    cipher.decrypt(&Nonce::from(nonce), payload).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_opens_only_with_its_key_and_unchanged() -> io::Result<()> {
        let key = random::<32>()?;
        let sealed = seal(&key, b"secret output")?;
        assert!(sealed.starts_with(MAGIC));
        assert!(!sealed.windows(6).any(|w| w == b"secret"));
        assert_eq!(open(&key, &sealed).as_deref(), Some(&b"secret output"[..]));
        assert_eq!(open(&random::<32>()?, &sealed), None);
        let mut tampered = sealed.clone();
        if let Some(last) = tampered.last_mut() {
            *last ^= 1;
        }
        assert_eq!(open(&key, &tampered), None);
        assert_eq!(open(&key, &sealed[..MAGIC.len() + 4]), None);
        assert_eq!(open(&key[..16], &sealed), None);
        // The same plaintext never seals the same way twice.
        assert_ne!(seal(&key, b"secret output")?, sealed);
        Ok(())
    }

    #[test]
    fn layouts_round_trip_and_tolerate_missing_fields() -> serde_json::Result<()> {
        let tabs = [TabId(4), TabId(7), TabId(9)];
        let tree = Node::Split {
            dir: Dir::Row,
            ratio: 0.3,
            first: Box::new(Node::Leaf(TabId(7))),
            second: Box::new(Node::Split {
                dir: Dir::Column,
                ratio: 0.5,
                first: Box::new(Node::Leaf(TabId(4))),
                second: Box::new(Node::Leaf(TabId(9))),
            }),
        };
        let saved = SavedNode::save(&tree, &tabs).expect("every pane is a tab");
        assert_eq!(saved.load(&tabs), Some(tree.clone()));
        assert_eq!(saved.load(&tabs[..2]), None);
        assert_eq!(SavedNode::save(&tree, &tabs[1..]), None);

        let layout = Layout {
            tabs: vec![SavedTab {
                session: Some(SessionId(5)),
                launch: Some(Launch::new("sh")),
                plugin: None,
                name: Some("build".into()),
                group_tint: None,
                tint: None,
                pinned: true,
            }],
            splits: vec![saved],
            active: Some(0),
        };
        let json = serde_json::to_string(&layout)?;
        assert_eq!(serde_json::from_str::<Layout>(&json)?, layout);
        let bare: Layout =
            serde_json::from_str(r#"{"tabs":[{"launch":{"program":"sh","args":[],"env":[]}}]}"#)?;
        assert_eq!(bare.tabs[0].launch, Some(Launch::new("sh")));
        assert!(bare.splits.is_empty() && bare.active.is_none());
        Ok(())
    }

    #[test]
    fn plugin_tabs_round_trip_without_a_launch() -> serde_json::Result<()> {
        let layout = Layout {
            tabs: vec![SavedTab {
                session: None,
                launch: None,
                plugin: Some("blitz.sqlite-browser/sqlite-browser".into()),
                name: Some("SQLite Browser".into()),
                pinned: false,
                tint: None,
                group_tint: None,
            }],
            splits: Vec::new(),
            active: Some(0),
        };
        let json = serde_json::to_string(&layout)?;
        assert!(!json.contains("\"launch\""));
        assert_eq!(serde_json::from_str::<Layout>(&json)?, layout);
        let from_old: Layout =
            serde_json::from_str(r#"{"tabs":[{"launch":{"program":"sh","args":[],"env":[]}}]}"#)?;
        assert_eq!(from_old.tabs[0].plugin, None);
        Ok(())
    }

    #[test]
    fn layout_files_survive_and_broken_ones_are_ignored() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("blitz-workspace-{}", std::process::id()));
        let workspace = Workspace {
            dir: Some(dir.clone()),
        };
        assert!(workspace.load_layouts().is_empty());
        let layout = Layout {
            active: Some(0),
            ..Layout::default()
        };
        workspace.save_layouts(std::slice::from_ref(&layout))?;
        assert_eq!(workspace.load_layouts(), vec![layout]);
        fs::write(dir.join("layout.json"), "{ not json")?;
        assert!(workspace.load_layouts().is_empty());
        // A layout written before multiple windows is still one saved window.
        fs::write(
            dir.join("layout.json"),
            r#"{"tabs":[],"splits":[],"active":null}"#,
        )?;
        assert_eq!(
            workspace.load_layouts(),
            vec![Layout {
                tabs: Vec::new(),
                splits: Vec::new(),
                active: None,
            }]
        );
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }

    #[cfg(test)]
    impl SharedWorkspace {
        fn at(dir: &Path) -> Self {
            Self::over(Workspace {
                dir: Some(dir.to_path_buf()),
            })
        }
    }

    #[test]
    fn a_saved_layout_reaches_the_disk_without_a_flush() {
        let dir =
            std::env::temp_dir().join(format!("blitz-workspace-writer-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let shared = SharedWorkspace::at(&dir);
        let window = shared.register_empty();
        let layout = Layout {
            tabs: vec![SavedTab {
                session: None,
                launch: Some(Launch::new("sh")),
                plugin: None,
                name: None,
                group_tint: None,
                tint: None,
                pinned: false,
            }],
            ..Layout::default()
        };

        shared.save_layout(window, &layout);

        let saved = Workspace {
            dir: Some(dir.clone()),
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while saved.load_layouts().is_empty() {
            assert!(std::time::Instant::now() < deadline, "nothing was written");
            thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(saved.load_layouts(), vec![layout]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_window_keeps_its_layout_when_another_window_saves() -> io::Result<()> {
        let dir =
            std::env::temp_dir().join(format!("blitz-workspace-windows-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let workspace = Workspace {
            dir: Some(dir.clone()),
        };
        let shared = SharedWorkspace::at(&dir);
        let a = shared.register_empty();
        let b = shared.register_empty();
        let first = Layout {
            active: Some(0),
            ..Layout::default()
        };
        let second = Layout {
            active: Some(1),
            tabs: vec![SavedTab {
                session: None,
                launch: Some(Launch::new("sh")),
                plugin: None,
                name: Some("second".into()),
                group_tint: None,
                tint: None,
                pinned: false,
            }],
            ..Layout::default()
        };
        // A restored empty window is not written until it has tabs.
        shared.save_layout(a, &first);
        shared.flush()?;
        assert!(workspace.load_layouts().is_empty());
        shared.save_layout(a, &Layout::default());
        let with_tab = Layout {
            tabs: vec![SavedTab {
                session: None,
                launch: Some(Launch::new("pwsh")),
                plugin: None,
                name: None,
                group_tint: None,
                tint: None,
                pinned: false,
            }],
            ..Layout::default()
        };
        shared.save_layout(a, &with_tab);
        shared.save_layout(b, &second);
        shared.flush()?;
        assert_eq!(workspace.load_layouts(), vec![with_tab, second]);
        let _ = fs::remove_dir_all(&dir);
        Ok(())
    }
}
