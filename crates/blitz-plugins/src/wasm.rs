//! Sandboxed WebAssembly runtime for custom non-terminal plugin tabs and Command Bar
//! searches.
//!
//! Each plugin runs in an isolated `wasmi` store with bounded linear memory, per-call fuel
//! limits, and explicit permission checks. Plugins have no ambient access to the filesystem,
//! network, or terminal sessions. Filesystem access is limited to a plugin-private folder and
//! files the user explicitly selects through the host file picker. A bar search plugin
//! exports `blitz_bar_search` (plus `blitz_alloc` for the query text) and reports hits with
//! the `bar_result` import; the `ipc_reply_window` and `ipc_copydata` imports give it a
//! generic local window-message transport, gated by the `local_ipc` permission, over which
//! it can implement any application's IPC protocol itself.

use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use thiserror::Error;
use wasmi::{
    Caller, Config, Engine, Instance, Linker, Module, Store, StoreLimits, StoreLimitsBuilder,
};

use crate::Permission;

/// Maximum linear memory a single WebAssembly plugin tab may allocate (32 MiB).
const MAX_MEMORY_BYTES: usize = 32 * 1024 * 1024;

/// Maximum WebAssembly instructions (fuel) a per-frame render or tick callback may consume.
const RENDER_FUEL_BUDGET: u64 = 16_000_000;

/// Maximum WebAssembly instructions (fuel) a user-driven callback (file open, key, query, init)
/// may consume. Large enough to parse multi-megabyte files and sort thousands of rows while still
/// bounding runaway loops.
const CALL_FUEL_BUDGET: u64 = 200_000_000;

/// Maximum bytes a plugin may read from storage in one host call (8 MiB).
const MAX_STORAGE_READ: usize = 8 * 1024 * 1024;

/// Maximum bytes a plugin may write to storage in one host call (8 MiB).
const MAX_STORAGE_WRITE: usize = 8 * 1024 * 1024;

/// Maximum total bytes a plugin may keep in its private storage (16 MiB).
const MAX_PLUGIN_STORAGE_BYTES: u64 = 16 * 1024 * 1024;

/// Maximum number of files a plugin may keep in its private storage.
const MAX_PLUGIN_STORAGE_FILES: usize = 256;

/// Maximum length of a plugin-supplied storage path.
const MAX_STORAGE_PATH: usize = 1024;
const MAX_STORAGE_DEPTH: usize = 32;

/// Maximum host actions a plugin callback may queue before returning.
const MAX_PENDING_ACTIONS: usize = 64;

/// Maximum results one bar search may report.
const MAX_BAR_RESULTS: usize = 512;

/// Maximum payload bytes one local IPC request may carry.
const MAX_IPC_PAYLOAD: usize = 1024 * 1024;

/// Maximum window class name length for a local IPC request, in bytes.
const MAX_IPC_CLASS: usize = 1024;

/// Maximum bytes a plugin may pass to or receive from a host text callback (64 KiB).
const MAX_GUEST_STRING: usize = 64 * 1024;

/// Maximum grid dimension accepted from the UI so a plugin cannot allocate an unbounded surface.
pub const MAX_COLS: usize = 512;
/// Maximum number of surface rows, see [`MAX_COLS`].
pub const MAX_ROWS: usize = 256;

/// Surface widths are multiples of this many columns. That many columns by one row is roughly
/// square, so plugins can build square tiles that reach both sides of the tab.
pub const BLOCK_COLS: usize = 2;

/// Cell style bit: draw the run in a bold weight.
pub const STYLE_BOLD: u8 = 1;
/// Cell style bit: underline the run.
pub const STYLE_UNDERLINE: u8 = 2;
/// Cell style bit: draw the run in italic.
pub const STYLE_ITALIC: u8 = 4;

/// Pointer event kind delivered through `blitz_mouse`: a primary-button click.
pub const MOUSE_CLICK: i32 = 1;
/// Pointer event kind delivered through `blitz_mouse`: a wheel step.
pub const MOUSE_WHEEL: i32 = 2;

/// Theme-relative color roles a plugin can paint with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum ColorRole {
    /// Theme window/terminal background.
    #[default]
    Background = 0,
    /// Primary foreground text.
    Foreground = 1,
    /// Secondary muted text.
    Muted = 2,
    /// Theme accent color.
    Accent = 3,
    /// ANSI green (e.g. syntax string).
    Green = 4,
    /// ANSI red (e.g. syntax keyword / danger).
    Red = 5,
    /// ANSI yellow (e.g. syntax function / warning).
    Yellow = 6,
    /// ANSI cyan (e.g. syntax type).
    Cyan = 7,
    /// ANSI magenta (e.g. syntax constant).
    Magenta = 8,
    /// Subtle elevated surface fill (active tab fill).
    Surface = 9,
    /// Selection or active-row fill.
    Selection = 10,
    /// Hairline borders.
    Border = 11,
    /// Hovered row fill.
    Hover = 12,
}

impl ColorRole {
    fn from_i32(value: i32) -> Self {
        match value {
            1 => Self::Foreground,
            2 => Self::Muted,
            3 => Self::Accent,
            4 => Self::Green,
            5 => Self::Red,
            6 => Self::Yellow,
            7 => Self::Cyan,
            8 => Self::Magenta,
            9 => Self::Surface,
            10 => Self::Selection,
            11 => Self::Border,
            12 => Self::Hover,
            _ => Self::Background,
        }
    }
}

/// Key input forwarded to a focused WebAssembly tab when `keyboard_input` is granted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginKey {
    /// Up arrow.
    Up,
    /// Down arrow.
    Down,
    /// Left arrow.
    Left,
    /// Right arrow.
    Right,
    /// Enter / Return.
    Enter,
    /// Space bar.
    Space,
    /// Escape.
    Escape,
    /// Printable ASCII character (used when a plugin has no `blitz_text` export).
    Ascii(u8),
    /// Backspace.
    Backspace,
    /// Delete.
    Delete,
    /// Tab.
    Tab,
    /// Home.
    Home,
    /// End.
    End,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
    /// Copy the current selection or focused value.
    Copy,
}

impl PluginKey {
    fn code(self) -> i32 {
        match self {
            Self::Up => 1,
            Self::Down => 2,
            Self::Left => 3,
            Self::Right => 4,
            Self::Enter => 5,
            Self::Space => 6,
            Self::Escape => 7,
            Self::Ascii(byte) => i32::from(byte),
            Self::Backspace => 8,
            Self::Delete => 9,
            Self::Tab => 10,
            Self::Home => 11,
            Self::End => 12,
            Self::PageUp => 13,
            Self::PageDown => 14,
            Self::Copy => 15,
        }
    }
}

/// One cell in a plugin tab's rendered surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginCell {
    /// Character to draw in this cell.
    pub ch: char,
    /// Foreground color role.
    pub fg: ColorRole,
    /// Background color role.
    pub bg: ColorRole,
    /// Style bits such as [`STYLE_BOLD`] and [`STYLE_UNDERLINE`].
    pub flags: u8,
}

impl Default for PluginCell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: ColorRole::Foreground,
            bg: ColorRole::Background,
            flags: 0,
        }
    }
}

/// The character grid painted by a WebAssembly plugin tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginSurface {
    /// Width in character cells.
    pub cols: usize,
    /// Height in character cells.
    pub rows: usize,
    /// Row-major cell buffer of length `cols * rows`.
    pub cells: Vec<PluginCell>,
    /// Optional dynamic title requested by the plugin.
    pub title: Option<String>,
}

impl PluginSurface {
    /// Creates an empty surface filled with spaces.
    pub fn new(cols: usize, rows: usize) -> Self {
        let cols = cols.clamp(1, MAX_COLS);
        let rows = rows.clamp(1, MAX_ROWS);
        Self {
            cols,
            rows,
            cells: vec![PluginCell::default(); cols * rows],
            title: None,
        }
    }

