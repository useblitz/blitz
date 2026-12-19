use crate::output;
use blitz_core::{Cell, ColorSource, Frame, Run, View};
use ghostty_vt::{
    RenderState, Terminal, TerminalOptions,
    fmt::{Format, Formatter, FormatterOptions},
    key, mouse,
    render::{CellIterator, Dirty, RowIteration, RowIterator},
    screen::{CellContentTag, CellWide, Screen as ScreenKind},
    selection::Selection,
    style::{RgbColor, StyleColor, Underline},
    terminal::{ClipboardWritePolicy, Mode, Point, PointCoordinate},
};
use std::collections::VecDeque;

fn rgb(color: RgbColor) -> u32 {
    u32::from_be_bytes([0, color.r, color.g, color.b])
}

pub(crate) struct Screen {
    pub term: Terminal,
    state: RenderState,
    rows: RowIterator,
    cells: CellIterator,
    filter: output::Filter,
    search: Option<Search>,
    // Positions only, bounded even for a single-character search in a large history.
    search_hits: Option<Vec<(usize, usize)>>,
    cols: usize,
    cache: Vec<Vec<Run>>,
    row_matches: Vec<Option<Vec<MatchSpan>>>,
    search_generation: u64,
    built: bool,
    last_meta: Option<Meta>,
    #[cfg(test)]
    row_builds: usize,
    #[cfg(test)]
    match_scans: usize,
}

struct Search {
    origin: Option<u64>,
    regex: Option<regex::Regex>,
    current: usize,
    total: usize,
    // Physical row and byte offsets. Only keep the selected result.
    selected: Option<(usize, usize)>,
}

#[derive(Clone)]
struct MatchSpan {
    start: usize,
    col: usize,
    width: usize,
}

#[derive(PartialEq)]
struct Meta {
    command_running: bool,
    full_screen: bool,
    bracketed: bool,
    application: bool,
    title: String,
    view: Option<View>,
    cursor: Option<(usize, usize)>,
    pwd: String,
    bar_offset: usize,
    matches: Option<(usize, usize)>,
    search_selected: Option<(usize, usize)>,
    search_active: bool,
    search_generation: u64,
}

impl Screen {
    pub fn find(&mut self, pattern: String, step: i8) -> anyhow::Result<()> {
        use ghostty_vt::terminal::ScrollViewport;
        let bar = self.term.scrollbar()?;
        let origin = self.search.as_ref().map_or_else(
            || (!self.term.is_viewport_active().unwrap_or(true)).then_some(bar.offset),
            |s| s.origin,
        );
        let old_pattern = self
            .search
            .as_ref()
            .and_then(|s| s.regex.as_ref())
            .map(|re| re.as_str().to_owned());
        if pattern.is_empty() {
            self.search_hits = None;
            if self.search.take().is_some() {
                if old_pattern.is_some() {
                    self.search_generation = self.search_generation.wrapping_add(1);
                }
                self.clear_row_matches();
                self.term
                    .scroll_viewport(origin.map_or(ScrollViewport::Bottom, |row| {
                        ScrollViewport::Delta(row as isize - bar.offset as isize)
                    }));
            }
            return Ok(());
        }
        if step != 0
            && old_pattern.as_deref() == Some(&pattern)
            && let Some(hits) = &self.search_hits
            && let Some(search) = &mut self.search
        {
            if !hits.is_empty() {
                let i = (search.current as isize - 1 + isize::from(step))
                    .rem_euclid(hits.len() as isize) as usize;
                search.current = i + 1;
                search.selected = Some(hits[i]);
                let row = hits[i].0 as u64;
                if row < bar.offset || row >= bar.offset + bar.len {
                    self.term.scroll_viewport(ScrollViewport::Delta(
                        row.saturating_sub(bar.len / 2) as isize - bar.offset as isize,
                    ));
                }
            }
            return Ok(());
        }
        self.search_hits = None;
        let regex = regex::RegexBuilder::new(&pattern)
            .size_limit(2 << 20)
            .build()
            .ok();
        let new_pattern = regex.as_ref().map(|re| re.as_str().to_owned());
        if old_pattern != new_pattern {
            self.search_generation = self.search_generation.wrapping_add(1);
            self.clear_row_matches();
        }
        let mut next = Search {
            origin,
            regex,
            current: 0,
            total: 0,
            selected: None,
        };
        if let Some(re) = next.regex.as_ref() {
            let options = FormatterOptions::new()
                .with_format(Format::Plain)
                .with_unwrap(false)
                .with_trim(true);
            let bytes = Formatter::new(&self.term, options)?.format_alloc()?;
            let text = String::from_utf8_lossy(&bytes);
            let hits = || {
                text.lines().enumerate().flat_map(|(row, line)| {
                    re.find_iter(line)
                        .filter(|m| !m.is_empty())
                        .map(move |m| (row, m.start()))
                })
            };
            // A navigation step only needs the target match. Keep the first and last window
            // large enough for any i8 step, plus a direct candidate for the unwrapped index, so
            // the history is scanned once instead of twice.
            const WINDOW: usize = 128;
            let mut first = Vec::with_capacity(WINDOW);
            let mut last = VecDeque::with_capacity(WINDOW);
            let mut total = 0usize;
            let k = self
                .search
                .as_ref()
                .map(|prev| prev.current as isize - 1 + isize::from(step))
                .filter(|&k| k >= 0)
                .map(|k| k as usize);
            let mut hit_k = None;
            let mut positions = Vec::new();
            for hit in hits() {
                if total < 4096 {
                    positions.push(hit);
                }
                if total < WINDOW {
                    first.push(hit);
                }
                if last.len() == WINDOW {
                    last.pop_front();
                }
                last.push_back(hit);
                if k == Some(total) {
                    hit_k = Some(hit);
                }
                total += 1;
            }
            if total == positions.len() {
                self.search_hits = Some(positions);
            }
            let mut current = total;
            let mut selected = last.back().copied();
            if total > 0
                && step != 0
                && let Some(prev) = &self.search
            {
                let target = (prev.current as isize - 1 + isize::from(step))
                    .rem_euclid(total as isize) as usize;
                current = target + 1;
                selected = if target < first.len() {
                    first.get(target).copied()
                } else if k == Some(target) {
                    hit_k
                } else {
                    let from_end = total - target;
                    if from_end <= last.len() {
                        last.get(last.len() - from_end).copied()
                    } else {
                        // Only reachable if the match count shrank behind an old selection.
                        hits().nth(target)
                    }
                };
            }
            if let Some((row, _)) = selected {
                let row = row as u64;
                if row < bar.offset || row >= bar.offset + bar.len {
                    self.term.scroll_viewport(ScrollViewport::Delta(
                        row.saturating_sub(bar.len / 2) as isize - bar.offset as isize,
                    ));
                }
            }
            next.current = current;
            next.total = total;
            next.selected = selected;
        }
        self.search = Some(next);
        Ok(())
    }

