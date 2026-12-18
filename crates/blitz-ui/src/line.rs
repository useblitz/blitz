//! What is typed at the prompt, read from the screen instead of from the shell.
//!
//! The first key after Enter arrives with the cursor right behind the prompt. Remembering that
//! column and the prompt's own text is enough to find the typed line again, in any shell and
//! over SSH, even after the shell redraws its prompt elsewhere. Keys that could leave text
//! behind the cursor, or whose effect depends on the shell's bindings, make the line unknown
//! until the next Enter: a missing answer is better than a wrong one. Keystrokes are not kept.

use blitz_core::{Cell, Frame, Key, Mods};

/// Rows a typed line may wrap over.
const MAX_ROWS: usize = 20;

/// What input does to the typed line, as far as Blitz can tell from outside.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Input {
    /// Leaves the cursor behind what was typed.
    Edit,
    /// Ends the line, so the next key starts another.
    Submit,
    /// May move the cursor into the line, or do something the shell defines.
    Other,
}

impl Input {
    pub fn key(key: Key, mods: Mods) -> Self {
        match key {
            Key::Enter if !mods.shift && !mods.alt => Self::Submit,
            Key::Backspace
            | Key::Tab
            | Key::ArrowUp
            | Key::ArrowDown
            | Key::ArrowRight
            | Key::End
            | Key::Delete
            | Key::Escape => Self::Edit,
            _ => Self::Other,
        }
    }

    pub fn bytes(bytes: &[u8]) -> Self {
        match bytes {
            // Ctrl+C and Ctrl+D leave the line. Ctrl+U and Ctrl+W delete back from the cursor,
            // Ctrl+E goes to the end, and Ctrl+L only redraws.
            [3 | 4] => Self::Submit,
            [5 | 12 | 21 | 23] => Self::Edit,
            [1..=31] => Self::Other,
            // Bracketed, a line feed is part of the text instead of an Enter.
            [27, b'[', b'2', b'0', b'0', b'~', ..] if !bytes.contains(&b'\n') => Self::Edit,
            [27, ..] => Self::Other,
            _ if bytes.contains(&b'\r') => Self::Submit,
            _ => Self::Edit,
        }
    }
}

/// Where a tab's typed line starts.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum Line {
    #[default]
    Unknown,
    /// Nothing typed since an Enter pressed with the cursor here, by history row.
    Fresh(Option<Cell>),
    /// The text typed behind this prompt.
    Open { prompt: String, col: usize },
}

/// The columns before `end` of a row, with blanks for unwritten cells.
fn text(frame: &Frame, row: usize, cols: std::ops::Range<usize>) -> String {
    let mut out = String::new();
    let mut at = cols.start;
    for run in frame.rows.get(row).into_iter().flatten() {
        let part = run.slice(&cols);
        if !part.is_empty() {
            let start = run.col.max(cols.start);
            out.extend(std::iter::repeat_n(' ', start.saturating_sub(at)));
            out.push_str(part);
            at = (run.col + run.width).min(cols.end);
        }
    }
    out.extend(std::iter::repeat_n(' ', cols.end.saturating_sub(at)));
    out
}

/// The cursor by history row.
fn cursor(frame: &Frame) -> Option<Cell> {
    let (col, row) = frame.cursor?;
    Some(Cell::new(col, row + frame.top()))
}

impl Line {
    /// The prompt the cursor waits behind, if the Enter before it has taken effect.
    fn prompt(&self, frame: &Frame) -> Option<(String, usize)> {
        let Self::Fresh(entered) = self else {
            return None;
        };
        let at = cursor(frame)?;
        if frame.full_screen || frame.command_running || *entered == Some(at) {
            return None;
        }
        let prompt = text(frame, at.row - frame.top(), 0..at.col);
        (!prompt.trim().is_empty()).then_some((prompt, at.col))
    }

    /// Notes input about to be sent, given the screen it was typed at.
    pub fn input(&mut self, frame: &Frame, input: Input) {
        match input {
            Input::Submit => *self = Self::Fresh(cursor(frame)),
            Input::Other => *self = Self::Unknown,
            Input::Edit => {
                if matches!(self, Self::Fresh(_)) {
                    *self = self
                        .prompt(frame)
                        .map_or(Self::Unknown, |(prompt, col)| Self::Open { prompt, col });
                }
            }
        }
    }

