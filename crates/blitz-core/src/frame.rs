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
        self.text.chars().count() == self.width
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
        if !self.uniform() {
            return &self.text;
        }
        let offset = |col: usize| {
            self.text
                .char_indices()
                .nth(col - self.col)
                .map_or(self.text.len(), |(i, _)| i)
        };
        &self.text[offset(start)..offset(end)]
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
        let width = runs.last().map_or(0, |run| run.col + run.width);
        let mut word = vec![false; width];
        for run in runs {
            if run.uniform() {
                for (i, ch) in run.text.chars().enumerate() {
                    word[run.col + i] = !ch.is_whitespace() && !DELIMITERS.contains(ch);
                }
            } else {
                word[run.col..run.col + run.width].fill(!run.text.trim().is_empty());
            }
        }
        if !word.get(cell.col).copied().unwrap_or(false) {
            return (cell.col, cell.col);
        }
        let mut start = cell.col;
        while start > 0 && word[start - 1] {
            start -= 1;
        }
        let mut end = cell.col;
        while end + 1 < width && word[end + 1] {
            end += 1;
        }
        (start, end)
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
}