    /// Clears the surface with `bg`.
    pub fn clear(&mut self, bg: ColorRole) {
        self.cells.fill(PluginCell {
            ch: ' ',
            fg: ColorRole::Foreground,
            bg,
            flags: 0,
        });
    }

    /// Sets one cell if `(x, y)` is in bounds.
    pub fn set(&mut self, x: usize, y: usize, ch: char, fg: ColorRole, bg: ColorRole) {
        self.set_styled(x, y, ch, fg, bg, 0);
    }

    /// Sets one cell and its style bits if `(x, y)` is in bounds.
    pub fn set_styled(
        &mut self,
        x: usize,
        y: usize,
        ch: char,
        fg: ColorRole,
        bg: ColorRole,
        flags: u8,
    ) {
        if x < self.cols && y < self.rows {
            self.cells[y * self.cols + x] = PluginCell { ch, fg, bg, flags };
        }
    }

    /// Resizes the surface, clearing its cells.
    pub fn resize(&mut self, cols: usize, rows: usize) {
        let cols = cols.clamp(1, MAX_COLS);
        let rows = rows.clamp(1, MAX_ROWS);
        if self.cols == cols && self.rows == rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.cells = vec![PluginCell::default(); cols * rows];
    }

    /// Returns the row at `y`.
    pub fn row(&self, y: usize) -> &[PluginCell] {
        let start = y * self.cols;
        &self.cells[start..start + self.cols]
    }
}

/// A host action requested by a plugin, performed by the UI after the callback returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PluginAction {
    /// Copy text to the system clipboard.
    CopyText(String),
    /// Ask the user to choose a file. The extension list is advisory.
    PickFile {
        /// Comma-separated extensions the plugin expects, such as `db,sqlite`.
        extensions: String,
    },
}

/// One result a Command Bar search plugin reported through `bar_result`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BarHit {
    /// Display text for the row and, for path searches, the path to insert.
    pub path: String,
    /// Whether the hit is a folder rather than a file.
    pub folder: bool,
}

/// Why a WebAssembly plugin tab failed to load or run.
#[derive(Debug, Error)]
pub enum WasmError {
    /// A required permission has not been granted by the user.
    #[error("missing required permission: {}", .0.key())]
    PermissionDenied(Permission),
    /// The `.wasm` bytes could not be compiled or instantiated.
    #[error("could not load WebAssembly module: {0}")]
    Load(String),
    /// A plugin export trapped or exceeded its execution fuel budget.
    #[error("plugin trapped: {0}")]
    Trap(String),
}

struct HostState {
    surface: Arc<PluginSurface>,
    limits: StoreLimits,
    permissions: HashSet<Permission>,
    plugin_id: String,
    data_dir: PathBuf,
    pending: Vec<PluginAction>,
    bar_results: Vec<BarHit>,
    reply_window: usize,
}

/// The plugin's private data folder under the Blitz data directory.
pub fn plugin_data_dir(plugin_id: &str) -> Option<PathBuf> {
    let root = blitz_fetch::Store::data_dir()?.join("plugin-data");
    Some(root.join(safe_plugin_dir(plugin_id)?))
}

fn safe_plugin_dir(plugin_id: &str) -> Option<&str> {
    (!plugin_id.is_empty()
        && !matches!(plugin_id, "." | "..")
        && plugin_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_')))
    .then_some(plugin_id)
}

/// Resolves a plugin-supplied relative path inside its private folder.
fn storage_path(root: &Path, raw: &str) -> Option<PathBuf> {
    if raw.len() > MAX_STORAGE_PATH {
        return None;
    }
    let raw = raw.replace('\\', "/");
    if raw.is_empty() || raw.starts_with('/') || raw.contains(':') || raw.contains('\0') {
        return None;
    }
    let mut out = root.to_path_buf();
    for part in raw.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return None;
        }
        out.push(part);
    }
    Some(out)
}

/// Whether a filesystem entry is a symbolic link or, on Windows, any reparse point.
fn is_link_or_reparse(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

fn existing_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && !is_link_or_reparse(&meta))
}

fn ensure_storage_root(root: &Path) -> bool {
    if existing_dir(root) {
        return true;
    }
    match fs::symlink_metadata(root) {
        Ok(_) => false,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            fs::create_dir_all(root).is_ok() && existing_dir(root)
        }
        Err(_) => false,
    }
}