    /// The text between the prompt and the cursor, or nothing when Blitz cannot tell.
    /// Suggestions shells show behind the cursor are not part of it.
    pub fn read(&self, frame: &Frame, columns: usize) -> Option<String> {
        if self.prompt(frame).is_some() {
            return Some(String::new());
        }
        let Self::Open { prompt, col } = self else {
            return None;
        };
        if frame.full_screen || frame.command_running {
            return None;
        }
        let (end, last) = frame.cursor?;
        // The nearest one above the cursor: a redrawn prompt leaves older ones behind.
        let first = (last.saturating_sub(MAX_ROWS)..=last)
            .rev()
            .find(|&row| text(frame, row, 0..*col) == *prompt)?;
        if first == last {
            return (end >= *col).then(|| text(frame, last, *col..end));
        }
        let mut line = String::new();
        for row in first..last {
            // A row that ends early was not wrapped, so what follows is something else.
            let width = frame.rows[row].last().map_or(0, |run| run.col + run.width);
            if width + 1 < columns {
                return None;
            }
            let start = if row == first { *col } else { 0 };
            line.push_str(&text(frame, row, start..width.max(start)));
        }
        line.push_str(&text(frame, last, 0..end));
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blitz_core::{Run, View};

    fn frame(rows: &[&str], cursor: (usize, usize)) -> Frame {
        Frame {
            rows: rows
                .iter()
                .map(|row| {
                    vec![Run {
                        col: 0,
                        width: row.chars().count(),
                        text: (*row).into(),
                        fg: None,
                        bg: None,
                        fg_source: None,
                        bg_source: None,
                        bold: false,
                        italic: false,
                        underline: false,
                    }]
                })
                .collect(),
            cursor: Some(cursor),
            view: Some(View {
                top: 0,
                total: rows.len(),
            }),
            ..Frame::default()
        }
    }

    #[test]
    fn reads_what_is_typed_behind_any_prompt() {
        let mut line = Line::Fresh(None);
        let empty = frame(&["PS C:\\> "], (8, 0));
        assert_eq!(line.read(&empty, 40).as_deref(), Some(""));
        line.input(&empty, Input::Edit);
        // A suggestion follows the cursor.
        let typed = frame(&["PS C:\\> git status"], (12, 0));
        assert_eq!(line.read(&typed, 40).as_deref(), Some("git "));
        // Deleting into the prompt cannot happen, but a program may put the cursor there.
        assert_eq!(line.read(&frame(&["PS C:\\> "], (3, 0)), 40), None);
    }

    #[test]
    fn follows_a_prompt_that_was_redrawn_and_a_line_that_wraps() {
        let mut line = Line::Fresh(None);
        line.input(&frame(&["$ "], (2, 0)), Input::Edit);
        let listed = frame(&["$ ca", "cargo  cat", "$ ca"], (4, 2));
        assert_eq!(line.read(&listed, 12).as_deref(), Some("ca"));
        let wrapped = frame(&["$ echo aaaaa", "bbb"], (3, 1));
        assert_eq!(line.read(&wrapped, 12).as_deref(), Some("echo aaaaabbb"));
        let output = frame(&["$ sleep 5", "working"], (7, 1));
        assert_eq!(line.read(&output, 12), None);
    }

    #[test]
    fn typing_ahead_of_the_prompt_is_not_mistaken_for_a_line() {
        let mut line = Line::Fresh(None);
        let typed = frame(&["$ sleep 5"], (9, 0));
        line.input(&typed, Input::Submit);
        // The Enter has not reached the screen yet.
        let mut early = line.clone();
        early.input(&typed, Input::Edit);
        assert_eq!(early, Line::Unknown);
        // The command runs and shows no prompt.
        let running = frame(&["$ sleep 5", ""], (0, 1));
        assert_eq!(line.read(&running, 20), None);
        line.input(&running, Input::Edit);
        assert_eq!(line, Line::Unknown);
        // The next Enter starts over.
        line.input(&running, Input::Submit);
        let next = frame(&["$ sleep 5", "", "$ "], (2, 2));
        assert_eq!(line.read(&next, 20).as_deref(), Some(""));
    }

    #[test]
    fn programs_and_cursor_movement_make_the_line_unknown() {
        let prompt = frame(&["$ "], (2, 0));
        let mut line = Line::Fresh(None);
        line.input(&prompt, Input::Edit);
        let mut editor = prompt.clone();
        editor.full_screen = true;
        assert_eq!(line.read(&editor, 20), None);
        line.input(&prompt, Input::key(Key::ArrowLeft, Mods::default()));
        assert_eq!(line.read(&prompt, 20), None);
    }

    #[test]
    fn input_is_sorted_by_what_it_leaves_behind_the_cursor() {
        use Input::{Edit, Other, Submit};
        for (bytes, expected) in [
            (&b"ls"[..], Edit),
            (b"\x03", Submit),
            (b"\x01", Other),
            (b"\x12", Other),
            (b"\x15", Edit),
            (b"\x1bb", Other),
            (b"a\rb", Submit),
            (b"\x1b[200~ls\x1b[201~", Edit),
            (b"\x1b[200~a\nb\x1b[201~", Other),
        ] {
            assert_eq!(Input::bytes(bytes), expected, "{bytes:?}");
        }
        let shift = Mods {
            shift: true,
            ..Mods::default()
        };
        assert_eq!(Input::key(Key::Enter, Mods::default()), Submit);
        assert_eq!(Input::key(Key::Enter, shift), Other);
    }
}
