use crate::{
    graphics::{self, DecodedGraphic},
    output::{self, StreamEvent},
};
use blitz_core::{
    Cell, CellRect, ColorSource, Frame, ImageData, ImagePlacement, Mods, MouseAction, MouseButton,
    Run, UnderlineStyle, View,
};
use ghostty_vt::{
    RenderState, Terminal, TerminalOptions,
    fmt::{Format, Formatter, FormatterOptions},
    key,
    kitty::graphics::{self as kitty_gfx, PlacementIterator, RustPngDecoder},
    mouse,
    render::{CellIterator, Dirty, RowIteration, RowIterator},
    screen::{CellContentTag, CellWide, Screen as ScreenKind},
    selection::Selection,
    style::{RgbColor, StyleColor, Underline},
    terminal::{
        ClipboardWritePolicy, ConformanceLevel, DeviceAttributeFeature, DeviceAttributes, Mode,
        Point, PointCoordinate, PrimaryDeviceAttributes,
    },
};
use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::Arc;

/// The cell size assumed until a frontend reports its own.
const DEFAULT_CELL: (u16, u16) = (8, 17);
/// Sixel and iTerm2 images kept per screen, and their pixels. The oldest goes first.
const MAX_STORED_IMAGES: usize = 64;
const MAX_STORED_BYTES: usize = 64 << 20;
/// Ghostty knows neither protocol, so the cells such an image covers are tagged with a
/// hyperlink naming the image and the row of it they show. The grid then does the rest:
/// scrolling moves the image, and writing or erasing over a cell removes it from there.
const IMAGE_LINK: &str = "blitz-image:";
/// Keeps these image IDs apart from the Kitty protocol's 32-bit ones.
const STORED_ID_BIT: u64 = 1 << 63;
fn rgb(color: RgbColor) -> u32 {
    u32::from_be_bytes([0, color.r, color.g, color.b])
}

fn map_underline(style: Underline) -> UnderlineStyle {
    match style {
        Underline::None => UnderlineStyle::None,
        Underline::Single => UnderlineStyle::Single,
        Underline::Double => UnderlineStyle::Double,
        Underline::Curly => UnderlineStyle::Curly,
        Underline::Dotted => UnderlineStyle::Dotted,
        Underline::Dashed => UnderlineStyle::Dashed,
        _ => UnderlineStyle::Single,
    }
}

/// Validates an OSC 8 hyperlink URI, rejecting control characters and unsafe schemes.
fn sanitize_hyperlink(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 || trimmed.chars().any(char::is_control) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let allowed = lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:")
        || lower.starts_with("file://");
    allowed.then(|| trimmed.to_owned())
}

/// A Sixel or iTerm2 image whose cells may still be on screen or in history.
struct StoredImage {
    id: u64,
    /// The column it was placed at.
    col: usize,
    /// Its drawn size in terminal pixels of `cell`.
    size: (u32, u32),
    cell: (u16, u16),
    data: Arc<ImageData>,
}

/// Adjacent cells of one row that show a row of a stored image.
#[derive(Clone, Copy)]
struct Mark {
    id: u64,
    image_row: usize,
    start: usize,
    end: usize,
}

