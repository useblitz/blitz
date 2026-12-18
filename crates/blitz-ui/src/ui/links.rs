//! Links in terminal output: web addresses, files and folders, opened with a plain click.
//!
//! VS Code's terminal and Windows Terminal underline a link under the pointer, and Blitz does
//! the same. Neither Element nor Affect UI has terminal links. A path counts as a link only once
//! it is known to exist, which is checked off the UI thread.

use std::path::{Path, PathBuf};

use blitz_core::{Cell, Frame, TabId};
use gpui::{AppContext, Context};

use crate::Blitz;

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Url(String),
    Path(PathBuf),
}

/// A possible link and the cells it covers, first to last and inclusive.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub cells: (Cell, Cell),
    text: String,
    pub target: Target,
}

/// The link under the pointer.
pub struct Hover {
    tab: TabId,
    link: Link,
    /// Paths stay plain until they are found.
    exists: bool,
}

impl Hover {
    pub fn within(&self, tab: TabId) -> bool {
        self.tab == tab
    }

    /// The cells to mark in `tab`, while `frame` still shows the link there.
    pub fn cells(&self, tab: TabId, frame: &Frame) -> Option<(Cell, Cell)> {
        let cells = self.link.cells;
        (self.exists && self.tab == tab && matches(frame, cells, &self.link.text)).then_some(cells)
    }

    /// Whether `cell` is still part of the hovered link in `frame`, whether or not its path
    /// exists yet.
    pub fn covers(&self, tab: TabId, frame: &Frame, cell: Cell) -> bool {
        let (start, end) = self.link.cells;
        self.tab == tab
            && cell.row == start.row
            && (start.col..=end.col).contains(&cell.col)
            && matches(frame, self.link.cells, &self.link.text)
    }
}

/// Whether the cells still contain `text`, without copying the row out of the frame.
fn matches(frame: &Frame, cells: (Cell, Cell), text: &str) -> bool {
    let (start, end) = cells;
    if start.row != end.row {
        return frame.text_between(start, end) == text;
    }
    let Some(runs) = frame.rows.get(start.row) else {
        return text.is_empty();
    };
    let cols = start.col..end.col.saturating_add(1);
    let mut at = start.col;
    let mut want = text.chars();
    let mut same = |actual: char| match want.next() {
        Some(expected) => actual == expected,
        None => actual == ' ',
    };
    for run in runs {
        let slice = run.slice(&cols);
        if slice.is_empty() {
            continue;
        }
        if !(0..run.col.saturating_sub(at)).all(|_| same(' ')) {
            return false;
        }
        if !slice.chars().all(&mut same) {
            return false;
        }
        at = (run.col + run.width).min(cols.end);
    }
    want.next().is_none()
}

/// The address or path written at `cell`, whether or not the path exists.
pub fn find(frame: &Frame, cell: Cell, cwd: Option<&Path>) -> Option<Link> {
    let (start, end) = frame.word_at(cell);
    let (start, end) = (Cell::new(start, cell.row), Cell::new(end, cell.row));
    let word = frame.text_between(start, end);
    let text = word.trim_end_matches(['.', ':', '!', '?']);
    // Only single-cell punctuation is cut, so bytes are columns.
    let end = Cell::new(end.col.checked_sub(word.len() - text.len())?, end.row);
    if text.is_empty() || cell > end {
        return None;
    }
    let target = if text.starts_with("https://") || text.starts_with("http://") {
        Target::Url(text.to_owned())
    } else {
        Target::Path(local(text, cwd)?)
    };
    Some(Link {
        cells: (start, end),
        text: text.to_owned(),
        target,
    })
}

fn local(text: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    let mut name = text;
    // Compiler locations end in a line and a column.
    for _ in 0..2 {
        if let Some((file, number)) = name.rsplit_once(':')
            && number.parse::<u32>().is_ok()
        {
            name = file;
        }
    }
    if name.is_empty() || name.contains("://") || name.replace('\\', "/").starts_with("//") {
        return None;
    }
    if let Some(rest) = name.strip_prefix("~/").or(name.strip_prefix("~\\")) {
        return Some(std::env::home_dir()?.join(rest));
    }
    let path = Path::new(name);
    if path.is_absolute() {
        return Some(path.to_owned());
    }
    if path.has_root() || name.contains(':') {
        return None;
    }
    Some(cwd?.join(path))
}

fn exists(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() || meta.is_dir())
}