    fn clear_row_matches(&mut self) {
        self.row_matches.fill(None);
    }

    pub fn new(cols: u16, rows: u16) -> anyhow::Result<Self> {
        let mut term = Terminal::new(TerminalOptions {
            cols,
            rows,
            max_scrollback: 8 * 1024 * 1024,
        })?;
        term.set_clipboard_write_policy(ClipboardWritePolicy::Deny);
        let rows = usize::from(rows);
        Ok(Self {
            term,
            state: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
            filter: output::Filter::default(),
            search: None,
            search_hits: None,
            cols: usize::from(cols),
            cache: vec![Vec::new(); rows],
            row_matches: vec![None; rows],
            search_generation: 0,
            built: false,
            last_meta: None,
            #[cfg(test)]
            row_builds: 0,
            #[cfg(test)]
            match_scans: 0,
        })
    }

    pub fn invalidate_search(&mut self) {
        self.search_hits = None;
    }

    /// Feed output from the PTY, normalizing sequences that would scroll the screen.
    pub fn output(&mut self, data: &mut [u8]) {
        self.invalidate_search();
        self.filter.apply(data);
        self.term.vt_write(data);
    }

    /// The input a wheel movement sends to the running program, positive `lines` being up: mouse
    /// reports when it tracks the mouse, or arrow keys on the alternate screen, which has no
    /// history of its own. None leaves the wheel to the scrollback.
    pub fn wheel(&self, lines: i32, (col, row): (u16, u16)) -> anyhow::Result<Option<Vec<u8>>> {
        let count = lines.unsigned_abs().min(MAX_WHEEL_LINES);
        let mut bytes = Vec::new();
        if self.term.is_mouse_tracking()? {
            let (cols, rows) = (u32::from(self.term.cols()?), u32::from(self.term.rows()?));
            let mut encoder = mouse::Encoder::new()?;
            // One pixel per cell, so positions are cells.
            encoder
                .set_options_from_terminal(&self.term)
                .set_size(mouse::EncoderSize {
                    screen_width: cols,
                    screen_height: rows,
                    cell_width: 1,
                    cell_height: 1,
                    padding_top: 0,
                    padding_bottom: 0,
                    padding_right: 0,
                    padding_left: 0,
                });
            let mut event = mouse::Event::new()?;
            event
                .set_action(mouse::Action::Press)
                .set_button(Some(if lines > 0 {
                    mouse::Button::Four
                } else {
                    mouse::Button::Five
                }))
                .set_position(mouse::Position {
                    x: f32::from(col) + 0.5,
                    y: f32::from(row) + 0.5,
                });
            for _ in 0..count.div_ceil(LINES_PER_REPORT) {
                encoder.encode_to_vec(&event, &mut bytes)?;
            }
            return Ok(Some(bytes));
        }
        if self.term.active_screen()? == ScreenKind::Alternate
            && self.term.mode(Mode::ALT_SCROLL)?
        {
            let mut encoder = key::Encoder::new()?;
            let mut event = key::Event::new()?;
            event.set_action(key::Action::Press).set_key(if lines > 0 {
                key::Key::ArrowUp
            } else {
                key::Key::ArrowDown
            });
            encoder.set_options_from_terminal(&self.term);
            for _ in 0..count {
                encoder.encode_to_vec(&event, &mut bytes)?;
            }
            return Ok(Some(bytes));
        }
        Ok(None)
    }