/// Resolves a storage path while refusing symlinks, Windows reparse points, and non-file
/// endpoints. Missing parent folders are created only when `create` is set.
fn checked_storage_path(root: &Path, raw: &str, create: bool) -> Option<PathBuf> {
    let path = storage_path(root, raw)?;
    let relative = path.strip_prefix(root).ok()?;
    let parts: Vec<_> = relative.components().collect();
    // Never create a directory tree the quota walker cannot traverse.
    if parts.is_empty() || (create && parts.len() > MAX_STORAGE_DEPTH + 1) {
        return None;
    }
    if create {
        if !ensure_storage_root(root) {
            return None;
        }
    } else if !existing_dir(root) {
        return None;
    }
    let mut current = root.to_path_buf();
    for (index, part) in parts.iter().enumerate() {
        let Component::Normal(name) = part else {
            return None;
        };
        current.push(name);
        let final_part = index + 1 == parts.len();
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                if is_link_or_reparse(&meta) {
                    return None;
                }
                if final_part {
                    if !meta.is_file() {
                        return None;
                    }
                } else if !meta.is_dir() {
                    return None;
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                if !create {
                    return None;
                }
                if final_part {
                    continue;
                }
                match fs::create_dir(&current) {
                    Ok(()) => {}
                    Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                    Err(_) => return None,
                }
                if !existing_dir(&current) {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
    Some(current)
}

/// Total bytes and file count in a plugin's storage, without following links.
fn storage_usage(root: &Path) -> Option<(u64, usize)> {
    fn walk(dir: &Path, depth: usize, bytes: &mut u64, files: &mut usize) -> Option<()> {
        if depth > MAX_STORAGE_DEPTH {
            return None;
        }
        for entry in fs::read_dir(dir).ok()? {
            let entry = entry.ok()?;
            let meta = fs::symlink_metadata(entry.path()).ok()?;
            if is_link_or_reparse(&meta) {
                return None;
            }
            if meta.is_dir() {
                walk(&entry.path(), depth + 1, bytes, files)?;
            } else if meta.is_file() {
                *files = files.checked_add(1)?;
                *bytes = bytes.checked_add(meta.len())?;
                if *files > MAX_PLUGIN_STORAGE_FILES || *bytes > MAX_PLUGIN_STORAGE_BYTES {
                    return None;
                }
            } else {
                return None;
            }
        }
        Some(())
    }
    if !existing_dir(root) {
        return Some((0, 0));
    }
    let mut bytes = 0;
    let mut files = 0;
    walk(root, 0, &mut bytes, &mut files)?;
    Some((bytes, files))
}

fn queue_action(state: &mut HostState, action: PluginAction) {
    if state.pending.len() < MAX_PENDING_ACTIONS {
        state.pending.push(action);
    }
}

/// Builds a store and instance for one plugin module with every host import
/// wired up. Tabs keep the instance; bar searches use a fresh one per query.
fn instantiate(
    engine: &Engine,
    module: &Module,
    cols: usize,
    rows: usize,
    permissions: HashSet<Permission>,
    plugin_id: &str,
    data_dir: &Path,
) -> Result<(Store<HostState>, Instance), WasmError> {
    let limits = StoreLimitsBuilder::new()
        .memory_size(MAX_MEMORY_BYTES)
        .tables(4)
        .instances(2)
        .build();
    let mut store = Store::new(
        engine,
        HostState {
            surface: Arc::new(PluginSurface::new(cols, rows)),
            limits,
            permissions,
            plugin_id: plugin_id.to_owned(),
            data_dir: data_dir.to_path_buf(),
            pending: Vec::new(),
            bar_results: Vec::new(),
            reply_window: 0,
        },
    );
    store.limiter(|state| &mut state.limits);
    store
        .set_fuel(CALL_FUEL_BUDGET)
        .map_err(|err| WasmError::Load(err.to_string()))?;

    let mut linker = Linker::<HostState>::new(engine);
    linker
        .func_wrap(
            "blitz",
            "clear",
            |mut caller: Caller<'_, HostState>, bg: i32| {
                Arc::make_mut(&mut caller.data_mut().surface).clear(ColorRole::from_i32(bg));
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    linker
        .func_wrap(
            "blitz",
            "set_cell",
            |mut caller: Caller<'_, HostState>, x: i32, y: i32, ch: i32, fg: i32, bg: i32| {
                if x < 0 || y < 0 {
                    return;
                }
                let ch = u32::try_from(ch)
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or(' ');
                Arc::make_mut(&mut caller.data_mut().surface).set_styled(
                    x as usize,
                    y as usize,
                    ch,
                    ColorRole::from_i32(fg),
                    ColorRole::from_i32(bg),
                    0,
                );
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    linker
        .func_wrap(
            "blitz",
            "set_cell_styled",
            |mut caller: Caller<'_, HostState>,
             x: i32,
             y: i32,
             ch: i32,
             fg: i32,
             bg: i32,
             style: i32| {
                if x < 0 || y < 0 {
                    return;
                }
                let ch = u32::try_from(ch)
                    .ok()
                    .and_then(char::from_u32)
                    .unwrap_or(' ');
                Arc::make_mut(&mut caller.data_mut().surface).set_styled(
                    x as usize,
                    y as usize,
                    ch,
                    ColorRole::from_i32(fg),
                    ColorRole::from_i32(bg),
                    style as u8,
                );
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    linker
        .func_wrap(
            "blitz",
            "set_text",
            |mut caller: Caller<'_, HostState>,
             x: i32,
             y: i32,
             ptr: i32,
             len: i32,
             fg: i32,
             bg: i32| {
                set_text(
                    &mut caller,
                    TextCell {
                        x,
                        y,
                        ptr,
                        len,
                        fg,
                        bg,
                        flags: 0,
                    },
                );
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    linker
        .func_wrap(
            "blitz",
            "set_text_styled",
            |mut caller: Caller<'_, HostState>,
             x: i32,
             y: i32,
             ptr: i32,
             len: i32,
             fg: i32,
             bg: i32,
             style: i32| {
                set_text(
                    &mut caller,
                    TextCell {
                        x,
                        y,
                        ptr,
                        len,
                        fg,
                        bg,
                        flags: style as u8,
                    },
                );
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    linker
        .func_wrap(
            "blitz",
            "set_title",
            |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| {
                if ptr < 0 || len <= 0 {
                    return;
                }
                if let Some(title) = read_guest_str(&caller, ptr as usize, len as usize) {
                    let trimmed = title.trim();
                    if !trimmed.is_empty() {
                        Arc::make_mut(&mut caller.data_mut().surface).title =
                            Some(trimmed.chars().take(64).collect());
                    }
                }
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    linker
        .func_wrap(
            "blitz",
            "copy_text",
            |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| {
                if !caller
                    .data()
                    .permissions
                    .contains(&Permission::KeyboardInput)
                    || ptr < 0
                    || len <= 0
                {
                    return;
                }
                if let Some(text) = read_guest_str(&caller, ptr as usize, len as usize)
                    && !text.is_empty()
                {
                    queue_action(caller.data_mut(), PluginAction::CopyText(text));
                }
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    linker
        .func_wrap(
            "blitz",
            "pick_file",
            |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| {
                if !caller.data().permissions.contains(&Permission::Filesystem) {
                    return;
                }
                let extensions = if ptr >= 0 && len > 0 {
                    read_guest_str(&caller, ptr as usize, len as usize).unwrap_or_default()
                } else {
                    String::new()
                };
                queue_action(caller.data_mut(), PluginAction::PickFile { extensions });
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    linker
        .func_wrap(
            "blitz",
            "storage_len",
            |caller: Caller<'_, HostState>, ptr: i32, len: i32| -> i32 {
                if !caller.data().permissions.contains(&Permission::Filesystem)
                    || ptr < 0
                    || len <= 0
                {
                    return -1;
                }
                let Some(raw) = read_guest_str(&caller, ptr as usize, len as usize) else {
                    return -1;
                };
                let Some(path) = checked_storage_path(&caller.data().data_dir, &raw, false) else {
                    return -1;
                };
                fs::symlink_metadata(path)
                    .ok()
                    .and_then(|meta| i32::try_from(meta.len()).ok())
                    .unwrap_or(-1)
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    linker
        .func_wrap(
            "blitz",
            "storage_read",
            |mut caller: Caller<'_, HostState>,
             path_ptr: i32,
             path_len: i32,
             offset: i32,
             ptr: i32,
             len: i32|
             -> i32 {
                if !caller.data().permissions.contains(&Permission::Filesystem)
                    || path_ptr < 0
                    || path_len <= 0
                    || offset < 0
                    || ptr < 0
                    || len <= 0
                {
                    return -1;
                }
                let Some(raw) = read_guest_str(&caller, path_ptr as usize, path_len as usize)
                else {
                    return -1;
                };
                let Some(path) = checked_storage_path(&caller.data().data_dir, &raw, false) else {
                    return -1;
                };
                let Ok(mut file) = File::open(path) else {
                    return -1;
                };
                let Ok(meta) = file.metadata() else {
                    return -1;
                };
                if offset as u64 >= meta.len() && meta.len() > 0 {
                    return 0;
                }
                if file.seek(SeekFrom::Start(offset as u64)).is_err() {
                    return -1;
                }
                let remaining = meta.len().saturating_sub(offset as u64);
                let want = (len as usize)
                    .min(MAX_STORAGE_READ)
                    .min(usize::try_from(remaining).unwrap_or(usize::MAX));
                let start = ptr as usize;
                let Some(end) = start.checked_add(want) else {
                    return -1;
                };
                {
                    let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory())
                    else {
                        return -1;
                    };
                    if end > memory.data(&caller).len() {
                        return -1;
                    }
                }
                let mut buf = vec![0u8; want];
                let Ok(read) = file.read(&mut buf) else {
                    return -1;
                };
                buf.truncate(read);
                let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return -1;
                };
                let data = memory.data_mut(&mut caller);
                data[start..start + read].copy_from_slice(&buf);
                i32::try_from(read).unwrap_or(-1)
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    linker
        .func_wrap(
            "blitz",
            "storage_write",
            |caller: Caller<'_, HostState>,
             path_ptr: i32,
             path_len: i32,
             data_ptr: i32,
             data_len: i32|
             -> i32 {
                if !caller.data().permissions.contains(&Permission::Filesystem)
                    || path_ptr < 0
                    || path_len <= 0
                    || data_ptr < 0
                    || data_len < 0
                {
                    return -1;
                }
                let Some(raw) = read_guest_str(&caller, path_ptr as usize, path_len as usize)
                else {
                    return -1;
                };
                let Some(path) = checked_storage_path(&caller.data().data_dir, &raw, true) else {
                    return -1;
                };
                let Some(bytes) = read_guest_bytes(&caller, data_ptr as usize, data_len as usize)
                else {
                    return -1;
                };
                let root = &caller.data().data_dir;
                // Allow existing installations over quota to shrink files in place.
                let new_bytes = bytes.len() as u64;
                let old = match fs::symlink_metadata(&path) {
                    Ok(meta) if meta.is_file() && !is_link_or_reparse(&meta) => Some(meta.len()),
                    Err(err) if err.kind() == io::ErrorKind::NotFound => None,
                    Err(_) => return -1,
                    Ok(_) => return -1,
                };
                if old.is_none_or(|size| new_bytes > size) {
                    let Some((used, files)) = storage_usage(root) else {
                        return -1;
                    };
                    if used.saturating_sub(old.unwrap_or(0)) + new_bytes > MAX_PLUGIN_STORAGE_BYTES
                        || (old.is_none() && files >= MAX_PLUGIN_STORAGE_FILES)
                    {
                        return -1;
                    }
                }
                match fs::write(&path, &bytes) {
                    Ok(()) => i32::try_from(bytes.len()).unwrap_or(-1),
                    Err(_) => -1,
                }
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;

    linker
        .func_wrap(
            "blitz",
            "bar_result",
            |mut caller: Caller<'_, HostState>, ptr: i32, len: i32, folder: i32| {
                if ptr < 0 || len <= 0 || len > MAX_GUEST_STRING as i32 {
                    return;
                }
                if caller.data().bar_results.len() >= MAX_BAR_RESULTS {
                    return;
                }
                if let Some(path) = read_guest_str(&caller, ptr as usize, len as usize)
                    && !path.is_empty()
                {
                    caller.data_mut().bar_results.push(BarHit {
                        path,
                        folder: folder != 0,
                    });
                }
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    linker
        .func_wrap(
            "blitz",
            "ipc_reply_window",
            |mut caller: Caller<'_, HostState>| -> i32 {
                if !caller.data().permissions.contains(&Permission::LocalIpc) {
                    return -1;
                }
                ipc::reply_window(&mut caller.data_mut().reply_window)
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    linker
        .func_wrap(
            "blitz",
            "ipc_copydata",
            |mut caller: Caller<'_, HostState>,
             class_ptr: i32,
             class_len: i32,
             tag: i32,
             data_ptr: i32,
             data_len: i32,
             out_ptr: i32,
             out_cap: i32|
             -> i32 {
                let fail = |caller: &mut Caller<'_, HostState>| -> i32 {
                    ipc::close(&mut caller.data_mut().reply_window);
                    -1
                };
                if !caller.data().permissions.contains(&Permission::LocalIpc)
                    || class_ptr < 0
                    || class_len <= 0
                    || class_len > MAX_IPC_CLASS as i32
                    || data_ptr < 0
                    || data_len < 0
                    || data_len > MAX_IPC_PAYLOAD as i32
                    || out_ptr < 0
                    || out_cap <= 0
                {
                    return fail(&mut caller);
                }
                let Some(class) = read_guest_str(&caller, class_ptr as usize, class_len as usize)
                else {
                    return fail(&mut caller);
                };
                let Some(payload) = read_guest_bytes(&caller, data_ptr as usize, data_len as usize)
                else {
                    return fail(&mut caller);
                };
                let Some(reply) = ipc::copydata(
                    &mut caller.data_mut().reply_window,
                    &class,
                    tag as usize,
                    &payload,
                ) else {
                    return -1;
                };
                let want = (out_cap as usize).min(reply.len());
                let start = out_ptr as usize;
                let Some(end) = start.checked_add(want) else {
                    return -1;
                };
                let Some(memory) = caller.get_export("memory").and_then(|e| e.into_memory()) else {
                    return -1;
                };
                if end > memory.data(&caller).len() {
                    return -1;
                }
                memory.data_mut(&mut caller)[start..end].copy_from_slice(&reply[..want]);
                i32::try_from(want).unwrap_or(-1)
            },
        )
        .map_err(|err| WasmError::Load(err.to_string()))?;
    let instance = linker
        .instantiate_and_start(&mut store, module)
        .map_err(|err| WasmError::Load(err.to_string()))?;
    Ok((store, instance))
}

/// A live sandboxed instance of a WebAssembly custom tab.
pub struct WasmTabHost {
    store: Store<HostState>,
    instance: Instance,
}

impl WasmTabHost {
    /// Instantiates a WebAssembly tab module with bounded memory, fuel and plugin storage.
    pub fn new(
        wasm_bytes: &[u8],
        cols: usize,
        rows: usize,
        seed: i64,
        granted: &[Permission],
        plugin_id: &str,
        data_dir: &Path,
    ) -> Result<Self, WasmError> {
        let permissions: HashSet<Permission> = granted.iter().copied().collect();
        if !permissions.contains(&Permission::CustomTabs) {
            return Err(WasmError::PermissionDenied(Permission::CustomTabs));
        }

        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module =
            Module::new(&engine, wasm_bytes).map_err(|err| WasmError::Load(err.to_string()))?;

        let (store, instance) = instantiate(
            &engine,
            &module,
            cols,
            rows,
            permissions,
            plugin_id,
            data_dir,
        )?;

        let mut host = Self { store, instance };
        host.call_init(cols, rows, seed)?;
        host.render()?;
        Ok(host)
    }

    /// Updates the granted permissions for this live instance.
    pub fn set_permissions(&mut self, granted: &[Permission]) {
        self.store.data_mut().permissions = granted.iter().copied().collect();
    }

    /// Whether `permission` is currently granted.
    pub fn has_permission(&self, permission: Permission) -> bool {
        self.store.data().permissions.contains(&permission)
    }

    /// The plugin id this instance's private storage belongs to.
    pub fn plugin_id(&self) -> &str {
        &self.store.data().plugin_id
    }

    /// Current rendered surface.
    pub fn surface(&self) -> &PluginSurface {
        &self.store.data().surface
    }

    /// A cheap shared snapshot of the current surface for painting.
    pub fn surface_shared(&self) -> Arc<PluginSurface> {
        Arc::clone(&self.store.data().surface)
    }

    /// Takes the host actions a plugin has queued since the last call.
    pub fn take_actions(&mut self) -> Vec<PluginAction> {
        std::mem::take(&mut self.store.data_mut().pending)
    }

    /// Resizes the surface and notifies the plugin if it exports `blitz_resize`.
    pub fn resize(&mut self, cols: usize, rows: usize) -> Result<(), WasmError> {
        let cols = cols.clamp(1, MAX_COLS);
        let rows = rows.clamp(1, MAX_ROWS);
        {
            let surface = &self.store.data().surface;
            if surface.cols == cols && surface.rows == rows {
                return Ok(());
            }
        }
        Arc::make_mut(&mut self.store.data_mut().surface).resize(cols, rows);
        if let Ok(func) = self
            .instance
            .get_typed_func::<(i32, i32), ()>(&self.store, "blitz_resize")
        {
            self.refuel()?;
            func.call(&mut self.store, (cols as i32, rows as i32))
                .map_err(|err| WasmError::Trap(err.to_string()))?;
        }
        self.render().map(|_| ())
    }

    /// Delivers a key press if `keyboard_input` is granted. Returns whether the key was handled.
    pub fn key(&mut self, key: PluginKey) -> Result<bool, WasmError> {
        if !self.has_permission(Permission::KeyboardInput) {
            return Ok(false);
        }
        let Ok(func) = self
            .instance
            .get_typed_func::<i32, ()>(&self.store, "blitz_key")
        else {
            return Ok(false);
        };
        self.refuel()?;
        func.call(&mut self.store, key.code())
            .map_err(|err| WasmError::Trap(err.to_string()))?;
        self.render()?;
        Ok(true)
    }

    /// Delivers typed Unicode text through `blitz_text` if the plugin exports it.
    pub fn text(&mut self, text: &str) -> Result<bool, WasmError> {
        if !self.has_permission(Permission::KeyboardInput) {
            return Ok(false);
        }
        let Ok(func) = self
            .instance
            .get_typed_func::<(i32, i32), ()>(&self.store, "blitz_text")
        else {
            return Ok(false);
        };
        let Some(ptr) = self.guest_write(text.as_bytes())? else {
            return Ok(false);
        };
        self.refuel()?;
        func.call(&mut self.store, (ptr as i32, text.len() as i32))
            .map_err(|err| WasmError::Trap(err.to_string()))?;
        self.render()?;
        Ok(true)
    }

    /// Delivers clipboard text through `blitz_paste` if the plugin exports it.
    pub fn paste(&mut self, text: &str) -> Result<bool, WasmError> {
        if !self.has_permission(Permission::KeyboardInput) {
            return Ok(false);
        }
        let Ok(func) = self
            .instance
            .get_typed_func::<(i32, i32), ()>(&self.store, "blitz_paste")
        else {
            return Ok(false);
        };
        let Some(ptr) = self.guest_write(text.as_bytes())? else {
            return Ok(false);
        };
        self.refuel()?;
        func.call(&mut self.store, (ptr as i32, text.len() as i32))
            .map_err(|err| WasmError::Trap(err.to_string()))?;
        self.render()?;
        Ok(true)
    }

    /// Delivers a pointer event in grid cells through `blitz_mouse`.
    pub fn mouse(&mut self, kind: i32, x: i32, y: i32, button: i32) -> Result<bool, WasmError> {
        if !self.has_permission(Permission::MouseInput) {
            return Ok(false);
        }
        let Ok(func) = self
            .instance
            .get_typed_func::<(i32, i32, i32, i32), ()>(&self.store, "blitz_mouse")
        else {
            return Ok(false);
        };
        self.refuel()?;
        func.call(&mut self.store, (kind, x, y, button))
            .map_err(|err| WasmError::Trap(err.to_string()))?;
        self.render()?;
        Ok(true)
    }

    /// Delivers a user-selected file's name and bytes through `blitz_file_open`.
    pub fn open_file(&mut self, name: &str, bytes: &[u8]) -> Result<bool, WasmError> {
        if !self.has_permission(Permission::Filesystem) {
            return Err(WasmError::PermissionDenied(Permission::Filesystem));
        }
        let Ok(func) = self
            .instance
            .get_typed_func::<(i32, i32, i32, i32), ()>(&self.store, "blitz_file_open")
        else {
            return Ok(false);
        };
        // One allocation carries the UTF-8 name followed by the file bytes.
        let mut payload = Vec::with_capacity(name.len() + bytes.len());
        payload.extend_from_slice(name.as_bytes());
        payload.extend_from_slice(bytes);
        let Some(ptr) = self.guest_write(&payload)? else {
            return Ok(false);
        };
        self.refuel()?;
        func.call(
            &mut self.store,
            (
                ptr as i32,
                name.len() as i32,
                (ptr + name.len()) as i32,
                bytes.len() as i32,
            ),
        )
        .map_err(|err| WasmError::Trap(err.to_string()))?;
        self.render()?;
        Ok(true)
    }

    /// Delivers a short callback name (`blitz_*`) that takes no arguments.
    pub fn notify(&mut self, export: &str) -> Result<bool, WasmError> {
        if !self.has_permission(Permission::KeyboardInput) {
            return Ok(false);
        }
        let Ok(func) = self.instance.get_typed_func::<(), ()>(&self.store, export) else {
            return Ok(false);
        };
        self.refuel()?;
        func.call(&mut self.store, ())
            .map_err(|err| WasmError::Trap(err.to_string()))?;
        self.render()?;
        Ok(true)
    }

    /// Advances the plugin by `elapsed_ms` if `timers` is granted.
    pub fn tick(&mut self, elapsed_ms: u32) -> Result<bool, WasmError> {
        if !self.has_permission(Permission::Timers) {
            return Ok(false);
        }
        let Ok(func) = self
            .instance
            .get_typed_func::<i32, ()>(&self.store, "blitz_tick")
        else {
            return Ok(false);
        };
        self.refuel_frame()?;
        func.call(&mut self.store, elapsed_ms.min(60_000) as i32)
            .map_err(|err| WasmError::Trap(err.to_string()))?;
        self.render()?;
        Ok(true)
    }

    /// Invokes `blitz_render` to refresh the surface.
    pub fn render(&mut self) -> Result<&PluginSurface, WasmError> {
        if !self.has_permission(Permission::CustomTabs) {
            return Err(WasmError::PermissionDenied(Permission::CustomTabs));
        }
        if let Ok(func) = self
            .instance
            .get_typed_func::<(), ()>(&self.store, "blitz_render")
        {
            self.refuel_frame()?;
            func.call(&mut self.store, ())
                .map_err(|err| WasmError::Trap(err.to_string()))?;
        }
        Ok(self.surface())
    }

    fn call_init(&mut self, cols: usize, rows: usize, seed: i64) -> Result<(), WasmError> {
        if let Ok(func) = self
            .instance
            .get_typed_func::<(i32, i32, i64), ()>(&self.store, "blitz_init")
        {
            self.refuel()?;
            func.call(&mut self.store, (cols as i32, rows as i32, seed))
                .map_err(|err| WasmError::Trap(err.to_string()))?;
        }
        Ok(())
    }

    fn refuel(&mut self) -> Result<(), WasmError> {
        self.store
            .set_fuel(CALL_FUEL_BUDGET)
            .map_err(|err| WasmError::Trap(err.to_string()))
    }

    fn refuel_frame(&mut self) -> Result<(), WasmError> {
        self.store
            .set_fuel(RENDER_FUEL_BUDGET)
            .map_err(|err| WasmError::Trap(err.to_string()))
    }

    /// Copies bytes into guest memory, preferring the guest's reusable `blitz_alloc`.
    fn guest_write(&mut self, bytes: &[u8]) -> Result<Option<usize>, WasmError> {
        if bytes.is_empty() {
            return Ok(Some(0));
        }
        if let Ok(alloc) = self
            .instance
            .get_typed_func::<i32, i32>(&self.store, "blitz_alloc")
        {
            self.refuel_frame()?;
            let ptr = alloc
                .call(&mut self.store, bytes.len() as i32)
                .map_err(|err| WasmError::Trap(err.to_string()))?;
            if ptr < 0 {
                return Ok(None);
            }
            let Some(memory) = self
                .instance
                .get_export(&self.store, "memory")
                .and_then(|e| e.into_memory())
            else {
                return Ok(None);
            };
            let data = memory.data_mut(&mut self.store);
            let start = ptr as usize;
            let Some(end) = start.checked_add(bytes.len()) else {
                return Ok(None);
            };
            if end > data.len() {
                return Ok(None);
            }
            data[start..end].copy_from_slice(bytes);
            return Ok(Some(start));
        }
        // Older modules get an appended scratch area instead of an allocator export.
        let Some(memory) = self
            .instance
            .get_export(&self.store, "memory")
            .and_then(|e| e.into_memory())
        else {
            return Ok(None);
        };
        let pages = bytes.len().div_ceil(0x10000);
        let old = memory
            .grow(&mut self.store, pages as u64)
            .map_err(|err| WasmError::Trap(err.to_string()))?;
        let start = (old as usize) * 0x10000;
        let data = memory.data_mut(&mut self.store);
        let Some(end) = start.checked_add(bytes.len()) else {
            return Ok(None);
        };
        if end > data.len() {
            return Ok(None);
        }
        data[start..end].copy_from_slice(bytes);
        Ok(Some(start))
    }
}

/// A compiled Command Bar search plugin. The plugin exports `blitz_bar_search`
/// (query pointer and length) and `blitz_alloc`; during the call it may report
/// each hit with the `bar_result` import, in the order it wants them shown.
/// Everything about what the hits mean — which service is asked, how its reply
/// is read — is the plugin's own logic; Blitz only runs the module.
#[derive(Clone)]
pub struct BarSearchProgram {
    engine: Engine,
    module: Module,
    granted: Vec<Permission>,
    plugin_id: String,
    data_dir: PathBuf,
}

impl BarSearchProgram {
    /// Compiles a bar search module once, for use by many queries.
    pub fn compile(
        wasm_bytes: &[u8],
        granted: &[Permission],
        plugin_id: &str,
        data_dir: &Path,
    ) -> Result<Self, WasmError> {
        let mut config = Config::default();
        config.consume_fuel(true);
        let engine = Engine::new(&config);
        let module =
            Module::new(&engine, wasm_bytes).map_err(|err| WasmError::Load(err.to_string()))?;
        Ok(Self {
            engine,
            module,
            granted: granted.to_vec(),
            plugin_id: plugin_id.to_owned(),
            data_dir: data_dir.to_path_buf(),
        })
    }

    /// Runs one query in a fresh instance and returns the hits it reported.
    pub fn search(&self, query: &str) -> Result<Vec<BarHit>, WasmError> {
        let permissions: HashSet<Permission> = self.granted.iter().copied().collect();
        let (mut store, instance) = instantiate(
            &self.engine,
            &self.module,
            1,
            1,
            permissions,
            &self.plugin_id,
            &self.data_dir,
        )?;
        let alloc = instance
            .get_typed_func::<i32, i32>(&store, "blitz_alloc")
            .map_err(|err| WasmError::Load(format!("plugin exports no blitz_alloc: {err}")))?;
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let ptr = alloc
            .call(&mut store, query.len() as i32)
            .map_err(|err| WasmError::Trap(err.to_string()))?;
        if ptr < 0 {
            return Ok(Vec::new());
        }
        let memory = instance
            .get_export(&store, "memory")
            .and_then(|export| export.into_memory())
            .ok_or_else(|| WasmError::Load("plugin exports no memory".into()))?;
        let start = ptr as usize;
        let data = memory.data_mut(&mut store);
        let Some(end) = start.checked_add(query.len()) else {
            return Ok(Vec::new());
        };
        if end > data.len() {
            return Ok(Vec::new());
        }
        data[start..end].copy_from_slice(query.as_bytes());
        let search = instance
            .get_typed_func::<(i32, i32), ()>(&store, "blitz_bar_search")
            .map_err(|err| WasmError::Load(format!("plugin exports no blitz_bar_search: {err}")))?;
        store
            .set_fuel(CALL_FUEL_BUDGET)
            .map_err(|err| WasmError::Trap(err.to_string()))?;
        search
            .call(&mut store, (ptr, query.len() as i32))
            .map_err(|err| WasmError::Trap(err.to_string()))?;
        Ok(std::mem::take(&mut store.data_mut().bar_results))
    }
}

/// Generic local IPC transport for plugins: one `WM_COPYDATA` request to a
/// window class, with the reply delivered to a host-owned window. A plugin
/// names the class, chooses the tag, and builds and reads the payloads itself;
/// Blitz knows nothing about any particular application's protocol.
#[cfg(windows)]
mod ipc {
    #![allow(unsafe_code)]

    use std::{
        cell::RefCell,
        sync::Once,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::{DataExchange::COPYDATASTRUCT, LibraryLoader::GetModuleHandleW},
        UI::WindowsAndMessaging::{
            ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow,
            DispatchMessageW, FindWindowW, MSG, MSGFLT_ALLOW, PM_REMOVE, PeekMessageW,
            RegisterClassW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, TranslateMessage, WM_COPYDATA,
            WNDCLASSW,
        },
    };

    const TIMEOUT: Duration = Duration::from_secs(5);
    const REPLY_CLASS: &str = "BLITZ_WASM_IPC_REPLY";

    thread_local! {
        /// The latest reply copy handed over by the window procedure.
        static REPLY: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
    }

    static REGISTERED: Once = Once::new();

    pub(super) fn reply_window(slot: &mut usize) -> i32 {
        if *slot != 0 {
            return *slot as u32 as i32;
        }
        REGISTERED.call_once(register);
        let class = wide(REPLY_CLASS);
        // SAFETY: the class name is a live NUL-terminated wide string for the
        // call, and every other argument is a plain value or a null handle.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            return -1;
        }
        // SAFETY: the window was just created above and outlives this call.
        unsafe {
            ChangeWindowMessageFilterEx(hwnd, WM_COPYDATA, MSGFLT_ALLOW, std::ptr::null_mut());
        }
        REPLY.with(|reply| *reply.borrow_mut() = None);
        *slot = hwnd as usize;
        *slot as u32 as i32
    }

    pub(super) fn copydata(
        slot: &mut usize,
        class: &str,
        tag: usize,
        payload: &[u8],
    ) -> Option<Vec<u8>> {
        let reply = take_window(slot)?;
        let result = exchange(reply, class, tag, payload);
        close_window(reply);
        result
    }

    pub(super) fn close(slot: &mut usize) {
        if let Some(hwnd) = take_window(slot) {
            close_window(hwnd);
        }
    }

    fn take_window(slot: &mut usize) -> Option<HWND> {
        (*slot != 0).then(|| {
            let hwnd = *slot as HWND;
            *slot = 0;
            hwnd
        })
    }

    fn close_window(hwnd: HWND) {
        // SAFETY: the window was created on this thread by reply_window and
        // is destroyed here, on the same thread, exactly once.
        unsafe {
            DestroyWindow(hwnd);
        }
    }

    fn exchange(reply: HWND, class: &str, tag: usize, payload: &[u8]) -> Option<Vec<u8>> {
        let class_wide = wide(class);
        // SAFETY: the class name is a live NUL-terminated wide string.
        let target = unsafe { FindWindowW(class_wide.as_ptr(), std::ptr::null()) };
        if target.is_null() {
            return None;
        }
        let cds = COPYDATASTRUCT {
            dwData: tag,
            cbData: u32::try_from(payload.len()).ok()?,
            lpData: payload.as_ptr().cast_mut().cast(),
        };
        let mut sent: usize = 0;
        // SAFETY: cds and its payload outlive the synchronous send, and the
        // reply window handle is ours and still alive.
        let accepted = unsafe {
            SendMessageTimeoutW(
                target,
                WM_COPYDATA,
                reply as WPARAM,
                &raw const cds as LPARAM,
                SMTO_ABORTIFHUNG,
                TIMEOUT.as_millis() as u32,
                &raw mut sent,
            )
        };
        if accepted == 0 {
            return None;
        }
        let deadline = Instant::now() + TIMEOUT;
        loop {
            let mut message = MSG::default();
            // SAFETY: message points at a zeroed local that stays alive for
            // the call, and PeekMessageW with PM_REMOVE only fills it.
            let pending =
                unsafe { PeekMessageW(&raw mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) };
            if pending != 0 {
                // SAFETY: the message came from PeekMessageW above, so it is
                // a live, fully initialized message owned by this thread.
                unsafe {
                    TranslateMessage(&raw const message);
                    DispatchMessageW(&raw const message);
                }
            }
            if let Some(data) = REPLY.with(|slot| slot.borrow_mut().take()) {
                return Some(data);
            }
            if Instant::now() >= deadline {
                return None;
            }
            if pending == 0 {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn register() {
        let class = wide(REPLY_CLASS);
        // SAFETY: the class name is a live NUL-terminated wide string for the
        // call, and every other field is zeroed or the window procedure below.
        unsafe {
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(window_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: GetModuleHandleW(std::ptr::null()),
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: class.as_ptr(),
            };
            RegisterClassW(&raw const wc);
        }
    }

    /// Window procedure for the reply window: keep a copy of each reply and
    /// let the pumping thread pick it up.
    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> isize {
        if message == WM_COPYDATA {
            // SAFETY: WM_COPYDATA lparam points at a COPYDATASTRUCT whose
            // buffer the sender owns for the duration of this synchronous call.
            let cds = unsafe { &*(lparam as *const COPYDATASTRUCT) };
            let data = if cds.cbData == 0 || cds.lpData.is_null() {
                Vec::new()
            } else {
                // SAFETY: lpData and cbData describe the reply buffer the
                // header promises; copying within this call is safe.
                let slice = unsafe {
                    std::slice::from_raw_parts(cds.lpData.cast::<u8>(), cds.cbData as usize)
                };
                slice.to_vec()
            };
            REPLY.with(|slot| *slot.borrow_mut() = Some(data));
            return 1;
        }
        // SAFETY: forwarding unhandled messages with their original
        // parameters to DefWindowProcW is the documented default contract.
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }
}

#[cfg(not(windows))]
mod ipc {
    pub(super) fn reply_window(_slot: &mut usize) -> i32 {
        -1
    }

    pub(super) fn copydata(
        slot: &mut usize,
        _class: &str,
        _tag: usize,
        _payload: &[u8],
    ) -> Option<Vec<u8>> {
        *slot = 0;
        None
    }

    pub(super) fn close(slot: &mut usize) {
        *slot = 0;
    }
}

struct TextCell {
    x: i32,
    y: i32,
    ptr: i32,
    len: i32,
    fg: i32,
    bg: i32,
    flags: u8,
}

fn set_text(caller: &mut Caller<'_, HostState>, cell: TextCell) {
    if cell.x < 0 || cell.y < 0 || cell.ptr < 0 || cell.len <= 0 {
        return;
    }
    let Some(text) = read_guest_str(caller, cell.ptr as usize, cell.len as usize) else {
        return;
    };
    let fg = ColorRole::from_i32(cell.fg);
    let bg = ColorRole::from_i32(cell.bg);
    let surface = Arc::make_mut(&mut caller.data_mut().surface);
    for (offset, ch) in text.chars().enumerate() {
        surface.set_styled(
            cell.x as usize + offset,
            cell.y as usize,
            ch,
            fg,
            bg,
            cell.flags,
        );
    }
}

fn read_guest_bytes(caller: &Caller<'_, HostState>, ptr: usize, len: usize) -> Option<Vec<u8>> {
    let len = len.min(MAX_STORAGE_WRITE);
    let memory = caller.get_export("memory")?.into_memory()?;
    let data = memory.data(caller);
    let end = ptr.checked_add(len)?;
    let slice = data.get(ptr..end)?;
    Some(slice.to_vec())
}

fn read_guest_str(caller: &Caller<'_, HostState>, ptr: usize, len: usize) -> Option<String> {
    let len = len.min(MAX_GUEST_STRING);
    let memory = caller.get_export("memory")?.into_memory()?;
    let data = memory.data(caller);
    let end = ptr.checked_add(len)?;
    let slice = data.get(ptr..end)?;
    std::str::from_utf8(slice).ok().map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_plugin_dir(label: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "blitz-wasm-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn host_enforces_custom_tabs_permission_and_fuel_limits() {
        let loop_wat = r#"
            (module
              (memory (export "memory") 1)
              (func (export "blitz_render")
                (loop $spin (br $spin))))
        "#;
        let dir = temp_plugin_dir("permissions");
        let granted = [Permission::CustomTabs];
        let denied = WasmTabHost::new(loop_wat.as_bytes(), 20, 10, 1, &[], "test", &dir);
        assert!(matches!(
            denied,
            Err(WasmError::PermissionDenied(Permission::CustomTabs))
        ));

        let trapped = WasmTabHost::new(loop_wat.as_bytes(), 20, 10, 1, &granted, "test", &dir);
        assert!(matches!(trapped, Err(WasmError::Trap(_))));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn host_gates_keyboard_and_timer_callbacks_on_explicit_permissions() {
        let wat = r#"
            (module
              (import "blitz" "clear" (func $clear (param i32)))
              (import "blitz" "set_cell" (func $set_cell (param i32 i32 i32 i32 i32)))
              (memory (export "memory") 1)
              (global $keys (mut i32) (i32.const 0))
              (global $ticks (mut i32) (i32.const 0))
              (func (export "blitz_key") (param i32)
                (global.set $keys (i32.add (global.get $keys) (i32.const 1))))
              (func (export "blitz_tick") (param i32)
                (global.set $ticks (i32.add (global.get $ticks) (i32.const 1))))
              (func (export "blitz_render")
                (call $clear (i32.const 0))
                (call $set_cell (i32.const 0) (i32.const 0)
                  (i32.add (i32.const 48) (global.get $keys)) (i32.const 1) (i32.const 0))
                (call $set_cell (i32.const 1) (i32.const 0)
                  (i32.add (i32.const 48) (global.get $ticks)) (i32.const 1) (i32.const 0))))
        "#;
        let dir = temp_plugin_dir("keyboard");
        let mut host = WasmTabHost::new(
            wat.as_bytes(),
            10,
            4,
            42,
            &[Permission::CustomTabs],
            "test",
            &dir,
        )
        .expect("loads");
        assert!(!host.key(PluginKey::Up).expect("no-op"));
        assert!(!host.tick(100).expect("no-op"));
        assert_eq!(host.surface().row(0)[0].ch, '0');
        assert_eq!(host.surface().row(0)[1].ch, '0');

        host.set_permissions(&[
            Permission::CustomTabs,
            Permission::KeyboardInput,
            Permission::Timers,
        ]);
        assert!(host.key(PluginKey::Up).expect("handled"));
        assert!(host.tick(100).expect("handled"));
        assert_eq!(host.surface().row(0)[0].ch, '1');
        assert_eq!(host.surface().row(0)[1].ch, '1');
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    #[cfg(windows)]
    fn bar_search_reports_hits_and_gates_ipc_on_permission() {
        let wat = r#"
            (module
              (import "blitz" "ipc_reply_window" (func $hwnd (result i32)))
              (import "blitz" "ipc_copydata"
                (func $copydata (param i32 i32 i32 i32 i32 i32 i32) (result i32)))
              (import "blitz" "bar_result" (func $result (param i32 i32 i32)))
              (memory (export "memory") 1)
              (data (i32.const 2048) "some\\path")
              (data (i32.const 2100) "NO_SUCH_CLASS_BLITZ")
              (data (i32.const 2200) "xxxx")
              (func (export "blitz_alloc") (param i32) (result i32) (i32.const 1024))
              (func (export "blitz_bar_search") (param i32 i32)
                (local $h i32)
                (local $r i32)
                (local.set $h (call $hwnd))
                (local.set $r (call $copydata
                  (i32.const 2100) (i32.const 19) (i32.const 18)
                  (i32.const 2200) (i32.const 4)
                  (i32.const 3000) (i32.const 16)))
                (call $result (i32.const 2048) (i32.const 9)
                  (i32.and
                    (i32.ne (local.get $h) (i32.const -1))
                    (i32.eq (local.get $r) (i32.const -1))))))
        "#;
        let dir = temp_plugin_dir("barsearch");
        let granted =
            BarSearchProgram::compile(wat.as_bytes(), &[Permission::LocalIpc], "test", &dir)
                .expect("compiles");
        assert_eq!(
            granted.search("query").expect("searches"),
            [BarHit {
                path: "some\\path".into(),
                folder: true,
            }]
        );
        let denied =
            BarSearchProgram::compile(wat.as_bytes(), &[], "test", &dir).expect("compiles");
        assert_eq!(
            denied.search("query").expect("searches"),
            [BarHit {
                path: "some\\path".into(),
                folder: false,
            }]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn storage_is_private_and_requires_the_filesystem_permission() {
        let wat = r#"
            (module
              (import "blitz" "storage_write" (func $write (param i32 i32 i32 i32) (result i32)))
              (import "blitz" "storage_read" (func $read (param i32 i32 i32 i32 i32) (result i32)))
              (import "blitz" "clear" (func $clear (param i32)))
              (import "blitz" "set_cell" (func $set_cell (param i32 i32 i32 i32 i32)))
              (memory (export "memory") 1)
              (data (i32.const 0) "state.txt")
              (data (i32.const 32) "hello")
              (func (export "blitz_render")
                (call $clear (i32.const 0))
                (call $set_cell (i32.const 0) (i32.const 0)
                  (i32.load8_u (i32.const 64)) (i32.const 1) (i32.const 0)))
              (func (export "blitz_reload")
                (drop (call $write (i32.const 0) (i32.const 9)
                  (i32.const 32) (i32.const 5)))
                (drop (call $read (i32.const 0) (i32.const 9)
                  (i32.const 0) (i32.const 64) (i32.const 5)))))
        "#;
        let dir = temp_plugin_dir("storage");
        let mut host = WasmTabHost::new(
            wat.as_bytes(),
            4,
            2,
            1,
            &[Permission::CustomTabs],
            "test.plugin",
            &dir,
        )
        .expect("loads");
        assert!(
            !dir.join("state.txt").exists(),
            "no access without permission"
        );
        host.set_permissions(&[
            Permission::CustomTabs,
            Permission::Filesystem,
            Permission::KeyboardInput,
        ]);
        host.render().expect("explicit render");
        assert!(
            !dir.join("state.txt").exists(),
            "callback does not run without caller"
        );
        host.notify("blitz_reload").expect("callback");
        assert_eq!(fs::read(dir.join("state.txt")).expect("written"), b"hello");
        assert_eq!(host.surface().row(0)[0].ch, 'h');

        // A traversal path is rejected even with permission.
        let escape = r#"
            (module
              (import "blitz" "storage_write" (func $write (param i32 i32 i32 i32) (result i32)))
              (memory (export "memory") 1)
              (data (i32.const 0) "../escape")
              (data (i32.const 32) "bad")
              (func (export "blitz_render"))
              (func (export "blitz_escape")
                (drop (call $write (i32.const 0) (i32.const 9)
                  (i32.const 32) (i32.const 3)))))
        "#;
        let mut escape_host = WasmTabHost::new(
            escape.as_bytes(),
            4,
            2,
            1,
            &[
                Permission::CustomTabs,
                Permission::Filesystem,
                Permission::KeyboardInput,
            ],
            "test.plugin",
            &dir,
        )
        .expect("loads");
        escape_host.notify("blitz_escape").expect("callback");
        assert!(!dir.parent().expect("parent").join("escape").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn plugin_action_queue_is_bounded() {
        let wat = r#"
            (module
              (import "blitz" "copy_text" (func $copy (param i32 i32)))
              (memory (export "memory") 1)
              (data (i32.const 0) "x")
              (func (export "blitz_render"))
              (func (export "blitz_spam")
                (local $i i32)
                (loop $loop
                  (call $copy (i32.const 0) (i32.const 1))
                  (local.set $i (i32.add (local.get $i) (i32.const 1)))
                  (br_if $loop (i32.lt_u (local.get $i) (i32.const 500))))))
        "#;
        let dir = temp_plugin_dir("actions");
        let mut host = WasmTabHost::new(
            wat.as_bytes(),
            4,
            2,
            1,
            &[Permission::CustomTabs, Permission::KeyboardInput],
            "test",
            &dir,
        )
        .expect("loads");
        host.notify("blitz_spam").expect("callback");
        let actions = host.take_actions();
        assert_eq!(actions.len(), MAX_PENDING_ACTIONS);
        assert!(
            actions
                .iter()
                .all(|action| matches!(action, PluginAction::CopyText(text) if text == "x"))
        );
        assert!(host.take_actions().is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn storage_refuses_symlink_escapes() {
        use std::os::unix::fs::symlink;

        let dir = temp_plugin_dir("links");
        let outside = temp_plugin_dir("outside");
        fs::write(outside.join("secret.txt"), b"secret").expect("secret");
        symlink(&outside, dir.join("link")).expect("directory link");
        symlink(outside.join("secret.txt"), dir.join("state.txt")).expect("file link");
        let wat = r#"
            (module
              (import "blitz" "storage_read" (func $read (param i32 i32 i32 i32 i32) (result i32)))
              (import "blitz" "storage_write" (func $write (param i32 i32 i32 i32) (result i32)))
              (memory (export "memory") 1)
              (data (i32.const 0) "link/secret.txt")
              (data (i32.const 32) "link/new.txt")
              (data (i32.const 64) "state.txt")
              (data (i32.const 128) "changed")
              (func (export "blitz_render"))
              (func (export "blitz_probe")
                (drop (call $read (i32.const 0) (i32.const 15) (i32.const 0)
                  (i32.const 256) (i32.const 16)))
                (drop (call $write (i32.const 32) (i32.const 12)
                  (i32.const 128) (i32.const 7)))
                (drop (call $write (i32.const 64) (i32.const 9)
                  (i32.const 128) (i32.const 7)))))
        "#;
        let mut host = WasmTabHost::new(
            wat.as_bytes(),
            4,
            2,
            1,
            &[
                Permission::CustomTabs,
                Permission::Filesystem,
                Permission::KeyboardInput,
            ],
            "test.plugin",
            &dir,
        )
        .expect("loads");
        host.notify("blitz_probe").expect("callback");
        assert_eq!(
            fs::read(outside.join("secret.txt")).expect("unchanged"),
            b"secret"
        );
        assert!(!outside.join("new.txt").exists());
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn rejected_deep_writes_do_not_create_directories() {
        let root = temp_plugin_dir("depth").join("storage");
        let path = format!("{}file", "a/".repeat(MAX_STORAGE_DEPTH + 1));
        assert!(checked_storage_path(&root, &path, true).is_none());
        assert!(!root.exists());
    }

    #[test]
    fn storage_has_a_total_quota() {
        let wat = r#"
            (module
              (import "blitz" "storage_write" (func $write (param i32 i32 i32 i32) (result i32)))
              (memory (export "memory") 1)
              (data (i32.const 0) "a.bin")
              (data (i32.const 16) "b.bin")
              (data (i32.const 32) "c.bin")
              (func (export "blitz_render"))
              (func (export "blitz_fill")
                (drop (memory.grow (i32.const 511)))
                (drop (call $write (i32.const 0) (i32.const 5) (i32.const 1024)
                  (i32.const 8388608)))
                (drop (call $write (i32.const 16) (i32.const 5) (i32.const 1024)
                  (i32.const 8388608)))
                (drop (call $write (i32.const 32) (i32.const 5) (i32.const 1024)
                  (i32.const 1)))))
        "#;
        let dir = temp_plugin_dir("quota");
        let mut host = WasmTabHost::new(
            wat.as_bytes(),
            4,
            2,
            1,
            &[
                Permission::CustomTabs,
                Permission::Filesystem,
                Permission::KeyboardInput,
            ],
            "test.plugin",
            &dir,
        )
        .expect("loads");
        host.notify("blitz_fill").expect("callback");
        assert_eq!(
            fs::metadata(dir.join("a.bin")).expect("first").len(),
            MAX_STORAGE_WRITE as u64
        );
        assert_eq!(
            fs::metadata(dir.join("b.bin")).expect("second").len(),
            MAX_STORAGE_WRITE as u64
        );
        assert!(!dir.join("c.bin").exists());
        fs::write(dir.join("legacy.bin"), [1]).expect("legacy data");
        fs::write(dir.join("c.bin"), [2, 3]).expect("legacy file");
        host.notify("blitz_fill").expect("shrink existing file");
        assert_eq!(fs::metadata(dir.join("c.bin")).expect("shrunk").len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn surface_snapshots_do_not_change_until_the_next_render() {
        let wat = r#"
            (module
              (import "blitz" "set_cell" (func $set (param i32 i32 i32 i32 i32)))
              (memory (export "memory") 1)
              (global $n (mut i32) (i32.const 0))
              (func (export "blitz_key") (param i32)
                (global.set $n (i32.add (global.get $n) (i32.const 1))))
              (func (export "blitz_render")
                (call $set (i32.const 0) (i32.const 0)
                  (i32.add (i32.const 48) (global.get $n)) (i32.const 1) (i32.const 0))))
        "#;
        let dir = temp_plugin_dir("snapshots");
        let mut host = WasmTabHost::new(
            wat.as_bytes(),
            4,
            2,
            1,
            &[Permission::CustomTabs, Permission::KeyboardInput],
            "test",
            &dir,
        )
        .expect("loads");
        let before = host.surface_shared();
        assert_eq!(before.row(0)[0].ch, '0');
        host.key(PluginKey::Up).expect("key");
        assert_eq!(before.row(0)[0].ch, '0');
        assert_eq!(host.surface_shared().row(0)[0].ch, '1');
        let _ = fs::remove_dir_all(&dir);
    }
}