/// Marks the link under the pointer, or clears the mark.
pub fn hover(app: &mut Blitz, id: TabId, link: Option<Link>, cx: &mut Context<Blitz>) {
    let same = match (&app.ui.link, &link) {
        (None, None) => true,
        (Some(old), Some(new)) => old.tab == id && old.link == *new,
        _ => false,
    };
    if same {
        return;
    }
    let path = match link.as_ref().map(|link| &link.target) {
        Some(Target::Path(path)) => Some(path.clone()),
        _ => None,
    };
    let marked = app.ui.link.as_ref().is_some_and(|hover| hover.exists);
    let marks = link.is_some() && path.is_none();
    app.ui.link = link.map(|link| Hover {
        tab: id,
        link,
        exists: path.is_none(),
    });
    if marked || marks {
        cx.notify();
    }
    if let Some(path) = path {
        cx.spawn(async move |view, cx| {
            let checked = path.clone();
            if cx.background_spawn(async move { exists(&checked) }).await {
                let _ = view.update(cx, |app, cx| {
                    if let Some(hover) = &mut app.ui.link
                        && hover.tab == id
                        && hover.link.target == Target::Path(path)
                    {
                        hover.exists = true;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
}

/// Opens a link in its default application, as the `open` command does. A file that would run
/// is shown in the file manager instead, because a stray click must never start a program.
pub fn open(target: Target, cx: &mut Context<Blitz>) {
    let path = match target {
        Target::Url(url) => return cx.open_url(&url),
        Target::Path(path) => path,
    };
    cx.spawn(async move |_, cx| {
        let found = cx
            .background_spawn(async move {
                // ShellExecute wants a normalized path.
                let path = std::path::absolute(path).ok()?;
                exists(&path).then(|| {
                    let runs = runs(&path);
                    (path, runs)
                })
            })
            .await;
        if let Some((path, runs)) = found {
            cx.update(|cx| {
                if runs {
                    cx.reveal_path(&path);
                } else {
                    cx.open_with_system(&path);
                }
            });
        }
    })
    .detach();
}

/// Extensions that Windows, macOS or a Linux desktop may run on open.
const RUNNABLE: &[&str] = &[
    "exe",
    "com",
    "bat",
    "cmd",
    "ps1",
    "vbs",
    "vbe",
    "js",
    "jse",
    "wsf",
    "wsh",
    "hta",
    "msi",
    "msp",
    "msc",
    "scr",
    "pif",
    "cpl",
    "lnk",
    "url",
    "reg",
    "jar",
    "py",
    "pyw",
    "pyz",
    "pyzw",
    "rb",
    "pl",
    "application",
    "appref-ms",
    "gadget",
    "settingcontent-ms",
    "app",
    "command",
    "terminal",
    "tool",
    "workflow",
    "desktop",
    "appimage",
    "run",
];

/// Whether opening `path` could run it. Symbolic links are judged by what they point at.
fn runs(path: &Path) -> bool {
    let Ok(real) = path.canonicalize() else {
        return true;
    };
    let listed = |path: &Path| {
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| RUNNABLE.contains(&ext.to_ascii_lowercase().as_str()))
    };
    if real.is_dir() {
        // macOS applications are folders.
        return cfg!(target_os = "macos") && listed(&real);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if std::fs::metadata(&real).is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0) {
            return true;
        }
    }
    listed(path) || listed(&real)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(line: &str) -> Frame {
        Frame {
            rows: vec![vec![blitz_core::Run {
                col: 0,
                width: line.chars().count(),
                text: line.into(),
                fg: None,
                bg: None,
                fg_source: None,
                bg_source: None,
                bold: false,
                italic: false,
                underline: false,
            }]],
            ..Frame::default()
        }
    }

    #[test]
    fn compiler_locations_need_a_known_directory() {
        let cwd = Path::new("project");
        assert_eq!(
            local("src/main.rs:13:7", Some(cwd)),
            Some(cwd.join("src/main.rs"))
        );
        assert_eq!(local("file.rs", None), None);
        assert_eq!(local("ssh://host", Some(cwd)), None);
        assert_eq!(local(r"\\host\share", Some(cwd)), None);
        assert!(local("~/notes.txt", None).is_some_and(|path| path.is_absolute()));
    }

    #[test]
    fn links_cover_their_text_without_closing_punctuation() {
        let f = frame("see (https://blitz.dev/a?b=1). or main.rs: done");
        let link = find(&f, Cell::new(10, 0), None).expect("an address");
        assert_eq!(link.cells, (Cell::new(5, 0), Cell::new(27, 0)));
        assert_eq!(link.target, Target::Url("https://blitz.dev/a?b=1".into()));

        let cwd = Path::new("project");
        let link = find(&f, Cell::new(34, 0), Some(cwd)).expect("a file name");
        assert_eq!(link.target, Target::Path(cwd.join("main.rs")));
        // The colon after the name and the space before it are not part of the link.
        assert_eq!(find(&f, Cell::new(41, 0), Some(cwd)), None);
        assert_eq!(find(&f, Cell::new(33, 0), Some(cwd)), None);
    }

    #[test]
    fn a_hover_ends_when_its_text_changes() {
        let f = frame("https://blitz.dev");
        let link = find(&f, Cell::new(0, 0), None).expect("an address");
        let hover = Hover {
            tab: TabId(1),
            link,
            exists: true,
        };
        assert!(hover.cells(TabId(1), &f).is_some());
        assert_eq!(hover.cells(TabId(2), &f), None);
        assert_eq!(hover.cells(TabId(1), &frame("something else here")), None);
    }

    #[test]
    fn hover_covers_its_cells_without_copying_and_ignores_trailing_spaces() {
        let f = frame("abc  ");
        let link = Link {
            cells: (Cell::new(0, 0), Cell::new(4, 0)),
            text: "abc".into(),
            target: Target::Url("https://blitz.dev".into()),
        };
        let hover = Hover {
            tab: TabId(1),
            link,
            exists: true,
        };
        assert!(hover.covers(TabId(1), &f, Cell::new(4, 0)));
        assert!(!hover.covers(TabId(1), &f, Cell::new(5, 0)));
        assert!(!hover.covers(TabId(1), &frame("xyz  "), Cell::new(0, 0)));
    }

    #[test]
    fn documents_open_and_programs_do_not() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("blitz-links-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        for (name, expected) in [("a.txt", false), ("a.BAT", true), ("a.py", true)] {
            let file = dir.join(name);
            std::fs::write(&file, "")?;
            assert_eq!(runs(&file), expected, "{name}");
        }
        assert!(!runs(&dir));
        std::fs::remove_dir_all(&dir)
    }
}
