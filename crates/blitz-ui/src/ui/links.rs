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
        let inside = if start.row == end.row {
            cell.row == start.row && (start.col..=end.col).contains(&cell.col)
        } else if cell.row == start.row {
            cell.col >= start.col
        } else if cell.row == end.row {
            cell.col <= end.col
        } else {
            cell.row > start.row && cell.row < end.row
        };
        self.tab == tab && inside && matches(frame, self.link.cells, &self.link.text)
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
    for run in runs.iter() {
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

/// The address, OSC 8 hyperlink, or path written at `cell`, whether or not the path exists.
/// Supports explicit OSC 8 hyperlinks and heuristic links spanning soft-wrapped rows.
pub fn find(frame: &Frame, cell: Cell, cwd: Option<&Path>) -> Option<Link> {
    // 1. Explicit OSC 8 hyperlink takes precedence over heuristic word scanning.
    if let Some(uri) = frame
        .rows
        .get(cell.row)
        .and_then(|runs| {
            runs.iter()
                .find(|r| r.col <= cell.col && cell.col < r.col + r.width)
        })
        .and_then(|r| r.hyperlink.as_deref())
    {
        let (start, end) = hyperlink_span(frame, cell, uri);
        let text = frame.text_between(start, end);
        let target = hyperlink_target(uri)?;
        return Some(Link {
            cells: (start, end),
            text,
            target,
        });
    }

    // 2. Join soft-wrapped rows around `cell.row` so wrapped URLs/paths match intact.
    let (start_row, end_row) = wrapped_line_bounds(frame, cell.row);
    let (start, end, word) = if start_row == end_row {
        let (s, e) = frame.word_at(cell);
        let (s, e) = (Cell::new(s, cell.row), Cell::new(e, cell.row));
        (s, e, frame.text_between(s, e))
    } else {
        find_wrapped_word(frame, start_row, end_row, cell)?
    };

    let text = word.trim_end_matches(['.', ':', '!', '?']);
    let trim_len = word.len() - text.len();
    if text.is_empty() {
        return None;
    }
    let end = if trim_len == 0 {
        end
    } else if start.row == end.row {
        Cell::new(end.col.checked_sub(trim_len)?, end.row)
    } else {
        step_back(frame, end, trim_len)?
    };
    if cell > end || cell < start {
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

/// Where an OSC 8 hyperlink leads. Its text can hide the address, and the system would run a
/// program named as one, so only web and mail addresses and files on this computer are followed.
fn hyperlink_target(uri: &str) -> Option<Target> {
    let (scheme, rest) = uri.split_once(':')?;
    if scheme.eq_ignore_ascii_case("file") {
        return local_file_url(rest.strip_prefix("//")?).map(Target::Path);
    }
    ["http", "https", "mailto"]
        .iter()
        .any(|allowed| scheme.eq_ignore_ascii_case(allowed))
        .then(|| Target::Url(uri.to_owned()))
}

/// The path of a `file://` address after its `//`. A network path is refused, since looking it
/// up would already contact the other computer.
fn local_file_url(rest: &str) -> Option<PathBuf> {
    let path = percent_decode(&rest[rest.find('/')?..])?;
    if path.replace('\\', "/").starts_with("//") {
        return None;
    }
    if cfg!(windows) {
        let path = path.strip_prefix('/')?;
        (path.as_bytes().get(1) == Some(&b':')).then(|| PathBuf::from(path))
    } else {
        Some(PathBuf::from(path))
    }
}

fn percent_decode(text: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let escaped = (byte == b'%')
            .then(|| tail.first_chunk::<2>())
            .flatten()
            .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        match escaped {
            Some(decoded) => {
                bytes.push(decoded);
                rest = &tail[2..];
            }
            None => {
                bytes.push(byte);
                rest = tail;
            }
        }
    }
    String::from_utf8(bytes).ok()
}
fn wrapped_line_bounds(frame: &Frame, row: usize) -> (usize, usize) {
    let mut start = row;
    while start > 0 && frame.wrapped_rows.get(start - 1).copied().unwrap_or(false) {
        start -= 1;
    }
    let mut end = row;
    while end + 1 < frame.rows.len() && frame.wrapped_rows.get(end).copied().unwrap_or(false) {
        end += 1;
    }
    (start, end)
}

fn hyperlink_span(frame: &Frame, cell: Cell, uri: &str) -> (Cell, Cell) {
    let (min_row, max_row) = wrapped_line_bounds(frame, cell.row);
    let mut start = cell;
    let mut end = cell;
    // Walk backward across contiguous runs with the same hyperlink URI.
    'back: for r in (min_row..=cell.row).rev() {
        let Some(runs) = frame.rows.get(r) else {
            break;
        };
        let mut found_in_row = false;
        let limit_col = if r == cell.row { cell.col } else { usize::MAX };
        let mut row_start = None;
        for run in runs.iter().rev() {
            if run.col > limit_col {
                continue;
            }
            if run.hyperlink.as_deref() == Some(uri) {
                if let Some(prev) = row_start
                    && run.col + run.width != prev
                {
                    break 'back;
                }
                row_start = Some(run.col);
                start = Cell::new(run.col, r);
                found_in_row = true;
            } else if found_in_row || r == cell.row {
                break 'back;
            }
        }
        if !found_in_row {
            break;
        }
    }
    // Walk forward across contiguous runs with the same hyperlink URI.
    'fwd: for r in cell.row..=max_row {
        let Some(runs) = frame.rows.get(r) else {
            break;
        };
        let mut found_in_row = false;
        let min_col = if r == cell.row { cell.col } else { 0 };
        let mut row_end = None;
        for run in runs.iter() {
            if run.col + run.width <= min_col {
                continue;
            }
            if run.hyperlink.as_deref() == Some(uri) {
                if let Some(prev) = row_end
                    && run.col != prev
                {
                    break 'fwd;
                }
                row_end = Some(run.col + run.width);
                end = Cell::new((run.col + run.width).saturating_sub(1), r);
                found_in_row = true;
            } else if found_in_row || r == cell.row {
                break 'fwd;
            }
        }
        if !found_in_row {
            break;
        }
    }
    (start, end)
}