    /// The local directory the shell last reported through OSC 7.
    pub fn cwd(&self, host: Option<&str>) -> anyhow::Result<Option<std::path::PathBuf>> {
        let pwd = self.term.pwd()?.to_owned();
        Ok(Some(pwd)
            .filter(|pwd| !pwd.is_empty())
            .and_then(|url| crate::local_path(&url, host)))
    }

    fn prepare(&mut self) -> anyhow::Result<(Meta, bool)> {
        let snap = self.state.update(&self.term)?;
        let dirty = snap.dirty()?;
        let cols = usize::from(snap.cols()?);
        let rows = usize::from(snap.rows()?);
        let full_screen = self.term.active_screen()? == ScreenKind::Alternate;
        let cursor = if snap.cursor_visible()? {
            snap.cursor_viewport()?.map(|p| (p.x.into(), p.y.into()))
        } else {
            None
        };
        let meta = read_meta(
            &self.term,
            self.filter.running,
            self.search.as_ref(),
            self.search_generation,
            cursor,
            full_screen,
        )?;
        let resized = cols != self.cols || rows != self.cache.len();
        let mut rows_changed = resized;
        if resized {
            self.cols = cols;
            self.cache = vec![Vec::new(); rows];
            self.row_matches = vec![None; rows];
        }
        let full = resized || !self.built || dirty == Dirty::Full;
        if full || dirty == Dirty::Partial {
            // Keep OSC palette overrides and explicit RGB values owned by the application.
            let defaults = self.term.default_color_palette()?;
            let source = |style, resolved| match style {
                StyleColor::Palette(index)
                    if index.0 < 16 && resolved == Some(rgb(defaults.get(index))) =>
                {
                    Some(ColorSource::Ansi(index.0))
                }
                _ => None,
            };
            let mut buf = Vec::new();
            let mut lines = self.rows.update(&snap)?;
            if full {
                while let Some(row) = lines.next() {
                    let y = row.viewport_y()?;
                    if let Ok(index) = usize::try_from(y)
                        && index < self.cache.len()
                    {
                        let runs = build_row(&mut self.cells, row, &mut buf, &source)?;
                        #[cfg(test)]
                        {
                            self.row_builds += 1;
                        }
                        if self.cache[index] != runs {
                            self.cache[index] = runs;
                            self.row_matches[index] = None;
                            rows_changed = true;
                        }
                    }
                }
            } else {
                while let Some((y, row)) = lines.next_dirty() {
                    let index = usize::from(y);
                    if index < self.cache.len() {
                        let runs = build_row(&mut self.cells, row, &mut buf, &source)?;
                        #[cfg(test)]
                        {
                            self.row_builds += 1;
                        }
                        if self.cache[index] != runs {
                            self.cache[index] = runs;
                            self.row_matches[index] = None;
                            rows_changed = true;
                        }
                    }
                }
            }
            self.built = true;
        }
        snap.clean()?;
        Ok((meta, rows_changed))
    }

    fn build_frame(&mut self, meta: &Meta) -> anyhow::Result<Frame> {
        let mut frame = Frame {
            command_running: meta.command_running,
            full_screen: meta.full_screen,
            bracketed: meta.bracketed,
            application: meta.application,
            title: meta.title.clone(),
            view: meta.view,
            cursor: meta.cursor,
            matches: meta.matches,
            rows: self.cache.clone(),
            ..Default::default()
        };
        if meta.search_active
            && let Some(re) = self.search.as_ref().and_then(|s| s.regex.as_ref())
        {
            let offset = meta.bar_offset;
            for index in 0..self.cache.len() {
                if self.row_matches[index].is_none() {
                    let spans = compute_row_matches(&self.cache[index], re);
                    #[cfg(test)]
                    {
                        self.match_scans += 1;
                    }
                    self.row_matches[index] = Some(spans);
                }
                if let Some(spans) = &self.row_matches[index] {
                    for span in spans {
                        frame.highlights.push((
                            index,
                            span.col,
                            span.width,
                            meta.search_selected == Some((offset + index, span.start)),
                        ));
                    }
                }
            }
        }
        Ok(frame)
    }

    pub fn snapshot(&mut self) -> anyhow::Result<Frame> {
        let (meta, _) = self.prepare()?;
        let frame = self.build_frame(&meta)?;
        self.last_meta = Some(meta);
        Ok(frame)
    }

    /// Snapshot only when the display changed, skipping work for read-only requests and
    /// output that left the terminal image unchanged.
    pub fn snapshot_if_changed(&mut self) -> anyhow::Result<Option<Frame>> {
        let (meta, rows_changed) = self.prepare()?;
        if !rows_changed && self.last_meta.as_ref() == Some(&meta) {
            return Ok(None);
        }
        let frame = self.build_frame(&meta)?;
        self.last_meta = Some(meta);
        Ok(Some(frame))
    }

