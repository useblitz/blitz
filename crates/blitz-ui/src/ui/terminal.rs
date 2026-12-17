//! The terminal surface: a fixed cell grid painted with shaped runs in the settings' font,
//! Geist Mono by default, and its fallbacks.
//!
//! Element's pane: 12 px type at a 1.35 line height by default, from the settings file, on the
//! shared black background, with text
//! starting exactly where the tab labels do (gutter plus tab padding, 18 px). Element's pane gap,
//! border and tighter vertical padding give 11 px above and below. Closest Affect UI pattern:
//! Code Block, which adds nothing here because the terminal has no card.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use blitz_core::TabId;
use gpui::{
    AnyElement, AppContext, Bounds, Context, Entity, FontStyle, FontWeight, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement,
    Pixels, Point, ScrollEvent, SharedString, Styled, TextAlign, TextRun, UnderlineStyle, Window,
    canvas, div, fill, font, outline, point, px, rgb, size,
};

use super::{
    icons::{self, icon},
    theme,
};
use crate::{
    Action, Blitz,
    selection::{Unit, row_span},
};
use blitz_settings::{AntiAliasing, CursorStyle};
use gpui::TextRenderingMode;

/// Only the focused pane animates. Never retain typed text or a screen snapshot.
#[derive(Default)]
pub struct Typing {
    last: Option<(TabId, usize, usize)>,
    x: Option<theme::Tween>,
    input: Option<Instant>,
    fade: Option<(usize, usize, Instant)>,
}

impl Typing {
    pub fn typed(&mut self) {
        self.input = Some(Instant::now());
    }

    fn advance(
        &mut self,
        id: TabId,
        col: usize,
        row: usize,
        now: Instant,
    ) -> (f32, Option<(usize, usize, f32)>) {
        let old = self.last.replace((id, col, row));
        let Some((_, prev, _)) =
            old.filter(|&(tab, x, y)| tab == id && y == row && col.abs_diff(x) <= 6)
        else {
            self.x = Some(theme::Tween::at(col as f32));
            self.fade = None;
            self.input = None;
            return (0., None);
        };
        let x = self.x.get_or_insert_with(|| theme::Tween::at(col as f32));
        if prev != col {
            x.retarget(col as f32, 72, theme::EASE_OUT, now, false);
            self.fade = self
                .input
                .take()
                .filter(|&t| col > prev && theme::progress(t, 250, now, false) < 1.)
                .map(|_| (prev, col, now));
        }
        let fade = self.fade.and_then(|(start, end, t)| {
            let remaining = 1. - theme::progress(t, 110, now, false);
            (remaining > 0.).then_some((start, end, remaining * remaining))
        });
        (x.value(now) - col as f32, fade)
    }
}

#[cfg(test)]
mod motion_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn cursor_glides_but_only_recent_typing_fades() {
        let mut motion = Typing::default();
        let now = Instant::now();
        let id = TabId(1);
        assert_eq!(motion.advance(id, 2, 0, now), (0., None));
        let (shift, fade) = motion.advance(id, 3, 0, now);
        assert!(shift < 0. && fade.is_none());
        motion.typed();
        let start = Instant::now() + Duration::from_millis(100);
        let (shift, fade) = motion.advance(id, 4, 0, start);
        assert!(shift < 0.);
        assert_eq!(fade, Some((3, 4, 1.)));
        let (x, _) = motion.advance(id, 4, 0, start + Duration::from_millis(25));
        assert!(x > shift && x < 0.);
        assert_eq!(
            motion.advance(id, 4, 0, start + Duration::from_millis(120)),
            (0., None)
        );
    }

    #[test]
    fn jumps_wraps_and_pane_changes_snap() {
        let mut motion = Typing::default();
        let now = Instant::now();
        for (tab, col, row) in [(1, 0, 0), (1, 30, 0), (1, 29, 1), (2, 28, 1)] {
            assert_eq!(motion.advance(TabId(tab), col, row, now), (0., None));
        }
    }

    #[test]
    fn loading_logo_waits_out_short_startups() {
        assert!(!loading_logo(false, LOADING_LOGO_DELAY));
        assert!(!loading_logo(true, Duration::from_millis(299)));
        assert!(loading_logo(true, LOADING_LOGO_DELAY));
    }
}

