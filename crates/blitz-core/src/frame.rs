//! What a session shows and what a frontend sends it, independent of the terminal engine.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// One row of the grid as runs. Frames share the rows that did not change, so copying a frame
/// costs one reference count per row.
pub type Row = Arc<[Run]>;

/// Keeps default values off the wire, which most fields of most frames and runs hold.
fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// An immutable snapshot of the visible terminal grid.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Frame {
    /// Selected match (one-based) and total. None indicates an invalid pattern.
    #[serde(skip_serializing_if = "is_default")]
    pub matches: Option<(usize, usize)>,
    /// Visible search spans as row, column, width and current flag.
    #[serde(skip_serializing_if = "is_default")]
    pub highlights: Vec<(usize, usize, usize, bool)>,
    /// Runs per row, including blank rows.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<Row>,
    /// Visible cursor in zero-based columns and rows.
    #[serde(skip_serializing_if = "is_default")]
    pub cursor: Option<(usize, usize)>,
    /// Session status on exit or failure.
    #[serde(skip_serializing_if = "is_default")]
    pub error: Option<String>,
    /// The shell exited. Launch failures leave this unset.
    #[serde(skip_serializing_if = "is_default")]
    pub ended: bool,
    /// The shell's exit code, when the platform reported one.
    #[serde(skip_serializing_if = "is_default")]
    pub exit_code: Option<u32>,
    /// Sanitized OSC window title.
    #[serde(skip_serializing_if = "is_default")]
    pub title: String,
    /// Wrap clipboard text in paste delimiters.
    #[serde(skip_serializing_if = "is_default")]
    pub bracketed: bool,
    /// Use application cursor sequences.
    #[serde(skip_serializing_if = "is_default")]
    pub application: bool,
    /// The local directory the shell last reported through OSC 7.
    #[serde(skip_serializing_if = "is_default")]
    pub cwd: Option<PathBuf>,
    /// Local shell process to check for active jobs before closing.
    #[serde(skip_serializing_if = "is_default")]
    pub shell_pid: Option<u32>,
    /// Shell integration reported command execution without a subsequent prompt or exit.
    #[serde(skip_serializing_if = "is_default")]
    pub command_running: bool,
    /// A full-screen program is running on the alternate screen.
    #[serde(skip_serializing_if = "is_default")]
    pub full_screen: bool,
    /// The running program has mouse tracking enabled.
    #[serde(skip_serializing_if = "is_default")]
    pub mouse_tracking: bool,
    /// Where `rows` sit in the session's history. Full-screen programs have none.
    #[serde(skip_serializing_if = "is_default")]
    pub view: Option<View>,
    /// Per-row flag indicating that `rows[i]` soft-wraps onto `rows[i + 1]`.
    #[serde(skip_serializing_if = "is_default")]
    pub wrapped_rows: Vec<bool>,
    /// Inline graphics placements visible on this frame.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImagePlacement>,
}

/// Decoded pixels of an inline image, shared by every frame that shows it.
#[derive(Eq, PartialEq)]
pub struct ImageData {
    /// Pixel width.
    pub width: u32,
    /// Pixel height.
    pub height: u32,
    /// RGBA8 pixels, row by row.
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for ImageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ImageData({}x{})", self.width, self.height)
    }
}

/// A rectangle of viewport cells.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CellRect {
    /// Left column.
    pub col: usize,
    /// Top row.
    pub row: isize,
    /// Width in cells.
    pub width: usize,
    /// Height in cells.
    pub height: usize,
}