    /// Plain text from `start` through `end`, both inclusive, whose rows count from the oldest
    /// one in the history. Rows end without trailing spaces, as in [`Frame::text_between`].
    pub fn text(&self, start: Cell, end: Cell) -> anyhow::Result<String> {
        let last = Cell::new(
            usize::from(self.term.cols()?).saturating_sub(1),
            (self.term.scrollbar()?.total as usize).saturating_sub(1),
        );
        let (start, end) = (start.min(end), start.max(end));
        if start.row > last.row {
            return Ok(String::new());
        }
        let end = if end.row > last.row { last } else { end };
        let at = |cell: Cell| {
            self.term.grid_ref(Point::Screen(PointCoordinate {
                x: cell.col.min(last.col) as u16,
                y: cell.row as u32,
            }))
        };
        let selection = Selection::new(at(start)?, at(end)?, false);
        let options = FormatterOptions::new()
            .with_format(Format::Plain)
            .with_unwrap(false)
            .with_trim(true)
            .with_selection(&selection);
        let bytes = Formatter::new(&self.term, options)?.format_alloc()?;
        let text = String::from_utf8_lossy(&bytes);
        let rows: Vec<_> = text.lines().map(|row| row.trim_end_matches(' ')).collect();
        let mut text = rows.join("\n");
        text.truncate(text.trim_end_matches('\n').len());
        Ok(text)
    }

    /// Serialize the primary screen and its scrollback as VT text for a later restore. A
    /// full-screen program's alternate screen is left first, because it is the program's
    /// state rather than history, so call this only on a session that is about to end.
    pub fn export(&mut self, limit: usize) -> anyhow::Result<Export> {
        self.invalidate_search();
        let pwd = Some(self.term.pwd()?.to_owned()).filter(|pwd| !pwd.is_empty());
        if self.term.active_screen()? == ScreenKind::Alternate {
            self.term.vt_write(b"\x1b[?1049l");
        }
        let options = FormatterOptions::new()
            .with_format(Format::Vt)
            .with_unwrap(true)
            .with_trim(true);
        let bytes = Formatter::new(&self.term, options)?.format_alloc()?;
        let text = String::from_utf8_lossy(&bytes);
        let text = text.trim_end_matches(['\r', '\n', ' ']);
        // Keep the newest lines. Cutting at a line start never splits a sequence, and the
        // reset clears any style the cut line inherited.
        let mut start = text.len().saturating_sub(limit);
        if start > 0 {
            start = text[start..]
                .find('\n')
                .map_or(text.len(), |at| start + at + 1);
        }
        let history = format!("\x1b[0m{}", &text[start..]);
        Ok(Export { history, pwd })
    }

    /// Replay exported history and a muted marker, leaving the cursor on the next line. The
    /// new shell starts there: ConPTY is created to inherit the cursor, so it asks where the
    /// cursor is instead of clearing the screen.
    pub fn restore(&mut self, history: &str) {
        self.invalidate_search();
        self.term.vt_write(history.as_bytes());
        self.term
            .vt_write(format!("\x1b[0m\r\n\x1b[90m{RESTORED}\x1b[0m\r\n").as_bytes());
    }
}

fn build_row(
    cells: &mut CellIterator,
    row: &RowIteration<'_>,
    buf: &mut Vec<char>,
    source: &impl Fn(StyleColor, Option<u32>) -> Option<ColorSource>,
) -> anyhow::Result<Vec<Run>> {
    let mut cells = cells.update(row)?;
    let mut runs: Vec<Run> = Vec::new();
    let mut col = 0;
    let mut merge = false;
    while let Some(cell) = cells.next() {
        let x = col;
        col += 1;
        let len = cell.graphemes_len()?;
        let mut bg = cell.bg_color()?.map(rgb);
        let style = cell.style()?;
        if len == 0 && bg.is_none() && !style.inverse && style.underline == Underline::None {
            continue;
        }
        let raw = cell.raw_cell()?;
        let width = match raw.wide()? {
            CellWide::Narrow => 1,
            CellWide::Wide => 2,
            _ => continue,
        };
        let mut fg = cell.fg_color()?.map(rgb);
        let mut fg_source = source(style.fg_color, fg);
        // Erased cells can store their background directly, outside the style.
        let background = match raw.content_tag()? {
            CellContentTag::BgColorPalette => StyleColor::Palette(raw.bg_color_palette()?),
            CellContentTag::BgColorRgb => StyleColor::None,
            _ => style.bg_color,
        };
        let mut bg_source = source(background, bg);
        if style.inverse {
            if fg.is_none() {
                fg_source = Some(ColorSource::Foreground);
            }
            if bg.is_none() {
                bg_source = Some(ColorSource::Background);
            }
            std::mem::swap(&mut fg_source, &mut bg_source);
            (fg, bg) = (Some(bg.unwrap_or(0x121212)), Some(fg.unwrap_or(0xeeeeee)));
        }
        let underline = style.underline != Underline::None;
        // Merge only single-character narrow cells, so every merged run maps one
        // character to one column.
        let single = width == 1 && len <= 1;
        let run = if merge
            && single
            && let Some(last) = runs.last_mut()
            && last.col + last.width == x
            && last.fg == fg
            && last.bg == bg
            && last.fg_source == fg_source
            && last.bg_source == bg_source
            && last.bold == style.bold
            && last.italic == style.italic
            && last.underline == underline
        {
            last
        } else {
            runs.push(Run {
                col: x,
                width: 0,
                text: String::new(),
                fg,
                bg,
                fg_source,
                bg_source,
                bold: style.bold,
                italic: style.italic,
                underline,
            });
            runs.last_mut().expect("just appended a run")
        };
        merge = single;
        run.width += width;
        if len == 0 || style.invisible {
            run.text.extend(std::iter::repeat_n(' ', width));
        } else {
            buf.resize(len, ' ');
            cell.graphemes_buf(buf)?;
            run.text.extend(buf.iter().copied());
        }
    }
    Ok(runs)
}

