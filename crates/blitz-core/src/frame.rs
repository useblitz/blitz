//! What a session shows and what a frontend sends it, independent of the terminal engine.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// An immutable snapshot of the visible terminal grid.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Frame {
    /// Selected match (one-based) and total. None indicates an invalid pattern.
    pub matches: Option<(usize, usize)>,
    /// Visible search spans as row, column, width and current flag.
    pub highlights: Vec<(usize, usize, usize, bool)>,
    /// Runs per row, including blank rows.
    pub rows: Vec<Vec<Run>>,
    /// Visible cursor in zero-based columns and rows.
    pub cursor: Option<(usize, usize)>,
    /// Session status on exit or failure.
    pub error: Option<String>,
    /// The shell exited. Launch failures leave this unset.
    pub ended: bool,
    /// The shell's exit code, when the platform reported one.
    pub exit_code: Option<u32>,
    /// Sanitized OSC window title.
    pub title: String,
    /// Wrap clipboard text in paste delimiters.
    pub bracketed: bool,
    /// Use application cursor sequences.
    pub application: bool,
    /// The local directory the shell last reported through OSC 7.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// Local shell process to check for active jobs before closing.
    pub shell_pid: Option<u32>,
    /// Shell integration reported command execution without a subsequent prompt or exit.
    #[serde(default)]
    pub command_running: bool,
    /// A full-screen program is running on the alternate screen.
    #[serde(default)]
    pub full_screen: bool,
    /// Where `rows` sit in the session's history. Full-screen programs have none, and servers
    /// that predate it never say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<View>,
}

/// The visible part of a session's history, in rows from its oldest.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct View {
    /// The history row shown first.
    pub top: usize,
    /// All rows, the screen included.
    pub total: usize,
}

/// A background as cells carry it: its theme slot, if any, and its RGB fallback.
pub type Background = (Option<ColorSource>, u32);

/// A theme-relative color. RGB fallbacks keep frames readable by older clients.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum ColorSource {
    /// Standard and bright ANSI colors, slots 0 through 15.
    Ansi(u8),
    /// Default text in reverse video.
    Foreground,
    /// Default background in reverse video.
    Background,
}

/// Adjacent cells with matching attributes. A run either holds one character per cell, or a
/// single cell whose grapheme is wide or spans several characters.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct Run {
    /// Left edge in cells.
    pub col: usize,
    /// Number of occupied cells.
    pub width: usize,
    /// Displayable text, without control sequences.
    pub text: String,
    /// Foreground RGB, or the theme default.
    pub fg: Option<u32>,
    /// Background RGB, or the theme default.
    pub bg: Option<u32>,
    /// When present, resolve this against the active theme before using the RGB fallback.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fg_source: Option<ColorSource>,
    /// Theme-relative background, including inverse text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg_source: Option<ColorSource>,
    /// Bold face.
    pub bold: bool,
    /// Italic face.
    pub italic: bool,
    /// Underlined text.
    pub underline: bool,
}

/// A cell position in zero-based columns and rows, of the viewport unless stated otherwise.
#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
pub struct Cell {
    /// Row first, so positions order the way text reads.
    pub row: usize,
    /// Column within the row.
    pub col: usize,
}

impl Cell {
    /// Creates a position from a column and a row.
    pub fn new(col: usize, row: usize) -> Self {
        Self { row, col }
    }
}

impl Run {
    /// True when every cell holds exactly one character.
    pub fn uniform(&self) -> bool {
        if self.text.is_ascii() {
            self.text.len() == self.width
        } else {
            self.text.chars().count() == self.width
        }
    }

    /// The text of the run's cells that fall in `cols`.
    pub fn slice(&self, cols: &std::ops::Range<usize>) -> &str {
        let (start, end) = (
            cols.start.max(self.col),
            cols.end.min(self.col + self.width),
        );
        if start >= end {
            return "";
        }
        if self.text.is_ascii() {
            if self.text.len() != self.width {
                return &self.text;
            }
            return &self.text[start - self.col..end - self.col];
        }
        let mut count = 0;
        let mut start_byte = self.text.len();
        let mut end_byte = self.text.len();
        for (byte, _) in self.text.char_indices() {
            if count == start - self.col {
                start_byte = byte;
            }
            if count == end - self.col {
                end_byte = byte;
            }
            count += 1;
        }
        if count != self.width {
            return &self.text;
        }
        &self.text[start_byte..end_byte]
    }
}