/// Where a pane's grid was painted last, for pointer hit testing.
#[derive(Clone, Copy)]
pub struct Painted {
    origin: Point<Pixels>,
    cell: f32,
    line: f32,
    /// The whole pane, padding included.
    pub bounds: Bounds<Pixels>,
    grid: (u16, u16),
}

impl Painted {
    pub fn size(&self) -> (f32, f32) {
        (
            f32::from(self.bounds.size.width),
            f32::from(self.bounds.size.height),
        )
    }
    pub fn cell(&self) -> f32 {
        self.cell
    }
    pub fn line(&self) -> f32 {
        self.line
    }
}

/// Each visible pane's grid geometry from the last paint.
pub type Geometry = Rc<RefCell<HashMap<TabId, Painted>>>;

/// Type size and line pitch from the settings. Lines snap to whole pixels so rows never blur.
#[derive(Clone, Copy)]
struct Metrics {
    font: f32,
    line: f32,
}

impl Metrics {
    fn of(app: &Blitz) -> Self {
        let terminal = &app.config.settings.terminal;
        Self {
            font: terminal.font_size,
            line: (terminal.font_size * terminal.line_height).round().max(1.),
        }
    }
}

/// Which of the terminal's fonts draws each character, learned as characters appear.
#[derive(Default)]
pub struct Coverage {
    families: Vec<SharedString>,
    generation: u64,
    fonts: HashMap<char, usize>,
}

/// Glyph coverage shared with the painter.
pub type SharedCoverage = Rc<RefCell<Coverage>>;

impl Coverage {
    /// Starts over when the fonts change.
    fn reset(&mut self, families: &[SharedString], generation: u64) {
        if self.families != families || self.generation != generation {
            self.families = families.to_vec();
            self.generation = generation;
            self.fonts.clear();
        }
    }

    /// The first font that has `ch`, or the primary one, whose platform fallback then applies.
    /// ASCII is taken to be in every terminal font.
    fn font_for(&mut self, ch: char, window: &Window, size: Pixels) -> usize {
        if ch.is_ascii() || self.families.len() < 2 {
            return 0;
        }
        let families = &self.families;
        *self.fonts.entry(ch).or_insert_with(|| {
            (0..families.len())
                .find(|&i| has_glyph(window, &font(families[i].clone()), size, ch))
                .unwrap_or(0)
        })
    }
}

/// Whether `font` itself draws `ch`. Shaping reports which font drew each glyph: a missing
/// character comes back in a platform fallback font, or as glyph 0, the missing-glyph box.
fn has_glyph(window: &Window, font: &gpui::Font, size: Pixels, ch: char) -> bool {
    let text = window.text_system();
    let id = text.resolve_font(font);
    let glyph = SharedString::from(ch.to_string());
    let run = TextRun {
        len: glyph.len(),
        font: font.clone(),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let layout = text.layout_line(glyph, size, &[run], None);
    !layout.runs.is_empty()
        && layout
            .runs
            .iter()
            .all(|run| run.font_id == id && run.glyphs.iter().all(|glyph| glyph.id.0 != 0))
}

/// Splits `text` where the drawing font changes: byte lengths, each with its font index.
fn segments(
    text: &str,
    coverage: &mut Coverage,
    window: &Window,
    size: Pixels,
) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for ch in text.chars() {
        let font = coverage.font_for(ch, window, size);
        match out.last_mut() {
            Some((len, last)) if *last == font => *len += ch.len_utf8(),
            _ => out.push((ch.len_utf8(), font)),
        }
    }
    out
}

fn local_link(token: &str, cwd: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
    let mut name = token;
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
    let path = std::path::Path::new(name);
    if path.is_absolute() {
        return Some(path.to_owned());
    }
    if path.has_root() || name.contains(':') {
        return None;
    }
    Some(cwd?.join(path))
}

#[test]
fn links_resolve_compiler_locations_only_with_a_known_directory() {
    let cwd = std::path::Path::new("project");
    assert_eq!(
        local_link("src/main.rs:13:7", Some(cwd)),
        Some(cwd.join("src/main.rs"))
    );
    assert_eq!(local_link("file.rs", None), None);
    assert_eq!(local_link("ssh://host", Some(cwd)), None);
    assert_eq!(local_link(r"\\host\share", Some(cwd)), None);
}