fn read_meta(
    term: &Terminal,
    command_running: bool,
    search: Option<&Search>,
    search_generation: u64,
    cursor: Option<(usize, usize)>,
    full_screen: bool,
) -> anyhow::Result<Meta> {
    let bar = term.scrollbar()?;
    let (matches, search_selected, search_active) = match search {
        Some(search) if search.regex.is_some() => {
            (Some((search.current, search.total)), search.selected, true)
        }
        _ => (None, None, false),
    };
    Ok(Meta {
        command_running,
        full_screen,
        bracketed: term.mode(Mode::BRACKETED_PASTE)?,
        application: term.mode(Mode::DECCKM)?,
        title: term
            .title()
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(128)
            .collect(),
        view: (!full_screen).then_some(View {
            top: bar.offset as usize,
            total: bar.total as usize,
        }),
        cursor,
        pwd: term.pwd()?.to_owned(),
        bar_offset: bar.offset as usize,
        matches,
        search_selected,
        search_active,
        search_generation,
    })
}

fn compute_row_matches(runs: &[Run], re: &regex::Regex) -> Vec<MatchSpan> {
    use unicode_width::UnicodeWidthStr;
    let mut line = String::new();
    let mut col = 0;
    for run in runs {
        line.extend(std::iter::repeat_n(' ', run.col.saturating_sub(col)));
        line.push_str(&run.text);
        col = run.col + run.width;
    }
    let line = line.trim_end();
    let mut spans = Vec::new();
    let mut end = 0;
    let mut x = 0;
    for m in re.find_iter(line).filter(|m| !m.is_empty()) {
        x += line[end..m.start()].width();
        let width = m.as_str().width();
        spans.push(MatchSpan {
            start: m.start(),
            col: x,
            width,
        });
        end = m.end();
        x += width;
    }
    spans
}

/// Programs move about three lines per wheel report, the usual distance of one notch.
const LINES_PER_REPORT: u32 = 3;

/// The most lines one wheel event moves a program, so a wild delta cannot flood its input.
const MAX_WHEEL_LINES: u32 = 60;

/// The muted line between restored history and the new shell.
pub(crate) const RESTORED: &str = "── Restored session ──";

/// A session's history as VT text and its last reported working directory.
#[derive(Debug, Clone, Default)]
pub struct Export {
    /// Scrollback and screen with styles, newest lines kept within the size limit.
    pub history: String,
    /// The OSC 7 location, usually a `file://` URL.
    pub pwd: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_search_navigates_history_and_restores_view() -> anyhow::Result<()> {
        let mut s = Screen::new(20, 3)?;
        s.term.vt_write(b"hit one\r\n2\r\n3\r\n4\r\nhit two");
        let before = s.snapshot()?.text();
        s.find("hit".into(), 0)?;
        let frame = s.snapshot()?;
        assert_eq!(frame.matches, Some((2, 2)));
        assert_eq!(frame.highlights, [(2, 0, 3, true)]);
        s.find("hit".into(), -1)?;
        assert_eq!(s.snapshot()?.highlights, [(0, 0, 3, true)]);
        s.find(String::new(), 0)?;
        assert_eq!(s.snapshot()?.text(), before);
        Ok(())
    }

    #[test]
    fn output_search_counts_words_and_handles_invalid_patterns() -> anyhow::Result<()> {
        let mut s = Screen::new(32, 3)?;
        s.term.vt_write("界 Cat catalog CAT".as_bytes());
        let pattern = r"(?i)\bcat\b";
        s.find(pattern.into(), 0)?;
        let frame = s.snapshot()?;
        assert_eq!(frame.matches, Some((2, 2)));
        assert_eq!(frame.highlights, [(0, 3, 3, false), (0, 15, 3, true)]);
        s.find(pattern.into(), 1)?;
        assert_eq!(s.snapshot()?.matches, Some((1, 2)));
        s.find("[".into(), 0)?;
        let invalid = s.snapshot()?;
        assert!(invalid.matches.is_none() && invalid.highlights.is_empty());
        s.find("absent".into(), 0)?;
        assert_eq!(s.snapshot()?.matches, Some((0, 0)));
        Ok(())
    }

