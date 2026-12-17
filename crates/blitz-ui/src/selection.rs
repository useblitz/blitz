//! Text selection in the terminal viewport.
//!
//! A selection grows from an anchor in units of cells, words or lines, like Windows Terminal
//! and most desktop text views: a press anchors, a drag extends, double-click selects a word
//! and triple-click a line. Positions are viewport cells, so scrolling or typing clears it.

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
    head: Cell,
}

/// The last column index, standing in for "to the end of the row".
const ROW_END: usize = usize::MAX - 1;

fn span(frame: &Frame, cell: Cell, unit: Unit) -> (Cell, Cell) {
    match unit {
        Unit::Cell => (cell, cell),
        Unit::Word => {
            let (start, end) = frame.word_at(cell);
            (Cell::new(start, cell.row), Cell::new(end, cell.row))
        }
        Unit::Line => (Cell::new(0, cell.row), Cell::new(ROW_END, cell.row)),
    }
}

impl Selection {
    pub fn new(frame: &Frame, cell: Cell, unit: Unit) -> Self {
        Self {
            unit,
            anchor: span(frame, cell, unit),
            head: cell,
        }
    }

    pub fn extend(&mut self, cell: Cell) {
        self.head = cell;
    }

    /// The selected cells, first to last and inclusive, or `None` while a plain press has
    /// not moved off its cell.
    pub fn range(&self, frame: &Frame) -> Option<(Cell, Cell)> {
        if self.unit == Unit::Cell && self.head == self.anchor.0 {
            return None;
        }
        let head = span(frame, self.head, self.unit);
        Some(if head.0 < self.anchor.0 {
            (head.0, self.anchor.1)
        } else {
            (self.anchor.0, head.1.max(self.anchor.1))
        })
    }

    pub fn text(&self, frame: &Frame) -> Option<String> {
        self.range(frame)
            .map(|(start, end)| frame.text_between(start, end))
            .filter(|text| !text.is_empty())
    }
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

    #[test]
    fn a_press_without_movement_selects_nothing() {
        let f = frame("hello world");
        let mut s = Selection::new(&f, Cell::new(2, 0), Unit::Cell);
        assert_eq!(s.range(&f), None);
        s.extend(Cell::new(6, 0));
        assert_eq!(s.text(&f).as_deref(), Some("llo w"));
    }

    #[test]
    fn dragging_backward_keeps_the_anchor_cell() {
        let f = frame("hello world\nsecond line");
        let mut s = Selection::new(&f, Cell::new(3, 1), Unit::Cell);
        s.extend(Cell::new(6, 0));
        assert_eq!(s.text(&f).as_deref(), Some("world\nseco"));
    }

    #[test]
    fn word_selection_extends_by_whole_words() {
        let f = frame("one two three four");
        let mut s = Selection::new(&f, Cell::new(5, 0), Unit::Word);
        assert_eq!(s.text(&f).as_deref(), Some("two"));
        s.extend(Cell::new(10, 0));
        assert_eq!(s.text(&f).as_deref(), Some("two three"));
        s.extend(Cell::new(1, 0));
        assert_eq!(s.text(&f).as_deref(), Some("one two"));
    }

    #[test]
    fn line_selection_takes_whole_rows() {
        let f = frame("first\nsecond\nthird");
        let mut s = Selection::new(&f, Cell::new(2, 1), Unit::Line);
        s.extend(Cell::new(0, 2));
        assert_eq!(s.text(&f).as_deref(), Some("second\nthird"));
        let range = s.range(&f).expect("line selection is never empty");
        assert_eq!(row_span(range, 0, 80), None);
        assert_eq!(row_span(range, 1, 80), Some((0, 79)));
    }

    #[test]
    fn click_counts_map_to_units() {
        assert_eq!(Unit::from_clicks(1), Unit::Cell);
        assert_eq!(Unit::from_clicks(2), Unit::Word);
        assert_eq!(Unit::from_clicks(3), Unit::Line);
    }
}