/// Clamp drags past the edge to the nearest grid cell.
fn cell_at(app: &Blitz, id: TabId, position: Point<Pixels>) -> Option<blitz_core::Cell> {
    let Painted {
        origin,
        cell,
        line,
        grid: (columns, rows),
        ..
    } = app.ui.cells.borrow().get(&id).copied()?;
    let x = (f32::from(position.x - origin.x) / cell).floor();
    let y = (f32::from(position.y - origin.y) / line).floor();
    let col = x.clamp(0., f32::from(columns.max(1) - 1)) as usize;
    let row = y.clamp(0., f32::from(rows.max(1) - 1)) as usize;
    Some(blitz_core::Cell::new(col, row))
}

/// Extends a text selection while the left button is held, anywhere in the window.
pub fn pointer_move(
    app: &mut Blitz,
    event: &MouseMoveEvent,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) {
    if !app.ui.selecting {
        return;
    }
    if event.pressed_button != Some(MouseButton::Left) {
        pointer_up(app, window, cx);
        return;
    }
    let Some(id) = app.selection.as_ref().map(|(id, _)| *id) else {
        return;
    };
    if let Some(cell) = cell_at(app, id, event.position) {
        app.dispatch(Action::ExtendText(cell), window, cx);
    }
}

pub fn pointer_up(app: &mut Blitz, window: &mut Window, cx: &mut Context<Blitz>) {
    if std::mem::take(&mut app.ui.selecting) {
        app.dispatch(Action::FinishText, window, cx);
    }
}

/// How much panes beside the focused one fade, as in WezTerm and Windows Terminal's
/// unfocused appearance: enough to tell at a glance, not enough to stop reading them.
const DIM: f32 = 0.6;

/// How long an empty pane waits before showing its loading mark, so a fast shell never flickers
/// it.
const LOADING_LOGO_DELAY: Duration = Duration::from_millis(300);

fn loading_logo(empty: bool, elapsed: Duration) -> bool {
    empty && elapsed >= LOADING_LOGO_DELAY
}

/// A run's type style, copied out so the painter never names the session's run type.
#[derive(Clone, Copy)]
struct Face {
    bold: bool,
    italic: bool,
    underline: bool,
}

impl Face {
    fn of(bold: bool, italic: bool, underline: bool) -> Self {
        Self {
            bold,
            italic,
            underline,
        }
    }
}