    #[test]
    fn wheel_goes_to_programs_that_want_it() -> anyhow::Result<()> {
        let mut s = Screen::new(80, 24)?;
        assert_eq!(s.wheel(3, (4, 2))?, None);

        // Full-screen programs without mouse support, such as less, scroll by arrow keys.
        s.term.vt_write(b"\x1b[?1049h");
        assert!(s.snapshot()?.full_screen);
        assert_eq!(s.wheel(2, (4, 2))?.as_deref(), Some(&b"\x1b[A\x1b[A"[..]));
        assert_eq!(s.wheel(-1, (4, 2))?.as_deref(), Some(&b"\x1b[B"[..]));
        s.term.vt_write(b"\x1b[?1h");
        assert_eq!(s.wheel(1, (4, 2))?.as_deref(), Some(&b"\x1bOA"[..]));

        // What ConPTY sends once a program reads the mouse: one report per notch.
        s.term.vt_write(b"\x1b[?1003;1006h");
        assert_eq!(s.wheel(3, (4, 2))?.as_deref(), Some(&b"\x1b[<64;5;3M"[..]));
        assert_eq!(
            s.wheel(-6, (79, 23))?.as_deref(),
            Some(&b"\x1b[<65;80;24M\x1b[<65;80;24M"[..])
        );
        s.term.vt_write(b"\x1b[?1003;1006l\x1b[?1049l");
        assert_eq!(s.wheel(3, (4, 2))?, None);
        Ok(())
    }

    #[test]
    fn progress_updates_are_visible_before_a_newline() -> anyhow::Result<()> {
        let mut screen = Screen::new(80, 3)?;
        for percent in [1, 50, 100] {
            let line = format!("[download] {percent:3}%");
            screen.output(&mut format!("\r{line}").into_bytes());
            assert!(screen.snapshot()?.text().starts_with(&line));
        }
        Ok(())
    }

    #[test]
    fn ansi_sources_survive_snapshot_without_recoloring_rgb() -> anyhow::Result<()> {
        let mut s = Screen::new(30, 3)?;
        s.term
            .vt_write(b"\x1b[31;104mA\x1b[0;7mB\x1b[0;38;5;201mC\x1b[38;2;1;2;3mD");
        let f = s.snapshot()?;
        let row = &f.rows[0];
        assert_eq!(row[0].fg_source, Some(ColorSource::Ansi(1)));
        assert_eq!(row[0].bg_source, Some(ColorSource::Ansi(12)));
        assert_eq!(row[1].fg_source, Some(ColorSource::Background));
        assert_eq!(row[1].bg_source, Some(ColorSource::Foreground));
        assert_eq!(row[2].fg_source, None);
        assert_eq!(row[3].fg_source, None);
        assert_eq!(row[3].fg, Some(0x010203));
        s.term.vt_write(b"\x1b]4;1;rgb:01/02/03\x07");
        let f = s.snapshot()?;
        assert_eq!(f.rows[0][0].fg_source, None);
        assert_eq!(f.rows[0][0].fg, Some(0x010203));
        Ok(())
    }

    #[test]
    fn snapshot_reports_the_latest_working_directory() -> anyhow::Result<()> {
        let mut s = Screen::new(30, 3)?;
        assert_eq!(s.cwd(None)?, None);
        s.term.vt_write(b"\x1b]7;file:///tmp/project\x07");
        assert_eq!(s.cwd(None)?, Some("/tmp/project".into()));
        s.term.vt_write(b"\x1b]7;file://otherhost/tmp/remote\x07");
        assert_eq!(s.cwd(Some("local"))?, None);
        Ok(())
    }

    #[test]
    fn snapshot_reports_osc9_working_directory() -> anyhow::Result<()> {
        let mut s = Screen::new(30, 3)?;
        #[cfg(windows)]
        {
            s.term.vt_write(b"\x1b]9;9;\"C:\\Users\\me\"\x07");
            assert_eq!(s.cwd(None)?, Some(r"C:\Users\me".into()));
        }
        #[cfg(not(windows))]
        {
            s.term.vt_write(b"\x1b]9;9;/tmp/project\x07");
            assert_eq!(s.cwd(None)?, Some("/tmp/project".into()));
        }
        Ok(())
    }

    #[test]
    fn styled_unicode_and_modes() -> anyhow::Result<()> {
        let mut s = Screen::new(30, 3)?;
        s.term.vt_write(
            "\x1b]2;Build\x07\x1b[?2004h\x1b[?1h\x1b[1;38;2;1;2;3mab界\x1b[0m  x".as_bytes(),
        );
        let f = s.snapshot()?;
        assert_eq!(f.title, "Build");
        assert_eq!(f.text(), "ab界  x");
        assert_eq!(f.cursor, Some((7, 0)));
        assert_eq!(f.rows[0][0].fg, Some(0x010203));
        assert!(f.rows[0][0].bold && f.bracketed && f.application);
        assert_eq!(f.rows[0][1].width, 2);
        Ok(())
    }