impl Frame {
    /// The background a full-screen program fills its window with: the one on at least half of
    /// the cells. A `previous` answer stands while any of it shows, so a dialog covering it
    /// changes nothing until another background takes over.
    pub fn canvas(&self, columns: usize, previous: Option<Background>) -> Option<Background> {
        if !self.full_screen {
            return None;
        }
        let mut areas: Vec<(Background, usize)> = Vec::new();
        for run in self.rows.iter().flatten() {
            let Some(bg) = run.bg.map(|rgb| (run.bg_source, rgb)) else {
                continue;
            };
            match areas.iter_mut().find(|(known, _)| *known == bg) {
                Some((_, area)) => *area += run.width,
                None => areas.push((bg, run.width)),
            }
        }
        let (largest, area) = areas.iter().copied().max_by_key(|&(_, area)| area)?;
        if area * 2 >= columns * self.rows.len() {
            return Some(largest);
        }
        previous.filter(|previous| areas.iter().any(|(known, _)| known == previous))
    }

    /// The history row shown first, or zero without a history.
    pub fn top(&self) -> usize {
        self.view.map_or(0, |view| view.top)
    }

    /// Whether the newest rows show, so that new output moves the view.
    pub fn at_bottom(&self) -> bool {
        self.view
            .is_none_or(|view| view.top + self.rows.len() >= view.total)
    }

    /// Plain text for copying the viewport, preserving gaps between runs.
    pub fn text(&self) -> String {
        let end = Cell::new(usize::MAX - 1, self.rows.len().saturating_sub(1));
        self.text_between(Cell::default(), end)
    }

    /// Plain text from `start` through `end`, both inclusive, in reading order. Rows end
    /// without trailing spaces and join with line feeds.
    pub fn text_between(&self, start: Cell, end: Cell) -> String {
        let (start, end) = (start.min(end), start.max(end));
        let mut result = String::new();
        for row in start.row..=end.row.min(self.rows.len().saturating_sub(1)) {
            let Some(runs) = self.rows.get(row) else {
                break;
            };
            let first = if row == start.row { start.col } else { 0 };
            let last = if row == end.row {
                end.col
            } else {
                usize::MAX - 1
            };
            let cols = first..last + 1;
            let mut at = first;
            for run in runs {
                let text = run.slice(&cols);
                if text.is_empty() {
                    continue;
                }
                result.extend(std::iter::repeat_n(' ', run.col.saturating_sub(at)));
                result.push_str(text);
                at = (run.col + run.width).min(cols.end);
            }
            result.truncate(result.trim_end_matches(' ').len());
            if row < end.row {
                result.push('\n');
            }
        }
        result.truncate(result.trim_end_matches('\n').len());
        result
    }

    /// The columns of the word under a cell, inclusive. Whitespace and common delimiters
    /// end a word. A cell outside any word selects itself.
    pub fn word_at(&self, cell: Cell) -> (usize, usize) {
        let Some(runs) = self.rows.get(cell.row) else {
            return (cell.col, cell.col);
        };
        // Most prompts and logs are ASCII. Scan outwards from the pointer. Fall
        // through if the word could continue across a style boundary.
        if let Some(run) = runs
            .iter()
            .find(|r| (r.col..r.col + r.width).contains(&cell.col))
            && run.text.len() == run.width
            && run.text.is_ascii()
        {
            let bytes = run.text.as_bytes();
            let i = cell.col - run.col;
            let separator =
                |b: u8| char::from(b).is_whitespace() || DELIMITERS.contains(char::from(b));
            if separator(bytes[i]) {
                return (cell.col, cell.col);
            }
            let mut left = i;
            let mut right = i;
            while left > 0 && !separator(bytes[left - 1]) {
                left -= 1;
            }
            while right + 1 < bytes.len() && !separator(bytes[right + 1]) {
                right += 1;
            }
            if runs.len() == 1 || (left > 0 && right + 1 < bytes.len()) {
                return (run.col + left, run.col + right);
            }
        }
        let mut start: Option<usize> = None;
        let mut end = 0usize;
        let mut next = 0usize;
        for run in runs {
            if run.col > next
                && let Some(first) = start
            {
                if (first..=end).contains(&cell.col) {
                    return (first, end);
                }
                start = None;
            }
            let width = run.col + run.width;
            if run.uniform() {
                for (i, ch) in run.text.chars().enumerate() {
                    let col = run.col + i;
                    if ch.is_whitespace() || DELIMITERS.contains(ch) {
                        if let Some(first) = start {
                            if (first..=end).contains(&cell.col) {
                                return (first, end);
                            }
                            start = None;
                        }
                        if col == cell.col {
                            return (cell.col, cell.col);
                        }
                    } else {
                        if start.is_none() {
                            start = Some(col);
                        }
                        end = col;
                    }
                    next = col + 1;
                }
            } else {
                let word = !run.text.trim().is_empty() && width > run.col;
                if word {
                    if start.is_none() {
                        start = Some(run.col);
                    }
                    end = width - 1;
                } else {
                    if let Some(first) = start {
                        if (first..=end).contains(&cell.col) {
                            return (first, end);
                        }
                        start = None;
                    }
                    if (run.col..width).contains(&cell.col) {
                        return (cell.col, cell.col);
                    }
                }
                next = width;
            }
        }
        if let Some(first) = start
            && (first..=end).contains(&cell.col)
        {
            return (first, end);
        }
        (cell.col, cell.col)
    }
}