/// An inline image placement positioned in viewport cell coordinates.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ImagePlacement {
    /// Identifies the image within its session.
    pub id: u64,
    /// Left column of the image.
    pub col: usize,
    /// Top row of the image, negative when it has partially scrolled off the top.
    pub row: isize,
    /// Drawn width in terminal pixels.
    pub width: u32,
    /// Drawn height in terminal pixels.
    pub height: u32,
    /// The terminal's cell width, in the pixels `width` is measured in.
    pub cell_width: u16,
    /// The terminal's cell height, in the pixels `height` is measured in.
    pub cell_height: u16,
    /// Drawing layer (negative = below text, zero or positive = above text).
    #[serde(default)]
    pub z_index: i32,
    /// The cells that still show the image, where text has not been written over it. Empty means
    /// all of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clip: Vec<CellRect>,
    /// The pixels. The session protocol sends them apart from the frame, once per attachment.
    #[serde(skip)]
    pub data: Option<std::sync::Arc<ImageData>>,
}
/// Underline decoration style for a terminal run.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub enum UnderlineStyle {
    /// No underline.
    #[default]
    None,
    /// A single straight line.
    Single,
    /// Two parallel straight lines.
    Double,
    /// A wavy/curly line (commonly used for diagnostics).
    Curly,
    /// A dotted line.
    Dotted,
    /// A dashed line.
    Dashed,
}

/// Mouse action sent to a terminal session with mouse tracking enabled.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum MouseAction {
    /// A button was pressed.
    Press,
    /// A button was released.
    Release,
    /// The pointer moved.
    Motion,
}

/// Mouse button sent to a terminal session with mouse tracking enabled.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum MouseButton {
    /// Primary (left) button.
    Left,
    /// Middle (wheel) button.
    Middle,
    /// Secondary (right) button.
    Right,
    /// Browser back button.
    Back,
    /// Browser forward button.
    Forward,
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
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Run {
    /// Left edge in cells.
    #[serde(skip_serializing_if = "is_default")]
    pub col: usize,
    /// Number of occupied cells.
    #[serde(skip_serializing_if = "is_default")]
    pub width: usize,
    /// Displayable text, without control sequences.
    #[serde(skip_serializing_if = "is_default")]
    pub text: String,
    /// Foreground RGB, or the theme default.
    #[serde(skip_serializing_if = "is_default")]
    pub fg: Option<u32>,
    /// Background RGB, or the theme default.
    #[serde(skip_serializing_if = "is_default")]
    pub bg: Option<u32>,
    /// When present, resolve this against the active theme before using the RGB fallback.
    #[serde(skip_serializing_if = "is_default")]
    pub fg_source: Option<ColorSource>,
    /// Theme-relative background, including inverse text.
    #[serde(skip_serializing_if = "is_default")]
    pub bg_source: Option<ColorSource>,
    /// Bold face.
    #[serde(skip_serializing_if = "is_default")]
    pub bold: bool,
    /// Italic face.
    #[serde(skip_serializing_if = "is_default")]
    pub italic: bool,
    /// Underline decoration, if any.
    #[serde(skip_serializing_if = "is_default")]
    pub underline_style: UnderlineStyle,
    /// Explicit underline RGB color, when set by the running program.
    #[serde(skip_serializing_if = "is_default")]
    pub underline_color: Option<u32>,
    /// Struck-through text.
    #[serde(skip_serializing_if = "is_default")]
    pub strikethrough: bool,
    /// Faint/dim text.
    #[serde(skip_serializing_if = "is_default")]
    pub faint: bool,
    /// Blinking text.
    #[serde(skip_serializing_if = "is_default")]
    pub blink: bool,
    /// Overlined text.
    #[serde(skip_serializing_if = "is_default")]
    pub overline: bool,
    /// Sanitized OSC 8 hyperlink URI covering this run.
    #[serde(skip_serializing_if = "is_default")]
    pub hyperlink: Option<String>,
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
        for run in self.rows.iter().flat_map(|row| row.iter()) {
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
            for run in runs.iter() {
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
        for run in runs.iter() {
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
            width,
            text: " ".repeat(width),
            bg: Some(rgb),
            ..Run::default()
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
            ..Run::default()
        }
    }

    fn row(runs: Vec<Run>) -> Frame {
        Frame {
            rows: vec![runs.into()],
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