    #[test]
    fn selection_text_follows_cells_not_characters() -> anyhow::Result<()> {
        let mut s = Screen::new(20, 3)?;
        s.term
            .vt_write("ab界e\u{301}xy  end\r\n(path/to) ok\r\nlast".as_bytes());
        let f = s.snapshot()?;
        // Columns: a b 界 界 é x y _ _ e n d
        assert!(f.rows[0].iter().all(|run| run.uniform() || run.width <= 2));
        assert_eq!(
            f.text_between(Cell::new(2, 0), Cell::new(5, 0)),
            "界e\u{301}x"
        );
        assert_eq!(
            f.text_between(Cell::new(9, 0), Cell::new(3, 1)),
            "end\n(pat"
        );
        assert_eq!(
            f.text_between(Cell::new(0, 2), Cell::new(0, 0)),
            "ab界e\u{301}xy  end\n(path/to) ok\nl"
        );
        assert_eq!(f.text(), "ab界e\u{301}xy  end\n(path/to) ok\nlast");
        Ok(())
    }

    #[test]
    fn history_text_matches_what_the_view_would_copy() -> anyhow::Result<()> {
        use ghostty_vt::terminal::ScrollViewport;
        let mut s = Screen::new(10, 3)?;
        s.term
            .vt_write("ab界e\u{301}x\r\n\r\n  two  \r\nwraps over the edge\r\nlast".as_bytes());
        let frame = s.snapshot()?;
        assert_eq!(frame.view, Some(View { top: 3, total: 6 }));
        assert!(frame.at_bottom());
        let end = Cell::new(usize::MAX - 1, 5);
        assert_eq!(
            s.text(Cell::new(2, 0), end)?,
            "界e\u{301}x\n\n  two\nwraps over\n the edge\nlast"
        );
        assert_eq!(
            s.text(end, Cell::new(2, 2))?,
            "two\nwraps over\n the edge\nlast"
        );
        assert_eq!(
            s.text(Cell::new(0, 4), Cell::new(3, 99))?,
            " the edge\nlast"
        );
        assert_eq!(s.text(Cell::new(0, 9), Cell::new(3, 99))?, "");

        s.term.scroll_viewport(ScrollViewport::Delta(-2));
        let frame = s.snapshot()?;
        assert_eq!(frame.view, Some(View { top: 1, total: 6 }));
        assert!(!frame.at_bottom());
        assert_eq!(
            s.text(Cell::new(1, 1), Cell::new(4, 3))?,
            frame.text_between(Cell::new(1, 0), Cell::new(4, 2))
        );
        s.term.vt_write(b"\x1b[?1049h");
        assert_eq!(s.snapshot()?.view, None);
        Ok(())
    }

    #[test]
    fn history_round_trips_above_the_new_shell() -> anyhow::Result<()> {
        let mut s = Screen::new(20, 3)?;
        s.term.vt_write(
            b"one\r\n\x1b[31mtwo\x1b[0m\r\nthree\r\nfour\r\n\x1b]7;file://host/tmp/x\x07",
        );
        s.term.vt_write(b"\x1b[?1049h\x1b[Hfull screen app");
        let export = s.export(1 << 20)?;
        assert!(export.history.starts_with("\x1b[0mone"));
        assert!(export.history.contains("two") && export.history.contains("four"));
        assert!(!export.history.contains("full screen app"));
        assert_eq!(export.pwd.as_deref(), Some("file://host/tmp/x"));

        let mut next = Screen::new(30, 3)?;
        next.restore(&export.history);
        // The newest history stays in view, and the new shell starts below the marker.
        let frame = next.snapshot()?;
        assert_eq!(frame.text(), format!("four\n{RESTORED}"));
        assert_eq!(frame.cursor, Some((0, 2)));
        let again = next.export(1 << 20)?;
        assert!(again.history.contains("four"));
        assert!(again.history.contains(RESTORED));
        Ok(())
    }

    #[test]
    fn long_history_keeps_its_newest_lines() -> anyhow::Result<()> {
        let mut s = Screen::new(20, 3)?;
        for n in 0..200 {
            s.term.vt_write(format!("line {n}\r\n").as_bytes());
        }
        let export = s.export(256)?;
        assert!(export.history.len() <= 256 + 8);
        assert!(export.history.starts_with("\x1b[0m"));
        assert!(export.history.contains("line 199"));
        assert!(!export.history.contains("line 0\r"));
        Ok(())
    }