/// One pane's terminal. Only the focused pane shows a solid cursor and places the input caret;
/// beside it, other panes are dimmed.
pub fn pane(
    app: &mut Blitz,
    id: TabId,
    (focused, dim): (bool, bool),
    window: &mut Window,
    cx: &mut Context<Blitz>,
) -> AnyElement {
    let palette = app.palette();
    let ansi = palette.ansi();
    let color = move |source, value: Option<u32>, default: Hsla| {
        use blitz_core::ColorSource;
        match source {
            Some(ColorSource::Foreground) => palette.term_fg(),
            Some(ColorSource::Background) => palette.background(),
            Some(ColorSource::Ansi(i)) if i < 16 => rgb(ansi[i as usize].0).into(),
            _ => value.map(|c| rgb(c).into()).unwrap_or(default),
        }
    };
    let Some(tab) = app.live.get(&id) else {
        return div().into_any_element();
    };
    let session_id = tab.session.as_ref().map(blitz_ipc::Session::id);
    let (frame, loading, known, opened) = (tab.frame.clone(), tab.loading, tab.grid, tab.opened);
    let resizing = super::panes::resize_cursor(&app.ui.panes).is_some();
    let active = focused;
    let focused = focused && app.focus.is_focused(window);
    let (shift, fade) = if focused
        && !loading
        && app.config.settings.ui.smooth_typing
        && !app.ui.reduced.unwrap_or(false)
        && !resizing
        && app.selection.is_none()
        && let Some((col, row)) = frame.cursor
    {
        app.ui.typing.advance(id, col, row, Instant::now())
    } else {
        if active {
            app.ui.typing = Typing::default();
        }
        (0., None)
    };
    if shift != 0. || fade.is_some() {
        window.request_animation_frame();
    }
    let view: Entity<Blitz> = cx.entity();
    let caret = app.ui.caret.clone();
    let owns_caret = focused && app.rename.is_none();
    let error = frame.error.clone();
    let empty = loading && error.is_none() && frame.rows.iter().all(|row| row.is_empty());
    let starting = loading_logo(empty, opened.elapsed());
    // The first attached frame may be an empty grid. Wait for actual content so a slow
    // shell doesn't spend its reveal on the loading mark.
    let mut opacity = if dim { DIM } else { 1. };
    if let Some(arrival) = app.ui.restored_panes.get_mut(&id) {
        if error.is_some() || app.ui.reduced == Some(true) {
            app.ui.restored_panes.remove(&id);
        } else if !matches!(arrival, theme::Arrival::Pending)
            || frame
                .rows
                .iter()
                .flatten()
                .any(|run| !run.text.trim().is_empty() || run.bg.is_some())
        {
            let alpha = arrival.opacity(Instant::now(), false);
            if alpha < 1. {
                opacity *= alpha;
                window.request_animation_frame();
            } else {
                app.ui.restored_panes.remove(&id);
            }
        }
    }
    if empty && !starting {
        window.request_animation_frame();
    }
    let cells = app.ui.cells.clone();
    let selected = app
        .selection
        .as_ref()
        .filter(|(tab, _)| *tab == id)
        .and_then(|(_, s)| s.range(&frame));
    let metrics = Metrics::of(app);
    let t = &app.config.settings.terminal;
    let (pad_x, pad_y) = if app.config.settings.ui.compact {
        (t.padding_x.min(4.), t.padding_y.min(4.))
    } else {
        (t.padding_x, t.padding_y)
    };
    let weight = FontWeight(t.font_weight);
    let spacing = t.letter_spacing;
    let features = if t.ligatures {
        gpui::FontFeatures::default()
    } else {
        gpui::FontFeatures(std::sync::Arc::new(vec![
            ("liga".into(), 0),
            ("calt".into(), 0),
            ("clig".into(), 0),
        ]))
    };
    let cursor_style = app.config.settings.terminal.cursor_style;
    let smoothing = app.config.settings.terminal.anti_aliasing;
    let families = app.fonts.terminal(&app.config.settings);
    let primary = families[0].clone();
    let coverage = app.ui.coverage.clone();
    coverage.borrow_mut().reset(&families, app.fonts.generation);

    let surface = canvas(
        move |bounds, window, _| {
            let mut mono = font(primary.clone());
            mono.weight = weight;
            let font_id = window.text_system().resolve_font(&mono);
            let cell = window
                .text_system()
                .advance(font_id, px(metrics.font), 'm')
                .map(|s| s.width)
                .unwrap_or(px(metrics.font * 0.65));
            let cell = (f32::from(cell) + spacing).max(1.);
            let width = f32::from(bounds.size.width) - 2. * pad_x;
            let height = f32::from(bounds.size.height) - 2. * pad_y;
            let columns = (width / cell).floor().clamp(1., u16::MAX as f32) as u16;
            let rows = (height / metrics.line).floor().clamp(1., u16::MAX as f32) as u16;
            if known != (columns, rows) && !resizing {
                let view = view.clone();
                window.on_next_frame(move |window, cx| {
                    view.update(cx, |app, cx| {
                        app.dispatch(Action::Resize(id, columns, rows), window, cx)
                    });
                });
            }
            (cell, (columns, rows))
        },
        move |bounds, (cell, grid), window, cx| {
            let origin = bounds.origin + point(px(pad_x), px(pad_y));
            let cell_px = px(cell);
            let line = px(metrics.line);
            let at = |column: usize, row: usize| {
                origin + point(cell_px * column as f32, line * row as f32)
            };

            cells.borrow_mut().insert(
                id,
                Painted {
                    origin,
                    cell,
                    line: metrics.line,
                    bounds,
                    grid,
                },
            );

            for (r, runs) in frame.rows.iter().enumerate() {
                for run in runs.iter().filter(|run| run.bg.is_some()) {
                    window.paint_quad(fill(
                        Bounds::new(at(run.col, r), size(cell_px * run.width as f32, line)),
                        color(run.bg_source, run.bg, gpui::transparent_black()),
                    ));
                }
            }

            for &(row, col, width, current) in &frame.highlights {
                window.paint_quad(fill(
                    Bounds::new(at(col, row), size(cell_px * width as f32, line)),
                    palette.accent().opacity(if current { 0.58 } else { 0.24 }),
                ));
            }
            // The selection sits under the text, in the rename field's selection color.
            let columns = (f32::from(bounds.size.width) - 2. * pad_x) / cell;
            let columns = columns.floor().max(1.) as usize;
            for r in 0..frame.rows.len() {
                if let Some((first, last)) = selected.and_then(|s| row_span(s, r, columns)) {
                    let width = cell_px * (last + 1 - first) as f32;
                    window.paint_quad(fill(
                        Bounds::new(at(first, r), size(width, line)),
                        palette.selection(),
                    ));
                }
            }

            let mut coverage = coverage.borrow_mut();
            let previous = cx.text_rendering_mode();
            // GPUI shares this setting across windows. Restore it after painting the grid.
            cx.set_text_rendering_mode(match smoothing {
                AntiAliasing::Subpixel => TextRenderingMode::Subpixel,
                AntiAliasing::Grayscale => TextRenderingMode::Grayscale,
            });
            let mut paint =
                |window: &mut Window, pos, text: &str, width: usize, face: Face, fg: Hsla| {
                    let size = px(metrics.font);
                    let styles: Vec<_> = segments(text, &mut coverage, window, size)
                        .into_iter()
                        .map(|(len, index)| {
                            let mut mono = font(coverage.families[index].clone());
                            mono.features = features.clone();
                            mono.weight = weight;
                            if face.bold {
                                mono.weight = FontWeight::BOLD;
                            }
                            if face.italic {
                                mono.style = FontStyle::Italic;
                            }
                            TextRun {
                                len,
                                font: mono,
                                color: fg,
                                background_color: None,
                                underline: face.underline.then_some(UnderlineStyle {
                                    thickness: px(1.),
                                    color: Some(fg),
                                    wavy: false,
                                }),
                                strikethrough: None,
                            }
                        })
                        .collect();
                    let uniform = text.chars().count() == width;
                    let shaped = window.text_system().shape_line(
                        SharedString::from(text.to_owned()),
                        size,
                        &styles,
                        uniform.then_some(cell_px),
                    );
                    shaped
                        .paint(pos, line, TextAlign::Left, None, window, cx)
                        .ok();
                };

            for (r, runs) in frame.rows.iter().enumerate() {
                for run in runs {
                    if run.text.trim_end().is_empty() {
                        continue;
                    }
                    let face = Face::of(run.bold, run.italic, run.underline);
                    let fg = color(run.fg_source, run.fg, palette.term_fg());
                    paint(window, at(run.col, r), &run.text, run.width, face, fg);
                }
            }

            let mut caret_bounds = Bounds::new(origin, size(px(1.), line));
            if !loading && let Some((column, row)) = frame.cursor {
                caret_bounds = Bounds::new(at(column, row), size(cell_px, line));
                let mut block = caret_bounds;
                block.origin.x += cell_px * shift;
                if let Some((start, end, amount)) = fade {
                    for col in start..end {
                        let bg = frame
                            .rows
                            .get(row)
                            .and_then(|runs| {
                                runs.iter().find(|r| r.col <= col && col < r.col + r.width)
                            })
                            .map_or(palette.background(), |r| {
                                color(r.bg_source, r.bg, palette.background())
                            });
                        window.paint_quad(fill(
                            Bounds::new(at(col, row), size(cell_px, line)),
                            Hsla {
                                a: 0.36 * amount,
                                ..bg
                            },
                        ));
                    }
                }
                // A bar or underline leaves the glyph uncovered; unfocused, every style shows
                // as a hollow block, as in Windows Terminal.
                let thin = match cursor_style {
                    CursorStyle::Block => None,
                    CursorStyle::Bar => Some(Bounds::new(block.origin, size(px(2.), line))),
                    CursorStyle::Underline => Some(Bounds::new(
                        block.origin + point(px(0.), line - px(2.)),
                        size(cell_px, px(2.)),
                    )),
                };
                if focused && let Some(thin) = thin {
                    window.paint_quad(fill(thin, palette.cursor()));
                } else if focused && shift != 0. {
                    // Keep the glyphs fixed to the grid while the block crosses them.
                    window.paint_quad(fill(
                        block,
                        Hsla {
                            a: 1. - 0.45 * shift.abs().min(1.),
                            ..palette.cursor()
                        },
                    ));
                } else if focused {
                    window.paint_quad(fill(block, palette.cursor()));
                    // Redraw the covered glyph in the background color.
                    let covered = frame.rows.get(row).and_then(|runs| {
                        runs.iter().find(|run| {
                            run.col <= column
                                && column < run.col + run.width
                                && run.text.chars().count() == run.width
                        })
                    });
                    if let Some(run) = covered
                        && let Some(ch) = run.text.chars().nth(column - run.col)
                        && !ch.is_whitespace()
                    {
                        let glyph = ch.to_string();
                        paint(
                            window,
                            block.origin,
                            &glyph,
                            1,
                            Face::of(run.bold, run.italic, false),
                            palette.background(),
                        );
                    }
                } else {
                    window.paint_quad(outline(block, palette.cursor(), gpui::BorderStyle::Solid));
                }
            }
            cx.set_text_rendering_mode(previous);
            if let Some(id) = session_id {
                blitz_diagnostics::stage(id, blitz_diagnostics::Stage::Painted);
            }
            if owns_caret {
                caret.set(Some(caret_bounds));
            }
        },
    )
    .size_full();

    div()
        .id(("terminal", id.0 as usize))
        .relative()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .cursor_text()
        .opacity(opacity)
        .font_family(families[0].clone())
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                let Some(cell) = cell_at(app, id, event.position) else {
                    // Not painted yet: focus the pane at least.
                    app.dispatch(Action::Select(id), window, cx);
                    return;
                };
                if (event.modifiers.control
                    || (cfg!(target_os = "macos") && event.modifiers.platform))
                    && !event.modifiers.shift
                    && event.click_count == 1
                    && let Some(tab) = app.live.get(&id)
                {
                    let frame = &tab.frame;
                    let (lo, hi) = frame.word_at(cell);
                    let token = frame.text_between(
                        blitz_core::Cell::new(lo, cell.row),
                        blitz_core::Cell::new(hi, cell.row),
                    );
                    let token = token.trim_end_matches(['.', ':', '!', '?']);
                    if token.starts_with("https://") || token.starts_with("http://") {
                        cx.open_url(token);
                        return;
                    }
                    if let Some(path) =
                        local_link(token, frame.cwd.as_deref().or(tab.launch.cwd.as_deref()))
                    {
                        cx.spawn(async move |_, cx| {
                            if let Some(path) = cx
                                .background_spawn(async move { path.exists().then_some(path) })
                                .await
                            {
                                cx.update(|cx| cx.reveal_path(&path));
                            }
                        })
                        .detach();
                        return;
                    }
                }
                let unit = Unit::from_clicks(event.click_count);
                let extend = event.modifiers.shift && unit == Unit::Cell;
                app.ui.selecting = true;
                app.dispatch(Action::SelectText(id, cell, unit, extend), window, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                app.dispatch(Action::TerminalMenu(id, event.position), window, cx);
            }),
        )
        .on_scroll(cx.listener(move |app, event: &ScrollEvent, window, cx| {
            let line = Metrics::of(app).line;
            let delta = f32::from(event.delta.pixel_delta(px(line)).y);
            app.ui.wheel += delta / line;
            let lines = app.ui.wheel.trunc() as i32;
            if lines != 0 {
                app.ui.wheel -= lines as f32;
                app.dispatch(Action::Scroll(id, lines), window, cx);
            }
        }))
        .child(surface)
        .children(starting.then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(icons::LOGO, 64., palette.muted().opacity(0.16)))
        }))
        .children(error.map(|message| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .font_family(theme::UI_FONT)
                .text_size(px(12.))
                .line_height(px(16.))
                .child(icon(icons::ALERT, icons::SIZE, palette.danger_text()))
                .child(
                    div()
                        .max_w(px(420.))
                        .px(px(16.))
                        .text_center()
                        .text_color(palette.muted())
                        .child(SharedString::from(message)),
                )
        }))
        .into_any_element()
}

/// Shared caret bounds for the platform input handler.
pub type Caret = Rc<Cell<Option<Bounds<Pixels>>>>;