fn find_wrapped_word(
    frame: &Frame,
    start_row: usize,
    end_row: usize,
    cell: Cell,
) -> Option<(Cell, Cell, String)> {
    let mut chars: Vec<(Cell, char)> = Vec::new();
    for r in start_row..=end_row {
        let Some(runs) = frame.rows.get(r) else {
            continue;
        };
        let mut col = 0;
        for run in runs.iter() {
            for gap in col..run.col {
                chars.push((Cell::new(gap, r), ' '));
            }
            if run.uniform() {
                for (i, ch) in run.text.chars().enumerate() {
                    chars.push((Cell::new(run.col + i, r), ch));
                }
            } else {
                for ch in run.text.chars() {
                    chars.push((Cell::new(run.col, r), ch));
                }
            }
            col = run.col + run.width;
        }
    }
    let idx = chars.iter().position(|(c, _)| *c == cell)?;
    let is_sep = |ch: char| {
        ch.is_whitespace()
            || matches!(
                ch,
                '(' | ')' | '[' | ']' | '<' | '>' | '\'' | '"' | '`' | ',' | ';'
            )
    };
    if is_sep(chars[idx].1) {
        return None;
    }
    let mut left = idx;
    while left > 0 && !is_sep(chars[left - 1].1) {
        left -= 1;
    }
    let mut right = idx;
    while right + 1 < chars.len() && !is_sep(chars[right + 1].1) {
        right += 1;
    }
    let word: String = chars[left..=right].iter().map(|(_, ch)| *ch).collect();
    Some((chars[left].0, chars[right].0, word))
}

fn step_back(frame: &Frame, mut cell: Cell, count: usize) -> Option<Cell> {
    for _ in 0..count {
        if cell.col > 0 {
            cell.col -= 1;
        } else {
            cell.row = cell.row.checked_sub(1)?;
            let last_col = frame
                .rows
                .get(cell.row)?
                .last()
                .map(|r| (r.col + r.width).saturating_sub(1))?;
            cell.col = last_col;
        }
    }
    Some(cell)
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
            rows: vec![
                vec![blitz_core::Run {
                    width: line.chars().count(),
                    text: line.into(),
                    ..blitz_core::Run::default()
                }]
                .into(),
            ],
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

    #[test]
    fn hyperlinks_cannot_run_programs_or_reach_the_network() {
        for uri in [
            "calc.exe",
            r"C:\Windows\System32\calc.exe",
            r"\\server\share\tool.exe",
            "ms-msdt:/id PCWDiagnostic",
            "javascript:alert(1)",
            "file:////server/share/tool.exe",
            "file:///%5C%5Cserver/share",
            "file://server",
        ] {
            assert_eq!(hyperlink_target(uri), None, "{uri}");
        }
        for uri in [
            "https://blitz.dev",
            "HTTP://blitz.dev",
            "mailto:a@blitz.dev",
        ] {
            assert_eq!(hyperlink_target(uri), Some(Target::Url(uri.into())));
        }
        // The scheme's case must not turn a file into an address for the system to run.
        let shouting = hyperlink_target("FILE:///C:/Windows/notepad.exe");
        assert!(matches!(shouting, Some(Target::Path(_))));
        #[cfg(windows)]
        let (uri, path) = ("file://host/C:/My%20Files/a%.txt", "C:/My Files/a%.txt");
        #[cfg(not(windows))]
        let (uri, path) = ("file://host/tmp/My%20Files/a%.txt", "/tmp/My Files/a%.txt");
        assert_eq!(hyperlink_target(uri), Some(Target::Path(path.into())));
    }

    #[test]
    fn finds_osc8_hyperlinks_and_wrapped_urls() {
        let osc8 = Frame {
            rows: vec![
                vec![blitz_core::Run {
                    col: 2,
                    width: 4,
                    text: "docs".into(),
                    hyperlink: Some("https://example.com/docs".into()),
                    ..blitz_core::Run::default()
                }]
                .into(),
            ],
            ..Frame::default()
        };
        let found = find(&osc8, Cell::new(3, 0), None).expect("osc8 link");
        assert_eq!(found.target, Target::Url("https://example.com/docs".into()));
        assert_eq!(found.cells, (Cell::new(2, 0), Cell::new(5, 0)));

        let wrapped = Frame {
            rows: vec![
                vec![blitz_core::Run {
                    col: 0,
                    width: 12,
                    text: "see https://".into(),
                    ..blitz_core::Run::default()
                }]
                .into(),
                vec![blitz_core::Run {
                    col: 0,
                    width: 11,
                    text: "example.com".into(),
                    ..blitz_core::Run::default()
                }]
                .into(),
            ],
            wrapped_rows: vec![true, false],
            ..Frame::default()
        };
        let found = find(&wrapped, Cell::new(2, 1), None).expect("wrapped url");
        assert_eq!(found.target, Target::Url("https://example.com".into()));
        assert_eq!(found.cells, (Cell::new(4, 0), Cell::new(10, 1)));
    }
}