    #[test]
    fn prompt_redraw_on_the_bottom_row_does_not_scroll() -> anyhow::Result<()> {
        let mut s = Screen::new(80, 24)?;
        for row in 0..24 {
            s.term
                .vt_write(format!("\x1b[{};1Hline {row}", row + 1).as_bytes());
        }
        // What Nushell's redraw does at the prompt: clear to the bottom row, move to the
        // right edge, then announce a new prompt.
        s.term.vt_write(b"\x1b[24;1H\x1b[80C");
        let mut marker = b"\x1b]133;A;k=i;click_events=1\x1b\\".to_vec();
        s.output(&mut marker);
        let frame = s.snapshot()?;
        let first: String = frame.rows[0].iter().map(|run| run.text.as_str()).collect();
        assert_eq!(first, "line 0");
        assert_eq!(frame.cursor, Some((79, 23)));
        Ok(())
    }

    #[test]
    fn words_stop_at_spaces_and_delimiters() -> anyhow::Result<()> {
        let mut s = Screen::new(20, 1)?;
        s.term.vt_write(b"(path/to) ok");
        let f = s.snapshot()?;
        assert_eq!(f.word_at(Cell::new(3, 0)), (1, 7));
        assert_eq!(f.word_at(Cell::new(11, 0)), (10, 11));
        assert_eq!(f.word_at(Cell::new(9, 0)), (9, 9));
        assert_eq!(f.word_at(Cell::new(15, 0)), (15, 15));
        Ok(())
    }

    #[test]
    fn unchanged_frames_are_skipped_and_dirty_rows_rebuilt() -> anyhow::Result<()> {
        let mut s = Screen::new(20, 10)?;
        s.term.vt_write(b"hello\r\nworld");
        let first = s.snapshot_if_changed()?.expect("the first frame");
        assert!(first.text().starts_with("hello\nworld"));
        assert!(s.snapshot_if_changed()?.is_none());

        // Metadata changes arrive without a render dirty flag.
        s.term.vt_write(b"\x1b]2;Title\x07");
        let titled = s.snapshot_if_changed()?.expect("a title change");
        assert_eq!(titled.title, "Title");
        assert!(s.snapshot_if_changed()?.is_none());

        s.term.vt_write(b"\x1b]7;file:///tmp/next\x07");
        let moved = s.snapshot_if_changed()?.expect("a directory change");
        assert_eq!(moved.title, "Title");
        assert_eq!(s.cwd(None)?, Some("/tmp/next".into()));
        assert!(s.snapshot_if_changed()?.is_none());

        s.row_builds = 0;
        s.term.vt_write(b"\x1b[10;1Hlast row");
        let edited = s.snapshot_if_changed()?.expect("an edited row");
        assert!(edited.text().contains("last row"));
        assert!(
            s.row_builds > 0 && s.row_builds < 10,
            "expected only dirty rows, built {}",
            s.row_builds
        );
        Ok(())
    }

    #[test]
    fn search_highlights_reuse_cached_row_matches() -> anyhow::Result<()> {
        let mut s = Screen::new(20, 3)?;
        s.term.vt_write(b"hit one\r\nhit two");
        s.find("hit".into(), 0)?;
        let first = s.snapshot_if_changed()?.expect("a search frame");
        assert_eq!(first.matches, Some((2, 2)));
        let scans = s.match_scans;
        assert!(scans > 0);
        assert!(s.snapshot_if_changed()?.is_none());
        assert_eq!(s.match_scans, scans);

        s.find("hit".into(), 1)?;
        let next = s.snapshot_if_changed()?.expect("a selection frame");
        assert_eq!(next.matches, Some((1, 2)));
        assert_eq!(next.highlights.iter().filter(|h| h.3).count(), 1);
        assert_eq!(
            s.match_scans, scans,
            "a selection change reuses row matches"
        );

        s.find("two".into(), 0)?;
        let changed = s.snapshot_if_changed()?.expect("a pattern frame");
        assert_eq!(changed.matches, Some((1, 1)));
        assert!(s.match_scans > scans, "a new pattern rescans rows");
        Ok(())
    }

    #[test]
    fn search_navigation_scans_once_and_wraps() -> anyhow::Result<()> {
        let mut s = Screen::new(10, 3)?;
        for n in 0..300 {
            s.term.vt_write(format!("hit {n}\r\n").as_bytes());
        }
        s.find("hit".into(), 0)?;
        assert_eq!(s.snapshot()?.matches, Some((300, 300)));

        s.find("hit".into(), 1)?;
        let wrapped = s.snapshot()?;
        assert_eq!(wrapped.matches, Some((1, 300)));
        assert_eq!(wrapped.highlights.iter().filter(|h| h.3).count(), 1);

        s.find("hit".into(), -1)?;
        let last = s.snapshot()?;
        assert_eq!(last.matches, Some((300, 300)));
        assert_eq!(last.highlights.iter().filter(|h| h.3).count(), 1);

        assert_eq!(s.search_hits.as_ref().map(Vec::len), Some(300));
        let mut line = *b"hit\r\n";
        s.output(&mut line);
        assert!(s.search_hits.is_none());
        s.search.as_mut().expect("a search").current = 150;
        s.find("hit".into(), 1)?;
        let middle = s.snapshot()?;
        assert_eq!(middle.matches, Some((151, 301)));
        assert_eq!(middle.highlights.iter().filter(|h| h.3).count(), 1);
        Ok(())
    }
}