fn image_mark(uri: &str) -> Option<(u64, usize)> {
    let (id, row) = uri.strip_prefix(IMAGE_LINK)?.split_once('/')?;
    Some((u64::from_str_radix(id, 16).ok()?, row.parse().ok()?))
}
pub(crate) struct Screen {
    pub term: Terminal,
    state: RenderState,
    rows: RowIterator,
    cells: CellIterator,
    mouse_encoder: mouse::Encoder,
    kitty_placements: PlacementIterator,
    /// Decoded pixels of the placed Kitty images, by ID and generation.
    kitty_images: HashMap<u32, (u64, Arc<ImageData>)>,
    images: VecDeque<StoredImage>,
    next_image_id: u64,
    /// The size of a cell in the frontend's pixels.
    cell: (u16, u16),
    /// The image cells of each viewport row.
    marks: Vec<Vec<Mark>>,
    pending_clipboard_reads: Vec<String>,
    filter: output::Filter,
    search: Option<Search>,
    // Positions only, bounded even for a single-character search in a large history.
    search_hits: Option<Vec<(usize, usize)>>,
    cols: usize,
    cache: Vec<Vec<Run>>,
    wrapped_rows: Vec<bool>,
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
    mouse_tracking: bool,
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
    wrapped_rows: Vec<bool>,
    images: Vec<ImagePlacement>,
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
        // Install PNG decoder on the terminal's worker thread so Kitty PNG images work.
        let _ = kitty_gfx::set_png_decoder(Some(Box::new(RustPngDecoder::new())));
        let mut term = Terminal::new(TerminalOptions {
            cols,
            rows,
            max_scrollback: 8 * 1024 * 1024,
        })?;
        // Kitty placements and size reports need a cell size before the first resize.
        term.resize(cols, rows, DEFAULT_CELL.0.into(), DEFAULT_CELL.1.into())?;
        // Sixel support, which OpenConsole passes on to programs that ask.
        term.set_device_attributes(Some(DeviceAttributes {
            primary: PrimaryDeviceAttributes::new(
                ConformanceLevel::LEVEL_2,
                &[
                    DeviceAttributeFeature::SIXEL,
                    DeviceAttributeFeature::ANSI_COLOR,
                ],
            ),
            ..DeviceAttributes::default()
        }));
        // Programs pick an image protocol from this reply. libghostty's own would have them
        // take Blitz for Ghostty and draw with Kitty's Unicode placeholders, which are not
        // supported. iTerm2 inline images also pass through the ConPTY built into Windows.
        term.set_xtversion(Some(format!(
            "Blitz {} (iTerm2 compatible)",
            env!("CARGO_PKG_VERSION")
        )));
        term.set_clipboard_write_policy(ClipboardWritePolicy::Allow);
        let rows = usize::from(rows);
        Ok(Self {
            term,
            state: RenderState::new()?,
            rows: RowIterator::new()?,
            cells: CellIterator::new()?,
            mouse_encoder: mouse::Encoder::new()?,
            kitty_placements: PlacementIterator::new()?,
            kitty_images: HashMap::new(),
            images: VecDeque::new(),
            // Restored history can hold another session's image cells, so IDs start apart.
            next_image_id: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_nanos() as u64),
            cell: DEFAULT_CELL,
            marks: vec![Vec::new(); rows],
            pending_clipboard_reads: Vec::new(),
            filter: output::Filter::default(),
            search: None,
            search_hits: None,
            cols: usize::from(cols),
            cache: vec![Vec::new(); rows],
            wrapped_rows: vec![false; rows],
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

    pub fn cell_size(&self) -> (u16, u16) {
        self.cell
    }

    pub fn resize(&mut self, cols: u16, rows: u16, cell: (u16, u16)) -> anyhow::Result<()> {
        self.cell = (cell.0.max(1), cell.1.max(1));
        self.term
            .resize(cols, rows, self.cell.0.into(), self.cell.1.into())?;
        Ok(())
    }
    /// Takes any OSC 52 clipboard read queries intercepted since the last call.
    pub fn take_clipboard_reads(&mut self) -> Vec<String> {
        std::mem::take(&mut self.pending_clipboard_reads)
    }

    /// Feed output from the PTY, normalizing sequences and extracting graphics/OSC 52 queries.
    pub fn output(&mut self, data: &mut [u8]) {
        self.invalidate_search();
        self.filter.apply(data);
        // Feed the terminal up to each sequence before acting on it: an image goes where the
        // cursor is at that point, which later output in the same read may move.
        let mut fed = 0;
        for (end, event) in self.filter.take_events() {
            self.term.vt_write(&data[fed..end]);
            fed = end;
            match event {
                StreamEvent::ClipboardRead { selection } => {
                    self.pending_clipboard_reads.push(selection);
                }
                StreamEvent::SixelImage { params, body } => {
                    if let Some(graphic) = graphics::decode_sixel(&params, &body) {
                        self.place_image(graphic, true);
                    }
                }
                StreamEvent::Iterm2Image { body } => {
                    if let Some(graphic) = graphics::parse_iterm2_image(&body) {
                        self.place_image(graphic, false);
                    }
                }
            }
        }
        self.term.vt_write(&data[fed..]);
    }

    /// Tags the cells a decoded image covers, starting at the cursor. A Sixel image leaves the
    /// cursor on the line below it, or on Windows where OpenConsole leaves it; an iTerm2 one
    /// after its last row.
    fn place_image(&mut self, graphic: DecodedGraphic, below: bool) {
        let (Ok(cols), Ok(rows), Ok(x), Ok(y)) = (
            self.term.cols(),
            self.term.rows(),
            self.term.cursor_x(),
            self.term.cursor_y(),
        ) else {
            return;
        };
        let size = graphic.draw_size(self.cell, (cols, rows));
        let wide = size
            .0
            .div_ceil(self.cell.0.into())
            .min(u32::from(cols.saturating_sub(x)))
            .max(1) as usize;
        let mut tall = size.1.div_ceil(self.cell.1.into()).max(1);
        // Without cursor movement an image cannot scroll the screen, so it stops at the bottom.
        if !graphic.move_cursor {
            tall = tall.min(u32::from(rows.saturating_sub(y)).max(1));
        }
        // The rows to move down through, and how many of them to return up from the last.
        let (lines, back) = match graphic.conhost {
            Some(conhost) => {
                let lines = conhost.rows.max(conhost.cursor + 1);
                tall = tall.min(lines);
                (lines, lines - 1 - conhost.cursor)
            }
            None => (tall, 0),
        };
        self.next_image_id = self.next_image_id.wrapping_add(1);
        let id = STORED_ID_BIT | self.next_image_id;
        let data = Arc::new(graphic.data);
        let mut held: usize = self.images.iter().map(|image| image.data.rgba.len()).sum();
        while self.images.len() >= MAX_STORED_IMAGES || held + data.rgba.len() > MAX_STORED_BYTES {
            let Some(oldest) = self.images.pop_front() else {
                break;
            };
            held -= oldest.data.rgba.len();
        }
        self.images.push_back(StoredImage {
            id,
            col: usize::from(x),
            size,
            cell: self.cell,
            data,
        });
        let column = u32::from(x) + 1;
        let next_line = format!("\x1bD\x1b[{column}G");
        let mut vt = String::new();
        for row in 0..lines {
            if row > 0 {
                if graphic.move_cursor {
                    vt += &next_line;
                } else {
                    let _ = write!(vt, "\x1b[B\x1b[{column}G");
                }
            }
            if row < tall {
                let _ = write!(
                    vt,
                    "\x1b]8;id=blitz-{id:x}-{row};{IMAGE_LINK}{id:x}/{row}\x1b\\{:wide$}\x1b]8;;\x1b\\",
                    ""
                );
            }
        }
        if !graphic.move_cursor {
            if tall > 1 {
                let _ = write!(vt, "\x1b[{}A", tall - 1);
            }
            let _ = write!(vt, "\x1b[{column}G");
        } else if graphic.conhost.is_some() {
            if back > 0 {
                let _ = write!(vt, "\x1b[{back}A");
            }
            let _ = write!(vt, "\x1b[{column}G");
        } else if below {
            vt += &next_line;
        }
        self.term.vt_write(vt.as_bytes());
    }
    /// Encodes a mouse press, release, or motion event when the running program tracks the mouse.
    pub fn mouse(
        &mut self,
        action: MouseAction,
        button: Option<MouseButton>,
        col: u16,
        row: u16,
        mods: Mods,
        any_pressed: bool,
    ) -> anyhow::Result<Option<Vec<u8>>> {
        if !self.term.is_mouse_tracking()? {
            return Ok(None);
        }
        let (cols, rows) = (u32::from(self.term.cols()?), u32::from(self.term.rows()?));
        self.mouse_encoder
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
            })
            .set_any_button_pressed(any_pressed)
            .set_track_last_cell(true);
        let mut event = mouse::Event::new()?;
        let vt_action = match action {
            MouseAction::Press => mouse::Action::Press,
            MouseAction::Release => mouse::Action::Release,
            MouseAction::Motion => mouse::Action::Motion,
        };
        let vt_button = button.map(|b| match b {
            MouseButton::Left => mouse::Button::Left,
            MouseButton::Middle => mouse::Button::Middle,
            MouseButton::Right => mouse::Button::Right,
            MouseButton::Back => mouse::Button::Eight,
            MouseButton::Forward => mouse::Button::Nine,
        });
        let mut vt_mods = key::Mods::empty();
        if mods.shift {
            vt_mods |= key::Mods::SHIFT;
        }
        if mods.ctrl {
            vt_mods |= key::Mods::CTRL;
        }
        if mods.alt {
            vt_mods |= key::Mods::ALT;
        }
        event
            .set_action(vt_action)
            .set_button(vt_button)
            .set_mods(vt_mods)
            .set_position(mouse::Position {
                x: f32::from(col) + 0.5,
                y: f32::from(row) + 0.5,
            });
        let mut bytes = Vec::new();
        self.mouse_encoder.encode_to_vec(&event, &mut bytes)?;
        Ok((!bytes.is_empty()).then_some(bytes))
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
            self.marks = vec![Vec::new(); rows];
            self.wrapped_rows = vec![false; rows];
            self.row_matches = vec![None; rows];
        }
        let full = resized || !self.built || dirty == Dirty::Full;
        if full || dirty == Dirty::Partial {
            // Keep OSC palette overrides and explicit RGB values owned by the application.
            let defaults = self.term.default_color_palette()?;
            let palette = self.term.color_palette()?;
            let source = |style, resolved| match style {
                StyleColor::Palette(index)
                    if index.0 < 16 && resolved == Some(rgb(defaults.get(index))) =>
                {
                    Some(ColorSource::Ansi(index.0))
                }
                _ => None,
            };
            let resolve_color = |style| match style {
                StyleColor::None => None,
                StyleColor::Palette(index) => Some(rgb(palette.get(index))),
                StyleColor::Rgb(color) => Some(rgb(color)),
            };
            let mut buf = Vec::new();
            let mut lines = self.rows.update(&snap)?;
            if full {
                while let Some(row) = lines.next() {
                    let y = row.viewport_y()?;
                    if let Ok(index) = usize::try_from(y)
                        && index < self.cache.len()
                    {
                        let grid_row = self
                            .term
                            .grid_ref(Point::Viewport(PointCoordinate {
                                x: 0,
                                y: index as u32,
                            }))
                            .ok()
                            .and_then(|r| r.row().ok());
                        let wrapped = grid_row.and_then(|r| r.is_wrapped().ok()).unwrap_or(false);
                        let row_has_hyperlink = grid_row
                            .and_then(|r| r.has_hyperlink().ok())
                            .unwrap_or(false);
                        if self.wrapped_rows[index] != wrapped {
                            self.wrapped_rows[index] = wrapped;
                            rows_changed = true;
                        }
                        let runs = build_row(
                            &self.term,
                            index,
                            row_has_hyperlink,
                            &mut self.cells,
                            row,
                            &mut buf,
                            &source,
                            &resolve_color,
                            &mut self.marks[index],
                        )?;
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
                        let grid_row = self
                            .term
                            .grid_ref(Point::Viewport(PointCoordinate {
                                x: 0,
                                y: index as u32,
                            }))
                            .ok()
                            .and_then(|r| r.row().ok());
                        let wrapped = grid_row.and_then(|r| r.is_wrapped().ok()).unwrap_or(false);
                        let row_has_hyperlink = grid_row
                            .and_then(|r| r.has_hyperlink().ok())
                            .unwrap_or(false);
                        if self.wrapped_rows[index] != wrapped {
                            self.wrapped_rows[index] = wrapped;
                            rows_changed = true;
                        }
                        let runs = build_row(
                            &self.term,
                            index,
                            row_has_hyperlink,
                            &mut self.cells,
                            row,
                            &mut buf,
                            &source,
                            &resolve_color,
                            &mut self.marks[index],
                        )?;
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
        let mut meta = meta;
        meta.wrapped_rows = self.wrapped_rows.clone();
        meta.images = self.collect_images();
        Ok((meta, rows_changed))
    }

    /// The images the viewport shows: Kitty placements, then stored images wherever their
    /// cells are.
    fn collect_images(&mut self) -> Vec<ImagePlacement> {
        let mut images = Vec::new();
        if let Ok(gfx) = self.term.kitty_graphics()
            && let Ok(mut placements) = self.kitty_placements.update(&gfx)
        {
            let mut decoded = HashMap::new();
            while let Some(placement) = placements.next() {
                if placement.is_virtual().unwrap_or(false) {
                    continue;
                }
                let Ok(image_id) = placement.image_id() else {
                    continue;
                };
                let Some(image) = gfx.image(image_id) else {
                    continue;
                };
                let Ok(generation) = image.generation() else {
                    continue;
                };
                let data = match self.kitty_images.get(&image_id) {
                    Some((known, data)) if *known == generation => data.clone(),
                    _ => {
                        let (Ok(width), Ok(height), Ok(format), Ok(compression), Ok(bytes)) = (
                            image.width(),
                            image.height(),
                            image.format(),
                            image.compression(),
                            image.data(),
                        ) else {
                            continue;
                        };
                        let Some(rgba) =
                            graphics::decode_kitty_image(width, height, format, compression, bytes)
                        else {
                            continue;
                        };
                        Arc::new(ImageData {
                            width,
                            height,
                            rgba,
                        })
                    }
                };
                decoded.insert(image_id, (generation, data.clone()));
                if let Ok(info) = placement.placement_render_info(&image, &self.term)
                    && info.viewport_visible
                {
                    images.push(ImagePlacement {
                        id: u64::from(image_id),
                        col: info.viewport_col.max(0) as usize,
                        row: info.viewport_row as isize,
                        width: info.pixel_width,
                        height: info.pixel_height,
                        cell_width: self.cell.0,
                        cell_height: self.cell.1,
                        z_index: placement.z().unwrap_or(0),
                        clip: Vec::new(),
                        data: Some(data),
                    });
                }
            }
            self.kitty_images = decoded;
        }
        let kitty = images.len();
        for (y, marks) in self.marks.iter().enumerate() {
            for mark in marks {
                let Some(stored) = self.images.iter().find(|image| image.id == mark.id) else {
                    continue;
                };
                let top = y as isize - mark.image_row as isize;
                let at = images[kitty..]
                    .iter()
                    .position(|p| p.id == mark.id && p.row == top)
                    .map_or_else(
                        || {
                            images.push(ImagePlacement {
                                id: stored.id,
                                col: stored.col,
                                row: top,
                                width: stored.size.0,
                                height: stored.size.1,
                                cell_width: stored.cell.0,
                                cell_height: stored.cell.1,
                                z_index: 0,
                                clip: Vec::new(),
                                data: Some(stored.data.clone()),
                            });
                            images.len() - 1
                        },
                        |index| kitty + index,
                    );
                let rect = CellRect {
                    col: mark.start,
                    row: y as isize,
                    width: mark.end - mark.start,
                    height: 1,
                };
                // Rows that cover the same columns make one rectangle.
                match images[at].clip.iter_mut().find(|above| {
                    above.col == rect.col
                        && above.width == rect.width
                        && above.row + above.height as isize == rect.row
                }) {
                    Some(above) => above.height += 1,
                    None => images[at].clip.push(rect),
                }
            }
        }
        images
    }
    fn build_frame(&mut self, meta: &Meta) -> anyhow::Result<Frame> {
        let mut frame = Frame {
            command_running: meta.command_running,
            full_screen: meta.full_screen,
            mouse_tracking: meta.mouse_tracking,
            bracketed: meta.bracketed,
            application: meta.application,
            title: meta.title.clone(),
            view: meta.view,
            cursor: meta.cursor,
            matches: meta.matches,
            rows: self.cache.clone(),
            wrapped_rows: meta.wrapped_rows.clone(),
            images: meta.images.clone(),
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

#[allow(clippy::too_many_arguments)]
fn build_row(
    term: &Terminal,
    row_index: usize,
    row_has_hyperlink: bool,
    cells: &mut CellIterator,
    row: &RowIteration<'_>,
    buf: &mut Vec<char>,
    source: &impl Fn(StyleColor, Option<u32>) -> Option<ColorSource>,
    resolve_color: &impl Fn(StyleColor) -> Option<u32>,
    marks: &mut Vec<Mark>,
) -> anyhow::Result<Vec<Run>> {
    marks.clear();
    let mut cells = cells.update(row)?;
    let mut runs: Vec<Run> = Vec::new();
    let mut col = 0;
    let mut merge = false;
    let mut uri_buf = [0u8; 2048];
    while let Some(cell) = cells.next() {
        let x = col;
        col += 1;
        let len = cell.graphemes_len()?;
        let mut hyperlink = None;
        if row_has_hyperlink && cell.raw_cell()?.has_hyperlink().unwrap_or(false) {
            let uri = term
                .grid_ref(Point::Viewport(PointCoordinate {
                    x: x as u16,
                    y: row_index as u32,
                }))
                .ok()
                .and_then(|gr| gr.hyperlink_uri(&mut uri_buf).ok())
                .and_then(|n| std::str::from_utf8(&uri_buf[..n]).ok());
            match uri.and_then(image_mark) {
                Some((id, image_row)) => match marks.last_mut() {
                    Some(mark) if (mark.id, mark.image_row, mark.end) == (id, image_row, x) => {
                        mark.end += 1;
                    }
                    _ => marks.push(Mark {
                        id,
                        image_row,
                        start: x,
                        end: x + 1,
                    }),
                },
                None => hyperlink = uri.and_then(sanitize_hyperlink),
            }
        }
        let mut bg = cell.bg_color()?.map(rgb);
        let style = cell.style()?;
        let underline_style = map_underline(style.underline);
        let has_decoration =
            underline_style != UnderlineStyle::None || style.strikethrough || style.overline;
        if len == 0 && bg.is_none() && !style.inverse && !has_decoration {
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
        let underline = underline_style != UnderlineStyle::None;
        let underline_color = if underline {
            resolve_color(style.underline_color)
        } else {
            None
        };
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
            && last.underline_style == underline_style
            && last.underline_color == underline_color
            && last.strikethrough == style.strikethrough
            && last.faint == style.faint
            && last.blink == style.blink
            && last.overline == style.overline
            && last.hyperlink == hyperlink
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
                underline_style,
                underline_color,
                strikethrough: style.strikethrough,
                faint: style.faint,
                blink: style.blink,
                overline: style.overline,
                hyperlink,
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
        mouse_tracking: term.is_mouse_tracking().unwrap_or(false),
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
        wrapped_rows: Vec::new(),
        images: Vec::new(),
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

    #[test]
    fn forwards_mouse_press_drag_and_release_in_sgr_mode() -> anyhow::Result<()> {
        let mut s = Screen::new(40, 10)?;
        // Enable button-event tracking (?1002h) and SGR encoding (?1006h).
        s.output(&mut b"\x1b[?1002h\x1b[?1006h".to_vec());
        assert!(s.snapshot()?.mouse_tracking);

        let press = s
            .mouse(
                MouseAction::Press,
                Some(MouseButton::Left),
                4,
                2,
                Mods::default(),
                true,
            )?
            .expect("press sequence");
        assert_eq!(press, b"\x1b[<0;5;3M");

        let drag = s
            .mouse(
                MouseAction::Motion,
                Some(MouseButton::Left),
                8,
                2,
                Mods::default(),
                true,
            )?
            .expect("motion sequence");
        assert_eq!(drag, b"\x1b[<32;9;3M");

        let release = s
            .mouse(
                MouseAction::Release,
                Some(MouseButton::Left),
                8,
                2,
                Mods::default(),
                false,
            )?
            .expect("release sequence");
        assert_eq!(release, b"\x1b[<0;9;3m");
        Ok(())
    }

    #[test]
    fn captures_rich_text_styles_and_underline_colors() -> anyhow::Result<()> {
        let mut s = Screen::new(40, 4)?;
        // Faint + blink + strikethrough + overline + curly red underline.
        s.output(
            &mut b"\x1b[2;5;9;53;4:3;58:2::255:0:128mstyled\x1b[0m \x1b[4:2mdbl\x1b[0m \x1b[4:4mdot\x1b[0m \x1b[4:5mdash\x1b[0m"
                .to_vec(),
        );
        let frame = s.snapshot()?;
        let styled = frame.rows[0]
            .iter()
            .find(|r| r.text.contains("styled"))
            .expect("styled run");
        assert!(styled.faint);
        assert!(styled.blink);
        assert!(styled.strikethrough);
        assert!(styled.overline);
        assert!(styled.underline);
        assert_eq!(styled.underline_style, UnderlineStyle::Curly);
        assert_eq!(styled.underline_color, Some(0xff0080));

        let dbl = frame.rows[0]
            .iter()
            .find(|r| r.text.contains("dbl"))
            .expect("double run");
        assert_eq!(dbl.underline_style, UnderlineStyle::Double);
        let dot = frame.rows[0]
            .iter()
            .find(|r| r.text.contains("dot"))
            .expect("dotted run");
        assert_eq!(dot.underline_style, UnderlineStyle::Dotted);
        let dash = frame.rows[0]
            .iter()
            .find(|r| r.text.contains("dash"))
            .expect("dashed run");
        assert_eq!(dash.underline_style, UnderlineStyle::Dashed);
        Ok(())
    }

    #[test]
    fn extracts_sanitized_osc8_hyperlinks_and_soft_wrap_flags() -> anyhow::Result<()> {
        let mut s = Screen::new(12, 4)?;
        s.output(
            &mut b"\x1b]8;;https://example.com/a\x1b\\link\x1b]8;;\x1b\\ \x1b]8;;javascript:alert(1)\x1b\\bad\x1b]8;;\x1b\\\r\nabcdefghijklmnop"
                .to_vec(),
        );
        let frame = s.snapshot()?;
        let good = frame.rows[0]
            .iter()
            .find(|r| r.text.contains("link"))
            .expect("good link");
        assert_eq!(good.hyperlink.as_deref(), Some("https://example.com/a"));
        let bad = frame.rows[0]
            .iter()
            .find(|r| r.text.contains("bad"))
            .expect("bad link");
        assert_eq!(bad.hyperlink, None);
        assert!(frame.wrapped_rows.get(1).copied().unwrap_or(false));
        Ok(())
    }

    #[test]
    fn allows_osc52_write_and_queues_osc52_read_query() -> anyhow::Result<()> {
        let mut s = Screen::new(20, 4)?;
        // OSC 52 write "hi" (aGk=)
        s.output(&mut b"\x1b]52;c;aGk=\x07".to_vec());
        assert!(s.term.events().any(|e| matches!(
            e,
            ghostty_vt::terminal::Event::ClipboardWrite(w)
                if w.contents.iter().any(|c| c.data == b"hi")
        )));

        // OSC 52 read query
        s.output(&mut b"\x1b]52;c;?\x07".to_vec());
        assert_eq!(s.take_clipboard_reads(), vec!["c".to_owned()]);
        Ok(())
    }

    fn inline_png(width: u32, height: u32, args: &str) -> String {
        use base64::Engine as _;
        let mut file = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(width, height)
            .write_to(&mut file, image::ImageFormat::Png)
            .expect("encode");
        let encoded = base64::engine::general_purpose::STANDARD.encode(file.into_inner());
        format!("\x1b]1337;File=inline=1{args}:{encoded}\x07")
    }

    fn feed(s: &mut Screen, text: &str) -> anyhow::Result<Frame> {
        s.output(&mut text.as_bytes().to_vec());
        s.snapshot()
    }

    fn rect(col: usize, row: isize, width: usize, height: usize) -> CellRect {
        CellRect {
            col,
            row,
            width,
            height,
        }
    }

    #[test]
    fn places_an_image_where_the_cursor_was_when_it_was_sent() -> anyhow::Result<()> {
        let mut s = Screen::new(40, 10)?;
        // As yazi writes it: save the cursor, move, draw, and restore in one write.
        let image = inline_png(32, 34, ";doNotMoveCursor=1");
        let frame = feed(&mut s, &format!("abc\x1b7\x1b[3;21H{image}\x1b8"))?;
        assert_eq!(frame.images.len(), 1);
        let placed = &frame.images[0];
        assert_eq!((placed.col, placed.row), (20, 2));
        assert_eq!((placed.width, placed.height), (32, 34));
        assert_eq!(placed.clip, [rect(20, 2, 4, 2)]);
        assert_eq!(
            placed.data.as_ref().map(|d| (d.width, d.height)),
            Some((32, 34))
        );
        assert_eq!(frame.cursor, Some((3, 0)));
        // The tags are not links.
        assert!(
            frame
                .rows
                .iter()
                .flatten()
                .all(|run| run.hyperlink.is_none())
        );
        Ok(())
    }

    #[test]
    fn writing_or_erasing_over_an_image_removes_it_there() -> anyhow::Result<()> {
        let mut s = Screen::new(40, 10)?;
        let frame = feed(&mut s, &inline_png(40, 51, ";doNotMoveCursor=1"))?;
        assert_eq!(frame.images[0].clip, [rect(0, 0, 5, 3)]);

        // A popup drawn over the middle row leaves the rest showing.
        let frame = feed(&mut s, "\x1b[2;2Hxx")?;
        assert_eq!(
            frame.images[0].clip,
            [
                rect(0, 0, 5, 1),
                rect(0, 1, 1, 1),
                rect(3, 1, 2, 1),
                rect(0, 2, 5, 1)
            ]
        );

        // Erasing cells, as yazi and ConPTY do over blank ones, clears it.
        let frame = feed(&mut s, "\x1b[1;1H\x1b[5X\x1b[2;1H\x1b[5X\x1b[3;1H     ")?;
        assert_eq!(frame.images, []);
        Ok(())
    }

    #[test]
    fn an_image_moves_with_its_lines_into_history_and_back() -> anyhow::Result<()> {
        let mut s = Screen::new(40, 4)?;
        // Three rows tall from the last row: it scrolls the screen by two.
        let frame = feed(&mut s, &format!("\x1b[4;1H{}", inline_png(16, 51, "")))?;
        assert_eq!((frame.images[0].col, frame.images[0].row), (0, 1));
        assert_eq!(frame.cursor, Some((2, 3)));

        let frame = feed(&mut s, "\r\n\n\n\n")?;
        assert_eq!(frame.images, []);
        s.term
            .scroll_viewport(ghostty_vt::terminal::ScrollViewport::Delta(-3));
        let frame = s.snapshot()?;
        assert_eq!(frame.images[0].row, 0);
        assert_eq!(frame.images[0].clip, [rect(0, 0, 2, 3)]);
        Ok(())
    }

    #[test]
    fn a_full_screen_program_gets_its_own_images() -> anyhow::Result<()> {
        let mut s = Screen::new(40, 10)?;
        feed(&mut s, &inline_png(8, 17, ""))?;
        assert_eq!(feed(&mut s, "\x1b[?1049h")?.images, []);
        assert_eq!(feed(&mut s, "\x1b[?1049l")?.images.len(), 1);
        assert_eq!(feed(&mut s, "\x1b[H\x1b[2J")?.images, []);
        Ok(())
    }

    #[test]
    fn sizes_images_by_the_reported_cell() -> anyhow::Result<()> {
        let mut s = Screen::new(40, 10)?;
        s.resize(40, 10, (10, 20))?;
        s.output(&mut b"\x1b[16t\x1b[>q\x1b[c".to_vec());
        let replies: Vec<u8> = s
            .term
            .events()
            .filter_map(|event| match event {
                ghostty_vt::terminal::Event::PtyWrite(bytes) => Some(bytes),
                _ => None,
            })
            .flatten()
            .collect();
        let replies = String::from_utf8(replies)?;
        assert!(replies.contains("\x1b[6;20;10t"), "{replies:?}");
        // Attribute 4 tells programs that Sixel works.
        assert!(replies.contains("\x1b[?62;4;22c"), "{replies:?}");
        // yazi takes the image protocol from this.
        assert!(replies.contains("(iTerm2 compatible)"), "{replies:?}");
        assert!(!replies.contains("ghostty"), "{replies:?}");

        let frame = feed(&mut s, &inline_png(25, 25, ""))?;
        assert_eq!(frame.images[0].clip, [rect(0, 0, 3, 2)]);
        assert_eq!(
            (frame.images[0].cell_width, frame.images[0].cell_height),
            (10, 20)
        );
        Ok(())
    }

    #[test]
    fn places_sixel_and_kitty_images() -> anyhow::Result<()> {
        let mut s = Screen::new(40, 10)?;
        // Sixel 2x1 red image. The cursor moves to the line below it, or on Windows stays on
        // the row of its last band.
        let frame = feed(&mut s, "\x1bP0;1q#1;2;100;0;0!2@\x1b\\")?;
        assert_eq!(frame.images.len(), 1);
        assert_eq!(frame.cursor, Some((0, usize::from(!cfg!(windows)))));
        let data = frame.images[0].data.clone().expect("pixels");
        assert_eq!((data.width, data.height), (2, 1));
        assert_eq!(&data.rgba[0..4], &[255, 0, 0, 255]);

        // Kitty 1x1 RGBA green image (id=7, base64 of [0,255,0,255] = AP8A/w==).
        let frame = feed(&mut s, "\x1b_Ga=T,f=32,s=1,v=1,i=7;AP8A/w==\x1b\\")?;
        let kitty = frame.images.iter().find(|p| p.id == 7).expect("placement");
        assert_eq!(
            kitty.data.as_ref().map(|d| d.rgba.clone()),
            Some(vec![0, 255, 0, 255])
        );
        // An unchanged image keeps the same pixels, so it is not sent again.
        let again = feed(&mut s, "x")?;
        let same = again.images.iter().find(|p| p.id == 7).expect("placement");
        assert!(Arc::ptr_eq(
            kitty.data.as_ref().expect("pixels"),
            same.data.as_ref().expect("pixels")
        ));
        Ok(())
    }
}
