//! Text selection in the terminal viewport.
//!
//! A selection grows from an anchor in units of cells, words or lines, like Windows Terminal
//! and most desktop text views: a press anchors, a drag extends, double-click selects a word
//! and triple-click a line. Positions count rows from the oldest in the history, so a selection
//! stays on its text while the view scrolls and can reach beyond it.

use blitz_core::{Cell, Frame};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Unit {
    Cell,
    Word,
    Line,
}

impl Unit {
    /// The unit for a press with the given click count.
    pub fn from_clicks(count: usize) -> Self {
        match count {
            0 | 1 => Self::Cell,
            2 => Self::Word,
            _ => Self::Line,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Selection {
    unit: Unit,
    /// The unit under the initial press, inclusive.
    anchor: (Cell, Cell),
    /// The unit under the pointer, inclusive.
    head: (Cell, Cell),
}

/// The last column index, standing in for "to the end of the row".
const ROW_END: usize = usize::MAX - 1;

/// The unit around a viewport cell, by history row.
fn span(frame: &Frame, cell: Cell, unit: Unit) -> (Cell, Cell) {
    let (start, end) = match unit {
        Unit::Cell => (cell, cell),
        Unit::Word => {
            let (start, end) = frame.word_at(cell);
            (Cell::new(start, cell.row), Cell::new(end, cell.row))
        }
        Unit::Line => (Cell::new(0, cell.row), Cell::new(ROW_END, cell.row)),
    };
    let lift = |cell: Cell| Cell::new(cell.col, cell.row + frame.top());
    (lift(start), lift(end))
}

impl Selection {
    pub fn new(frame: &Frame, cell: Cell, unit: Unit) -> Self {
        let anchor = span(frame, cell, unit);
        Self {
            unit,
            anchor,
            head: anchor,
        }
    }

    pub fn extend(&mut self, frame: &Frame, cell: Cell) {
        self.head = span(frame, cell, self.unit);
    }

    /// The selected cells by history row, first to last and inclusive, or `None` while a plain
    /// press has not moved off its cell.
    pub fn range(&self) -> Option<(Cell, Cell)> {
        if self.unit == Unit::Cell && self.head == self.anchor {
            return None;
        }
        Some(if self.head.0 < self.anchor.0 {
            (self.head.0, self.anchor.1)
        } else {
            (self.anchor.0, self.head.1.max(self.anchor.1))
        })
    }

    /// The selected text, as far as it is known without asking the session.
    pub fn text(&self, frame: &Frame) -> Option<Copied> {
        let (start, end) = self.range()?;
        let top = frame.top();
        if start.row < top || end.row >= top + frame.rows.len() {
            return frame.view.map(|_| Copied::Beyond(start, end));
        }
        let local = |cell: Cell| Cell::new(cell.col, cell.row - top);
        let text = frame.text_between(local(start), local(end));
        (!text.is_empty()).then_some(Copied::Visible(text))
    }
}

/// What a selection copies.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum Copied {
    Visible(String),
    /// Part of it is scrolled out of view, so only the session has the text.
    Beyond(Cell, Cell),
}
/// The selected columns of `row`, inclusive, clipped to `columns`.
pub(super) fn row_span(
    (start, end): (Cell, Cell),
    row: usize,
    columns: usize,
) -> Option<(usize, usize)> {
    if row < start.row || row > end.row || columns == 0 {
        return None;
    }
    let first = if row == start.row { start.col } else { 0 };
    let last = if row == end.row { end.col } else { ROW_END };
    (first < columns).then(|| (first, last.min(columns - 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(text: &str) -> Frame {
        use blitz_core::Run;
        Frame {
            rows: text
                .lines()
                .map(|line| {
                    vec![Run {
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
                    }]
                })
                .collect(),
            ..Frame::default()
        }
    }

    fn visible(selection: &Selection, frame: &Frame) -> Option<String> {
        match selection.text(frame)? {
            Copied::Visible(text) => Some(text),
            Copied::Beyond(..) => None,
        }
    }

    #[test]
    fn a_press_without_movement_selects_nothing() {
        let f = frame("hello world");
        let mut s = Selection::new(&f, Cell::new(2, 0), Unit::Cell);
        assert_eq!(s.range(), None);
        s.extend(&f, Cell::new(6, 0));
        assert_eq!(visible(&s, &f).as_deref(), Some("llo w"));
    }

    #[test]
    fn dragging_backward_keeps_the_anchor_cell() {
        let f = frame("hello world\nsecond line");
        let mut s = Selection::new(&f, Cell::new(3, 1), Unit::Cell);
        s.extend(&f, Cell::new(6, 0));
        assert_eq!(visible(&s, &f).as_deref(), Some("world\nseco"));
    }

    #[test]
    fn word_selection_extends_by_whole_words() {
        let f = frame("one two three four");
        let mut s = Selection::new(&f, Cell::new(5, 0), Unit::Word);
        assert_eq!(visible(&s, &f).as_deref(), Some("two"));
        s.extend(&f, Cell::new(10, 0));
        assert_eq!(visible(&s, &f).as_deref(), Some("two three"));
        s.extend(&f, Cell::new(1, 0));
        assert_eq!(visible(&s, &f).as_deref(), Some("one two"));
    }

    #[test]
    fn line_selection_takes_whole_rows() {
        let f = frame("first\nsecond\nthird");
        let mut s = Selection::new(&f, Cell::new(2, 1), Unit::Line);
        s.extend(&f, Cell::new(0, 2));
        assert_eq!(visible(&s, &f).as_deref(), Some("second\nthird"));
        let range = s.range().expect("line selection is never empty");
        assert_eq!(row_span(range, 0, 80), None);
        assert_eq!(row_span(range, 1, 80), Some((0, 79)));
    }

    #[test]
    fn a_selection_stays_on_its_text_while_the_view_scrolls() {
        use blitz_core::View;
        let at = |top, text| Frame {
            view: Some(View { top, total: 6 }),
            ..frame(text)
        };
        let bottom = at(4, "four\nfive");
        let mut s = Selection::new(&bottom, Cell::new(1, 1), Unit::Word);
        let above = at(1, "one\ntwo");
        s.extend(&above, Cell::new(0, 1));
        let (start, end) = (Cell::new(0, 2), Cell::new(3, 5));
        assert_eq!(s.range(), Some((start, end)));
        assert_eq!(s.text(&above), Some(Copied::Beyond(start, end)));
        assert_eq!(s.text(&bottom), Some(Copied::Beyond(start, end)));
        // All of it fits a taller view.
        let tall = at(2, "two\nthree\nfour\nfive");
        assert_eq!(
            visible(&s, &tall).as_deref(),
            Some("two\nthree\nfour\nfive")
        );
    }
    #[test]
    fn click_counts_map_to_units() {
        assert_eq!(Unit::from_clicks(1), Unit::Cell);
        assert_eq!(Unit::from_clicks(2), Unit::Word);
        assert_eq!(Unit::from_clicks(3), Unit::Line);
    }
}