/// Characters that end a word for double-click selection, as in Windows Terminal.
const DELIMITERS: &str = "()[]{}<>'\"`,;|│";

/// A key the frontend cannot express as text. The session encodes it against the modes the
/// running program set, such as application cursor keys.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Key {
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Insert,
    ArrowLeft,
    ArrowRight,
    ArrowDown,
    ArrowUp,
    Home,
    End,
    PageUp,
    PageDown,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
}

/// Modifiers held with a [`Key`].
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Mods {
    /// Shift.
    pub shift: bool,
    /// Control.
    pub ctrl: bool,
    /// Alt, or Option on macOS.
    pub alt: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(rows: &[&[(usize, u32)]]) -> Frame {
        let run = |&(width, rgb): &(usize, u32)| Run {
            col: 0,
            width,
            text: " ".repeat(width),
            fg: None,
            bg: Some(rgb),
            fg_source: None,
            bg_source: None,
            bold: false,
            italic: false,
            underline: false,
        };
        Frame {
            rows: rows
                .iter()
                .map(|row| row.iter().map(run).collect())
                .collect(),
            full_screen: true,
            ..Frame::default()
        }
    }

    #[test]
    fn a_canvas_is_the_background_most_cells_share() {
        let canvas = Some((None, 1));
        let mut f = frame(&[&[(10, 1)], &[(6, 1), (4, 2)]]);
        assert_eq!(f.canvas(10, None), canvas);
        f.full_screen = false;
        assert_eq!(f.canvas(10, canvas), None);

        // Highlights on an otherwise plain screen are not a canvas.
        assert_eq!(frame(&[&[(4, 2)], &[]]).canvas(10, None), None);
    }

    #[test]
    fn a_dialog_does_not_end_a_canvas() {
        let canvas = Some((None, 1));
        let covered = frame(&[&[(3, 1), (4, 2), (3, 3)]]);
        assert_eq!(covered.canvas(10, None), None);
        assert_eq!(covered.canvas(10, canvas), canvas);
        assert_eq!(frame(&[&[(10, 2)]]).canvas(10, canvas), Some((None, 2)));
        assert_eq!(frame(&[&[(4, 2)]]).canvas(10, canvas), None);
    }

    fn run(col: usize, width: usize, text: &str) -> Run {
        Run {
            col,
            width,
            text: text.into(),
            fg: None,
            bg: None,
            fg_source: None,
            bg_source: None,
            bold: false,
            italic: false,
            underline: false,
        }
    }

    fn row(runs: Vec<Run>) -> Frame {
        Frame {
            rows: vec![runs],
            ..Frame::default()
        }
    }

    #[test]
    fn runs_slice_ascii_and_wide_text() {
        let ascii = run(2, 4, "abcd");
        assert_eq!(ascii.slice(&(0..10)), "abcd");
        assert_eq!(ascii.slice(&(3..5)), "bc");
        let wide = run(1, 2, "界");
        assert_eq!(wide.slice(&(0..5)), "界");
    }

    #[test]
    fn words_stop_at_delimiters_gaps_and_blank_wide_cells() {
        let f = row(vec![run(0, 7, "foo;bar")]);
        assert_eq!(f.word_at(Cell::new(1, 0)), (0, 2));
        assert_eq!(f.word_at(Cell::new(4, 0)), (4, 6));

        let gapped = row(vec![run(0, 2, "ab"), run(4, 2, "cd")]);
        assert_eq!(gapped.word_at(Cell::new(1, 0)), (0, 1));
        assert_eq!(gapped.word_at(Cell::new(2, 0)), (2, 2));
        assert_eq!(gapped.word_at(Cell::new(5, 0)), (4, 5));

        let wide = row(vec![run(1, 2, "界"), run(3, 1, " ")]);
        assert_eq!(wide.word_at(Cell::new(2, 0)), (1, 2));
        assert_eq!(wide.word_at(Cell::new(3, 0)), (3, 3));
    }
}
