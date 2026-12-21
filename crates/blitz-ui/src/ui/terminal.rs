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
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

use blitz_core::TabId;
use gpui::{
    AnyElement, Bounds, ContentMask, Context, Entity, ExternalPaths, FontStyle, FontWeight, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, ParentElement,
    Pixels, Point, ScrollEvent, SharedString, StatefulInteractiveElement, Styled, TextAlign,
    TextRun, UnderlineStyle, Window, canvas, div, fill, font, outline, point,
    prelude::FluentBuilder, px, rgb, size,
};

use super::{
    icons::{self, icon},
    links, theme,
};
use crate::{
    Action, Blitz, banner,
    selection::{Unit, row_span},
};
use blitz_settings::{AntiAliasing, CursorStyle, Level};
use gpui::TextRenderingMode;

/// Only the focused pane animates. Never retain typed text or a screen snapshot.
#[derive(Default)]
pub struct Typing {
    last: Option<Cursor>,
    glide: Option<(theme::Tween, theme::Tween)>,
    input: Option<Instant>,
    fades: Vec<(usize, usize, Instant)>,
}

/// Where a pane's cursor is in the viewport.
#[derive(Clone, Copy)]
struct Cursor {
    id: TabId,
    col: usize,
    row: usize,
    /// The newest rows show, so a move is the cursor's own rather than the view's.
    at_bottom: bool,
}

/// How far the cursor is drawn from its cell, and the columns in its row still fading in with
/// how much of each is covered.
#[derive(Debug, Default, PartialEq)]
struct Motion {
    shift: (f32, f32),
    fades: Vec<(usize, usize, f32)>,
}

impl Typing {
    pub fn typed(&mut self) {
        self.input = Some(Instant::now());
    }

    fn advance(&mut self, cursor: Cursor, level: Level, now: Instant) -> Motion {
        let Cursor { id, col, row, .. } = cursor;
        let strong = level == Level::Strong;
        let (glide, curve) = if strong {
            (180, theme::EASE)
        } else {
            (72, theme::EASE_OUT)
        };
        let (fade, cover) = if strong { (240, 0.72) } else { (110, 0.36) };
        let old = self.last.replace(cursor).filter(|old| {
            let near = strong || (old.row == row && col.abs_diff(old.col) <= 6);
            old.id == id && old.at_bottom && cursor.at_bottom && near
        });
        let at = || (theme::Tween::at(col as f32), theme::Tween::at(row as f32));
        let Some(old) = old else {
            self.glide = Some(at());
            self.fades.clear();
            self.input = None;
            return Motion::default();
        };
        let (x, y) = self.glide.get_or_insert_with(at);
        if (old.col, old.row) != (col, row) {
            x.retarget(col as f32, glide, curve, now, false);
            y.retarget(row as f32, glide, curve, now, false);
            let forward = old.row == row && col > old.col;
            if !(strong && forward) {
                self.fades.clear();
            }
            let typed = self
                .input
                .take()
                .is_some_and(|t| theme::progress(t, 250, now, false) < 1.);
            if typed && forward {
                self.fades.push((old.col, col, now));
            }
        }
        self.fades
            .retain(|&(_, _, t)| theme::progress(t, fade, now, false) < 1.);
        Motion {
            shift: (x.value(now) - col as f32, y.value(now) - row as f32),
            fades: self
                .fades
                .iter()
                .map(|&(start, end, t)| {
                    let remaining = 1. - theme::progress(t, fade, now, false);
                    (start, end, cover * remaining * remaining)
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod motion_tests {
    use super::*;
    use std::time::Duration;

    fn at(col: usize, row: usize) -> Cursor {
        Cursor {
            id: TabId(1),
            col,
            row,
            at_bottom: true,
        }
    }

    #[test]
    fn cursor_glides_but_only_recent_typing_fades() {
        let mut motion = Typing::default();
        let now = Instant::now();
        let level = Level::Subtle;
        assert_eq!(motion.advance(at(2, 0), level, now), Motion::default());
        let moved = motion.advance(at(3, 0), level, now);
        assert!(moved.shift.0 < 0. && moved.fades.is_empty());
        motion.typed();
        let start = Instant::now() + Duration::from_millis(100);
        let typed = motion.advance(at(4, 0), level, start);
        assert!(typed.shift.0 < 0. && typed.shift.1 == 0.);
        assert_eq!(typed.fades, [(3, 4, 0.36)]);
        let later = motion.advance(at(4, 0), level, start + Duration::from_millis(25));
        assert!(later.shift.0 > typed.shift.0 && later.shift.0 < 0.);
        assert_eq!(
            motion.advance(at(4, 0), level, start + Duration::from_millis(120)),
            Motion::default()
        );
    }

    #[test]
    fn jumps_wraps_and_pane_changes_snap() {
        let mut motion = Typing::default();
        let now = Instant::now();
        for (tab, col, row) in [(1, 0, 0), (1, 30, 0), (1, 29, 1), (2, 28, 1)] {
            let cursor = Cursor {
                id: TabId(tab),
                ..at(col, row)
            };
            assert_eq!(
                motion.advance(cursor, Level::Subtle, now),
                Motion::default()
            );
        }
    }

    #[test]
    fn strong_motion_crosses_rows_and_keeps_every_typed_cell_fading() {
        let mut motion = Typing::default();
        let now = Instant::now();
        let level = Level::Strong;
        motion.advance(at(40, 2), level, now);
        assert_eq!(motion.advance(at(2, 3), level, now).shift, (38., -1.));

        motion.typed();
        let start = Instant::now() + Duration::from_millis(100);
        motion.advance(at(3, 3), level, start);
        motion.typed();
        let next = motion.advance(at(4, 3), level, start + Duration::from_millis(80));
        let spans: Vec<_> = next.fades.iter().map(|f| (f.0, f.1)).collect();
        assert_eq!(spans, [(2, 3), (3, 4)]);
        assert!(next.fades[0].2 < next.fades[1].2);

        // Scrolling the history moves the view, not the cursor.
        let scrolled = Cursor {
            at_bottom: false,
            ..at(4, 8)
        };
        let end = start + Duration::from_millis(90);
        assert_eq!(motion.advance(scrolled, level, end), Motion::default());
        assert_eq!(motion.advance(at(4, 3), level, end), Motion::default());
    }
    #[test]
    fn loading_logo_waits_out_short_startups() {
        assert!(!loading_logo(false, LOADING_LOGO_DELAY));
        assert!(!loading_logo(true, Duration::from_millis(299)));
        assert!(loading_logo(true, LOADING_LOGO_DELAY));
    }

    #[test]
    fn loading_mark_schedules_one_delayed_redraw() {
        assert_eq!(
            loading_delay(true, Duration::from_millis(100)),
            Some(Duration::from_millis(200))
        );
        assert_eq!(loading_delay(true, LOADING_LOGO_DELAY), None);
        assert_eq!(loading_delay(false, Duration::ZERO), None);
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
    /// A grid cell in window coordinates.
    pub fn cell_bounds(&self, col: usize, row: usize) -> Bounds<Pixels> {
        let at = point(px(self.cell * col as f32), px(self.line * row as f32));
        Bounds::new(self.origin + at, size(px(self.cell), px(self.line)))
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

/// Which of the terminal's fonts draws each character, learned as characters appear, and the
/// caches that keep repeated frames from redoing the same work.
#[derive(Default)]
pub struct Coverage {
    families: Vec<SharedString>,
    generation: u64,
    fonts: HashMap<char, usize>,
    canvases: HashMap<TabId, CanvasCache>,
    pointers: HashMap<TabId, PointerCache>,
    loading: HashMap<TabId, Instant>,
}

struct CanvasCache {
    frame: Weak<blitz_core::Frame>,
    columns: u16,
    previous: Option<blitz_core::Background>,
    result: Option<blitz_core::Background>,
}

struct PointerCache {
    frame: Weak<blitz_core::Frame>,
    cell: blitz_core::Cell,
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

    /// Drops per-pane caches for tabs that no longer exist.
    fn retain(&mut self, live: impl Fn(TabId) -> bool) {
        self.canvases.retain(|&id, _| live(id));
        self.pointers.retain(|&id, _| live(id));
        self.loading.retain(|&id, _| live(id));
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

/// Splits `text` where the drawing font changes into `out`: byte lengths, each with its font
/// index. Reuses the caller's buffer and takes the common single-font and ASCII paths without
/// walking every character.
fn segments(
    text: &str,
    coverage: &mut Coverage,
    window: &Window,
    size: Pixels,
    out: &mut Vec<(usize, usize)>,
) {
    out.clear();
    if text.is_empty() {
        return;
    }
    if text.is_ascii() || coverage.families.len() < 2 {
        out.push((text.len(), 0));
        return;
    }
    for ch in text.chars() {
        let font = coverage.font_for(ch, window, size);
        match out.last_mut() {
            Some((len, last)) if *last == font => *len += ch.len_utf8(),
            _ => out.push((ch.len_utf8(), font)),
        }
    }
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

/// The grid cell under a position, or None in the pane's padding.
fn grid_cell_at(app: &Blitz, id: TabId, position: Point<Pixels>) -> Option<blitz_core::Cell> {
    let painted = app.ui.cells.borrow().get(&id).copied()?;
    let (columns, rows) = painted.grid;
    let grid = size(
        px(painted.cell * f32::from(columns)),
        px(painted.line * f32::from(rows)),
    );
    if !Bounds::new(painted.origin, grid).contains(&position) {
        return None;
    }
    cell_at(app, id, position)
}

/// The link under the pointer, which may name a path that does not exist.
fn link_at(app: &Blitz, id: TabId, position: Point<Pixels>) -> Option<links::Link> {
    let cell = grid_cell_at(app, id, position)?;
    let tab = app.live.get(&id)?;
    let cwd = tab.frame.cwd.as_deref().or(tab.launch.cwd.as_deref());
    links::find(&tab.frame, cell, cwd)
}

/// Whether the pointer entered a new cell on a new frame for this pane.
fn pointer_moved(app: &mut Blitz, id: TabId, cell: blitz_core::Cell) -> bool {
    let Some(frame) = app.live.get(&id).map(|tab| tab.frame.clone()) else {
        return true;
    };
    let coverage = app.ui.coverage.clone();
    let mut cache = coverage.borrow_mut();
    let same = cache.pointers.get(&id).is_some_and(|last| {
        last.cell == cell
            && last
                .frame
                .upgrade()
                .is_some_and(|known| Arc::ptr_eq(&known, &frame))
    });
    if same {
        return false;
    }
    cache.pointers.insert(
        id,
        PointerCache {
            frame: Arc::downgrade(&frame),
            cell,
        },
    );
    true
}

/// A pointer held past the rows of the pane whose text it selects.
#[derive(Clone, Copy)]
pub struct Drag {
    position: Point<Pixels>,
    /// The part of a row scrolled so far, between whole ones.
    carry: f32,
}

/// How often a drag past the pane scrolls it.
const DRAG_TICK: Duration = Duration::from_millis(50);

/// Rows per second a pointer `distance` rows past the pane scrolls: slow enough beside the edge
/// to stop on a line, and faster farther out.
fn drag_speed(distance: f32) -> f32 {
    distance.signum() * (10. + 14. * distance.abs()).min(240.)
}

#[test]
fn dragging_farther_out_scrolls_faster() {
    assert!(drag_speed(0.1) > 10. && drag_speed(0.1) < 15.);
    assert!(drag_speed(-4.) < drag_speed(-1.));
    assert_eq!(drag_speed(-100.), -240.);
}

/// Rows from the pane's nearest edge to a pointer past it, negative above it. The outermost
/// pixels always count, for a pane without padding at the edge of the screen.
fn past_edge(app: &Blitz, id: TabId, position: Point<Pixels>) -> Option<f32> {
    let pane = app.ui.cells.borrow().get(&id).copied()?;
    let top = pane.origin.y.max(pane.bounds.top() + px(2.));
    let bottom =
        (pane.origin.y + px(pane.line * f32::from(pane.grid.1))).min(pane.bounds.bottom() - px(2.));
    let distance = if position.y < top {
        position.y - top
    } else if position.y >= bottom {
        (position.y - bottom).max(px(1.))
    } else {
        return None;
    };
    Some(f32::from(distance) / pane.line)
}

fn map_mouse_button(button: MouseButton) -> Option<blitz_core::MouseButton> {
    match button {
        MouseButton::Left => Some(blitz_core::MouseButton::Left),
        MouseButton::Middle => Some(blitz_core::MouseButton::Middle),
        MouseButton::Right => Some(blitz_core::MouseButton::Right),
        MouseButton::Navigate(gpui::NavigationDirection::Back) => {
            Some(blitz_core::MouseButton::Back)
        }
        MouseButton::Navigate(gpui::NavigationDirection::Forward) => {
            Some(blitz_core::MouseButton::Forward)
        }
    }
}

fn mouse_mods(mods: gpui::Modifiers) -> blitz_core::Mods {
    blitz_core::Mods {
        shift: mods.shift,
        ctrl: mods.control,
        alt: mods.alt,
    }
}

fn send_mouse(
    app: &Blitz,
    id: TabId,
    action: blitz_core::MouseAction,
    button: Option<blitz_core::MouseButton>,
    cell: blitz_core::Cell,
    mods: blitz_core::Mods,
    any_pressed: bool,
) {
    if let Some(session) = app.live.get(&id).and_then(|tab| tab.session.as_ref()) {
        session.mouse(
            action,
            button,
            cell.col as u16,
            cell.row as u16,
            mods,
            any_pressed,
        );
    }
}

/// Tells a program tracking the mouse that the button it was sent is up again.
pub fn release_button(app: &mut Blitz, released: MouseButton) {
    if let Some((id, button, last)) = app.ui.mouse_tracked
        && map_mouse_button(released) == Some(button)
    {
        app.ui.mouse_tracked = None;
        send_mouse(
            app,
            id,
            blitz_core::MouseAction::Release,
            Some(button),
            last,
            blitz_core::Mods::default(),
            false,
        );
    }
}

/// Extends a text selection while the left button is held, anywhere on the screen.
pub fn pointer_move(
    app: &mut Blitz,
    event: &MouseMoveEvent,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) {
    if let Some((id, button, _)) = app.ui.mouse_tracked {
        if event.pressed_button.is_none() {
            pointer_up(app, window, cx);
            return;
        }
        if let Some(cell) = grid_cell_at(app, id, event.position) {
            app.ui.mouse_tracked = Some((id, button, cell));
            send_mouse(
                app,
                id,
                blitz_core::MouseAction::Motion,
                Some(button),
                cell,
                mouse_mods(event.modifiers),
                true,
            );
        }
        return;
    }
    if !app.ui.selecting {
        return;
    }
    if event.pressed_button != Some(MouseButton::Left) {
        app.ui.pressed_link = None;
        pointer_up(app, window, cx);
        return;
    }
    let Some(id) = app.selection.as_ref().map(|(id, _)| *id) else {
        return;
    };
    if let Some(cell) = cell_at(app, id, event.position) {
        app.dispatch(Action::ExtendText(cell), window, cx);
    }
    if past_edge(app, id, event.position).is_none() {
        app.ui.drag = None;
        return;
    }
    app.ui.drag = Some(Drag {
        position: event.position,
        carry: app.ui.drag.map_or(0., |drag| drag.carry),
    });
    if !std::mem::replace(&mut app.ui.dragging, true) {
        cx.spawn(async move |view, cx| {
            while view.update(cx, scroll_drag).unwrap_or(false) {
                cx.background_executor().timer(DRAG_TICK).await;
            }
        })
        .detach();
    }
}

/// Scrolls toward a pointer held past the pane. False once it is released or back inside.
fn scroll_drag(app: &mut Blitz, _: &mut Context<Blitz>) -> bool {
    app.ui.dragging = scroll_drag_step(app).is_some();
    app.ui.dragging
}

fn scroll_drag_step(app: &mut Blitz) -> Option<()> {
    let mut drag = app.ui.drag?;
    let id = app.selection.as_ref().map(|(id, _)| *id)?;
    let distance = past_edge(app, id, drag.position)?;
    let tab = app.live.get(&id)?;
    // A full-screen program has no history to scroll.
    let view = tab.frame.view?;
    drag.carry += drag_speed(distance) * DRAG_TICK.as_secs_f32();
    let below = view.total.saturating_sub(view.top + tab.frame.rows.len());
    let rows = (drag.carry.trunc() as i32).clamp(-(view.top as i32), below as i32);
    drag.carry = drag.carry.fract();
    if rows != 0 {
        tab.session.as_ref()?.scroll(-rows, None);
    }
    app.ui.drag = Some(drag);
    Some(())
}

/// Extends a selection that scrolls its pane to the row now under the pointer.
pub fn follow_drag(app: &mut Blitz, id: TabId) {
    if let Some(drag) = app.ui.drag
        && let Some(cell) = cell_at(app, id, drag.position)
        && let Some(tab) = app.live.get(&id)
        && let Some((_, selection)) = app.selection.as_mut().filter(|(tab, _)| *tab == id)
    {
        selection.extend(&tab.frame, cell);
    }
}

pub fn pointer_up(app: &mut Blitz, window: &mut Window, cx: &mut Context<Blitz>) {
    if let Some((id, button, last)) = app.ui.mouse_tracked.take() {
        send_mouse(
            app,
            id,
            blitz_core::MouseAction::Release,
            Some(button),
            last,
            blitz_core::Mods::default(),
            false,
        );
        return;
    }
    let link = app.ui.pressed_link.take();
    app.ui.drag = None;
    if std::mem::take(&mut app.ui.selecting) {
        let clicked = app
            .selection()
            .is_some_and(|selection| selection.range().is_none());
        app.dispatch(Action::FinishText, window, cx);
        if clicked && let Some(link) = link {
            links::open(link, cx);
        }
    }
}
/// How much panes beside the focused one fade, as in WezTerm and Windows Terminal's
/// unfocused appearance: enough to tell at a glance, not enough to stop reading them.
const DIM: f32 = 0.6;

/// Which row of the startup banner's logo `rows[index]` is. Its neighbors must be the rest of
/// the logo, as far as they are on screen, since other output could hold one such row.
fn banner_row(rows: &[blitz_core::Row], index: usize) -> Option<usize> {
    let shows = |row: &[blitz_core::Run], art: &str| {
        row.first().is_some_and(|first| {
            first.col == 0 && first.bold && first.text.trim_end() == art.trim_end()
        })
    };
    (0..banner::LOGO.len()).find(|&art| {
        shows(&rows[index], banner::LOGO[art])
            && banner::LOGO.iter().enumerate().all(|(other, line)| {
                (index + other)
                    .checked_sub(art)
                    .and_then(|at| rows.get(at))
                    .is_none_or(|row| shows(row, line))
            })
    })
}

/// The live theme color of one run on logo row `art`, so existing tabs update immediately when
/// the theme changes.
fn banner_color(
    art: usize,
    row: &[blitz_core::Run],
    run: &blitz_core::Run,
    palette: theme::Palette,
) -> Option<Hsla> {
    // Both version rows always carry text, and the tip's row does where it fits.
    let texts = [banner::VERSION_ROW, banner::SHELL_ROW, banner::TIP_ROW];
    if !texts.contains(&art) && row.iter().skip(1).any(|r| !r.text.trim().is_empty()) {
        return None;
    }
    if run.col == 0 {
        return Some(palette.accent());
    }
    if run.col < banner::TEXT_COLUMN {
        return None;
    }
    // "Blitz" is bold in the foreground color; the rest of the text is muted.
    if art == banner::VERSION_ROW && run.col == banner::TEXT_COLUMN && run.text == "Blitz" {
        return Some(palette.fg());
    }
    Some(palette.muted())
}

/// Whether text chosen for a program's `canvas` stays readable on the theme's background.
fn blends(canvas: Hsla, background: Hsla) -> bool {
    (canvas.l - background.l).abs() <= 0.25
}

#[test]
fn banner_runs_use_live_theme_colors() {
    let run = |col: usize, text: &str, bold: bool| blitz_core::Run {
        col,
        width: text.len(),
        text: text.to_owned(),
        bold,
        fg: Some(0x123456),
        ..blitz_core::Run::default()
    };
    let theme = blitz_plugins::Theme {
        ui: blitz_plugins::theme::Ui {
            background: blitz_plugins::theme::Color(0x000000),
            foreground: blitz_plugins::theme::Color(0x111111),
            active_text: blitz_plugins::theme::Color(0x222222),
            muted: blitz_plugins::theme::Color(0x333333),
            border: blitz_plugins::theme::Color(0x444444),
            hover: blitz_plugins::theme::Color(0x555555),
            active: blitz_plugins::theme::Color(0x666666),
            accent: blitz_plugins::theme::Color(0x777777),
            danger: blitz_plugins::theme::Color(0x888888),
            warning: blitz_plugins::theme::Color(0x999999),
        },
        terminal: blitz_plugins::theme::Terminal {
            foreground: blitz_plugins::theme::Color(0x111111),
            cursor: blitz_plugins::theme::Color(0x111111),
            black: blitz_plugins::theme::Color(0x000000),
            white: blitz_plugins::theme::Color(0xffffff),
        },
        syntax: blitz_plugins::theme::Syntax {
            keyword: blitz_plugins::theme::Color(0xaa0000),
            string: blitz_plugins::theme::Color(0x00aa00),
            function: blitz_plugins::theme::Color(0xaaaa00),
            variable: blitz_plugins::theme::Color(0x0000aa),
            constant: blitz_plugins::theme::Color(0xaa00aa),
            type_name: blitz_plugins::theme::Color(0x00aaaa),
            comment: blitz_plugins::theme::Color(0x808080),
        },
        bright: blitz_plugins::theme::Bright {
            red: blitz_plugins::theme::Color(0xff0000),
            green: blitz_plugins::theme::Color(0x00ff00),
            yellow: blitz_plugins::theme::Color(0xffff00),
            blue: blitz_plugins::theme::Color(0x0000ff),
            magenta: blitz_plugins::theme::Color(0xff00ff),
            cyan: blitz_plugins::theme::Color(0x00ffff),
            white: blitz_plugins::theme::Color(0xffffff),
        },
    };
    let palette = theme::Palette::from_theme(theme);

    let mut rows: Vec<_> = banner::LOGO
        .iter()
        .map(|line| vec![run(0, line, true)])
        .collect();
    let column = banner::TEXT_COLUMN;
    rows[3].extend([run(column, "Blitz", true), run(column + 5, " 0.4.0", false)]);
    rows[4].push(run(column, "PowerShell 7.5", false));
    rows[6].push(run(column, "Double-click a tab to rename it.", false));
    let shared = |rows: &[Vec<blitz_core::Run>]| -> Vec<blitz_core::Row> {
        rows.iter().map(|row| row.as_slice().into()).collect()
    };
    let colored = |rows: &[blitz_core::Row], row: usize, at: usize| {
        banner_row(rows, row).and_then(|art| banner_color(art, &rows[row], &rows[row][at], palette))
    };

    let rows = shared(&rows);
    assert_eq!(colored(&rows, 0, 0), Some(palette.accent()));
    assert_eq!(colored(&rows, 3, 1), Some(palette.fg()));
    assert_eq!(colored(&rows, 3, 2), Some(palette.muted()));
    assert_eq!(colored(&rows, 4, 1), Some(palette.muted()));
    assert_eq!(colored(&rows, 6, 1), Some(palette.muted()));
    // The last row looks like the first and is told apart by its neighbors.
    assert_eq!(colored(&rows, 8, 0), Some(palette.accent()));
    // Scrolled half out of view, the rest keeps its colors.
    assert_eq!(colored(&rows[4..], 0, 1), Some(palette.muted()));

    let other = shared(&[
        vec![run(0, banner::LOGO[1], true)],
        vec![run(0, "hello world", false)],
    ]);
    assert_eq!(colored(&other, 0, 0), None);
    assert_eq!(colored(&other, 1, 0), None);
}
#[test]
fn only_a_similar_canvas_blends_into_the_theme() {
    let at = |value: u32| Hsla::from(rgb(value));
    assert!(blends(at(0x282a36), at(0x000000)));
    assert!(blends(at(0xfdf6e3), at(0xffffff)));
    assert!(!blends(at(0xfdf6e3), at(0x1a1b26)));
    assert!(!blends(at(0x282a36), at(0xffffff)));
}

/// How long an empty pane waits before showing its loading mark, so a fast shell never flickers
/// it.
const LOADING_LOGO_DELAY: Duration = Duration::from_millis(300);

fn loading_logo(empty: bool, elapsed: Duration) -> bool {
    empty && elapsed >= LOADING_LOGO_DELAY
}

/// How long an empty loading pane still has to wait before its mark shows.
fn loading_delay(empty: bool, elapsed: Duration) -> Option<Duration> {
    (empty && elapsed < LOADING_LOGO_DELAY).then(|| LOADING_LOGO_DELAY - elapsed)
}

/// A run's type style, copied out so the painter never names the session's run type.
#[derive(Clone, Copy)]
struct Face {
    bold: bool,
    italic: bool,
    underline: blitz_core::UnderlineStyle,
    underline_color: Option<Hsla>,
    strikethrough: bool,
    overline: bool,
}

impl Face {
    fn from_run(run: &blitz_core::Run) -> Self {
        let underline = if run.underline_style != blitz_core::UnderlineStyle::None {
            run.underline_style
        } else {
            blitz_core::UnderlineStyle::None
        };
        Self {
            bold: run.bold,
            italic: run.italic,
            underline,
            underline_color: run.underline_color.map(|c| rgb(c).into()),
            strikethrough: run.strikethrough,
            overline: run.overline,
        }
    }
}

fn text_run(
    family: SharedString,
    len: usize,
    face: Face,
    fg: Hsla,
    weight: FontWeight,
    features: &gpui::FontFeatures,
) -> TextRun {
    let mut mono = font(family);
    mono.features = features.clone();
    mono.weight = weight;
    if face.bold {
        mono.weight = FontWeight::BOLD;
    }
    if face.italic {
        mono.style = FontStyle::Italic;
    }
    let ul_color = face.underline_color.unwrap_or(fg);
    let underline = match face.underline {
        blitz_core::UnderlineStyle::Single | blitz_core::UnderlineStyle::Double => {
            Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(ul_color),
                wavy: false,
            })
        }
        blitz_core::UnderlineStyle::Curly => Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(ul_color),
            wavy: true,
        }),
        _ => None,
    };
    let strikethrough = face.strikethrough.then_some(gpui::StrikethroughStyle {
        thickness: px(1.),
        color: Some(fg),
    });
    TextRun {
        len,
        font: mono,
        color: fg,
        background_color: None,
        underline,
        strikethrough,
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
    let coverage = app.ui.coverage.clone();
    coverage
        .borrow_mut()
        .retain(|tab| app.live.contains_key(&tab));
    let Some(tab) = app.live.get(&id) else {
        return div().into_any_element();
    };
    let canvas_bg = if app.config.settings.terminal.program_background {
        coverage.borrow_mut().canvases.remove(&id);
        app.ui.canvases.remove(&id);
        None
    } else {
        let previous = app.ui.canvases.get(&id).copied();
        let columns = tab.grid.0;
        let mut cache = coverage.borrow_mut();
        let found = match cache.canvases.get(&id) {
            Some(entry)
                if entry.columns == columns
                    && entry.previous == previous
                    && entry
                        .frame
                        .upgrade()
                        .is_some_and(|frame| Arc::ptr_eq(&frame, &tab.frame)) =>
            {
                entry.result
            }
            _ => {
                let result = tab.frame.canvas(usize::from(columns), previous);
                cache.canvases.insert(
                    id,
                    CanvasCache {
                        frame: Arc::downgrade(&tab.frame),
                        columns,
                        previous,
                        result,
                    },
                );
                result
            }
        };
        drop(cache);
        match found {
            Some(found) => app.ui.canvases.insert(id, found),
            None => app.ui.canvases.remove(&id),
        };
        found.filter(|&(source, value)| {
            let canvas = color(source, Some(value), palette.background());
            blends(canvas, palette.background())
        })
    };
    // A program's canvas becomes the theme's, also where it is drawn as text, such as in the
    // rounded ends of a label.
    let color = move |source, value: Option<u32>, default: Hsla| {
        if canvas_bg.is_some_and(|(s, v)| (s, Some(v)) == (source, value)) {
            palette.background()
        } else {
            color(source, value, default)
        }
    };
    let session_id = tab.session.as_ref().map(blitz_ipc::Session::id);
    let (frame, loading, known, opened) = (tab.frame.clone(), tab.loading, tab.grid, tab.opened);
    let resizing = super::panes::resize_cursor(&app.ui.panes).is_some();
    let active = focused;
    let focused = focused && app.focus.is_focused(window);
    let still = resizing || app.ui.reduced.unwrap_or(false);
    let now = Instant::now();
    let level = match app.config.settings.ui.smooth_scrolling {
        _ if still => Level::Off,
        level => level,
    };
    let glide = app.ui.glides.entry(id).or_default();
    let lag = glide.advance(&frame, level, now);
    let beyond = glide.beyond(&frame, lag);
    let level = app.config.settings.ui.smooth_typing;
    let motion = if focused
        && !loading
        && level != Level::Off
        && !still
        && app.selection.is_none()
        && let Some((col, row)) = frame.cursor
    {
        let cursor = Cursor {
            id,
            col,
            row,
            at_bottom: frame.at_bottom(),
        };
        app.ui.typing.advance(cursor, level, now)
    } else {
        if active {
            app.ui.typing = Typing::default();
        }
        Motion::default()
    };
    if lag != 0. || motion != Motion::default() {
        window.request_animation_frame();
    }
    let view: Entity<Blitz> = cx.entity();
    let caret = app.ui.caret.clone();
    let owns_caret = focused && app.rename.is_none();
    let error = frame.error.clone();
    let mouse_tracking = frame.mouse_tracking;
    let cached_images: Vec<(
        blitz_core::ImagePlacement,
        std::sync::Arc<gpui::RenderImage>,
    )> = frame
        .images
        .iter()
        .filter_map(|p| {
            let image = super::render_image(&mut app.ui.images, p.data.as_ref()?)?;
            Some((p.clone(), image))
        })
        .collect();
    let known_cell = app
        .ui
        .cell_sizes
        .get(&id)
        .filter(|(session, _)| *session == session_id)
        .map(|(_, cell)| *cell);
    let has_blink = frame
        .rows
        .iter()
        .flat_map(|row| row.iter())
        .any(|r| r.blink);
    let blink_dim = has_blink
        && app.ui.reduced != Some(true)
        && ((std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            / 500)
            % 2
            == 1);
    if has_blink && app.ui.reduced != Some(true) && !std::mem::replace(&mut app.ui.blinking, true) {
        cx.spawn_in(window, async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = view.update(cx, |app, cx| {
                app.ui.blinking = false;
                cx.notify();
            });
        })
        .detach();
    }
    let empty = loading && error.is_none() && frame.rows.iter().all(|row| row.is_empty());
    let elapsed = opened.elapsed();
    let starting = loading_logo(empty, elapsed);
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
                .flat_map(|row| row.iter())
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
    if let Some(wait) = loading_delay(empty, elapsed) {
        let schedule = {
            let mut cache = coverage.borrow_mut();
            if let std::collections::hash_map::Entry::Vacant(slot) = cache.loading.entry(id) {
                slot.insert(opened + LOADING_LOGO_DELAY);
                true
            } else {
                false
            }
        };
        if schedule {
            cx.spawn_in(window, async move |view, cx| {
                cx.background_executor().timer(wait).await;
                let _ = view.update(cx, |app, cx| {
                    app.ui.coverage.borrow_mut().loading.remove(&id);
                    if app
                        .live
                        .get(&id)
                        .is_some_and(|tab| tab.loading && tab.opened == opened)
                    {
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }
    let cells = app.ui.cells.clone();
    let selected = app
        .selection
        .as_ref()
        .filter(|(tab, _)| *tab == id)
        .and_then(|(_, s)| s.range());
    let hovered = app
        .ui
        .link
        .as_ref()
        .and_then(|hover| hover.cells(id, &frame));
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
            // Images are sized in device pixels, so programs hear the cell size in them.
            let scale = window.scale_factor();
            let cell_size = (
                (cell * scale).round() as u16,
                (metrics.line * scale).round() as u16,
            );
            if (known != (columns, rows) || known_cell != Some(cell_size)) && !resizing {
                let view = view.clone();
                window.on_next_frame(move |window, cx| {
                    view.update(cx, |app, cx| {
                        app.dispatch(Action::Resize(id, columns, rows, cell_size), window, cx)
                    });
                });
            }
            (cell, (columns, rows))
        },
        move |bounds, (cell, grid), window, cx| {
            let origin = bounds.origin + point(px(pad_x), px(pad_y));
            let cell_px = px(cell);
            let line = px(metrics.line);
            // Whole device pixels keep glyphs sharp while the grid glides.
            let scale = window.scale_factor();
            let glide = px((lag * metrics.line * scale).round() / scale);
            let at = |column: usize, row: isize| {
                origin + point(cell_px * column as f32, line * row as f32 - glide)
            };
            let lines: Vec<(isize, &blitz_core::Frame, usize)> = (0..frame.rows.len())
                .map(|row| (row as isize, &*frame, row))
                .chain(
                    beyond
                        .iter()
                        .map(|(row, from, index)| (*row, &**from, *index)),
                )
                .collect();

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

            // Rows on their way in or out stop at the edge of the grid.
            let mask = (lag != 0.).then(|| ContentMask {
                bounds: Bounds::new(
                    point(bounds.left(), origin.y),
                    size(bounds.size.width, line * f32::from(grid.1)),
                ),
            });
            let caret_bounds = window.with_content_mask(mask, |window| {
                for &(r, from, index) in &lines {
                    let runs = &from.rows[index];
                    let painted = |run: &&blitz_core::Run| {
                        // Unpainted cells show the window, which may be glass.
                        run.bg
                            .is_some_and(|bg| canvas_bg != Some((run.bg_source, bg)))
                    };
                    for run in runs.iter().filter(painted) {
                        window.paint_quad(fill(
                            Bounds::new(at(run.col, r), size(cell_px * run.width as f32, line)),
                            color(run.bg_source, run.bg, gpui::transparent_black()),
                        ));
                    }
                }

                for &(r, from, index) in &lines {
                    let start = from.highlights.partition_point(|h| h.0 < index);
                    let row = from.highlights[start..].iter().take_while(|h| h.0 == index);
                    for &(_, col, width, current) in row {
                        window.paint_quad(fill(
                            Bounds::new(at(col, r), size(cell_px * width as f32, line)),
                            palette.accent().opacity(if current { 0.58 } else { 0.24 }),
                        ));
                    }
                }
                // The selection sits under the text, in the rename field's selection color.
                let columns = (f32::from(bounds.size.width) - 2. * pad_x) / cell;
                let columns = columns.floor().max(1.) as usize;
                for &(r, ..) in &lines {
                    let row = frame.top().saturating_add_signed(r);
                    if let Some((first, last)) = selected.and_then(|s| row_span(s, row, columns)) {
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
                let mut segments_buf: Vec<(usize, usize)> = Vec::new();
                let mut styles: Vec<TextRun> = Vec::new();
                let mut paint =
                    |window: &mut Window, pos, text: &str, width: usize, face: Face, fg: Hsla| {
                        let size = px(metrics.font);
                        let ascii = text.is_ascii();
                        let uniform = if ascii {
                            text.len() == width
                        } else {
                            text.chars().count() == width
                        };
                        let shaped = if ascii || coverage.families.len() < 2 {
                            let run = text_run(
                                coverage.families[0].clone(),
                                text.len(),
                                face,
                                fg,
                                weight,
                                &features,
                            );
                            window.text_system().shape_line(
                                SharedString::from(text),
                                size,
                                std::slice::from_ref(&run),
                                uniform.then_some(cell_px),
                            )
                        } else {
                            segments(text, &mut coverage, window, size, &mut segments_buf);
                            styles.clear();
                            for &(len, index) in &segments_buf {
                                styles.push(text_run(
                                    coverage.families[index].clone(),
                                    len,
                                    face,
                                    fg,
                                    weight,
                                    &features,
                                ));
                            }
                            window.text_system().shape_line(
                                SharedString::from(text),
                                size,
                                &styles,
                                uniform.then_some(cell_px),
                            )
                        };
                        shaped
                            .paint(pos, line, TextAlign::Left, None, window, cx)
                            .ok();
                    };

                let paint_images = |window: &mut Window, above: bool| {
                    for (placement, image) in &cached_images {
                        if (placement.z_index >= 0) != above {
                            continue;
                        }
                        let across =
                            placement.width as f32 / f32::from(placement.cell_width.max(1));
                        let down =
                            placement.height as f32 / f32::from(placement.cell_height.max(1));
                        let full = Bounds::new(
                            at(placement.col, placement.row),
                            size(cell_px * across, line * down),
                        );
                        let mut paint = |shown: Bounds<Pixels>| {
                            let _ = window.paint_image(
                                shown,
                                full,
                                gpui::Corners::default(),
                                image.clone(),
                                0,
                                false,
                            );
                        };
                        if placement.clip.is_empty() {
                            paint(full);
                        }
                        for cells in &placement.clip {
                            paint(Bounds::new(
                                at(cells.col, cells.row),
                                size(cell_px * cells.width as f32, line * cells.height as f32),
                            ));
                        }
                    }
                };
                paint_images(window, false);

                for &(r, from, index) in &lines {
                    let row = &from.rows[index];
                    let logo = banner_row(&from.rows, index);
                    for run in row.iter() {
                        let face = Face::from_run(run);
                        let mut fg = logo
                            .and_then(|art| banner_color(art, row, run, palette))
                            .unwrap_or_else(|| color(run.fg_source, run.fg, palette.term_fg()));
                        if run.faint {
                            fg.a *= 0.6;
                        }
                        if run.blink && blink_dim {
                            fg.a *= 0.25;
                        }
                        let pos = at(run.col, r);
                        if !run.text.trim_end().is_empty() {
                            paint(window, pos, &run.text, run.width, face, fg);
                        }
                        let run_w = cell_px * run.width as f32;
                        let ul_color = face.underline_color.unwrap_or(fg);
                        match face.underline {
                            blitz_core::UnderlineStyle::Double => {
                                let y = pos.y + line - px(3.);
                                window.paint_quad(fill(
                                    Bounds::new(point(pos.x, y), size(run_w, px(1.))),
                                    ul_color,
                                ));
                            }
                            blitz_core::UnderlineStyle::Dotted => {
                                let y = pos.y + line - px(1.5);
                                let step = 3.0_f32;
                                let mut x = 0.0_f32;
                                let max_x = f32::from(run_w);
                                while x < max_x {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(pos.x + px(x), y),
                                            size(px(1.5_f32.min(max_x - x)), px(1.)),
                                        ),
                                        ul_color,
                                    ));
                                    x += step;
                                }
                            }
                            blitz_core::UnderlineStyle::Dashed => {
                                let y = pos.y + line - px(1.5);
                                let step = 6.0_f32;
                                let mut x = 0.0_f32;
                                let max_x = f32::from(run_w);
                                while x < max_x {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(pos.x + px(x), y),
                                            size(px(3.5_f32.min(max_x - x)), px(1.)),
                                        ),
                                        ul_color,
                                    ));
                                    x += step;
                                }
                            }
                            _ => {}
                        }
                        if face.overline {
                            window.paint_quad(fill(Bounds::new(pos, size(run_w, px(1.))), fg));
                        }
                    }
                }
                paint_images(window, true);

                if let Some((start, end)) = hovered {
                    for r in start.row..=end.row {
                        let col_start = if r == start.row { start.col } else { 0 };
                        let col_end = if r == end.row {
                            end.col
                        } else {
                            columns.saturating_sub(1)
                        };
                        if col_end >= col_start {
                            let width = cell_px * (col_end + 1 - col_start) as f32;
                            let top = at(col_start, r as isize) + point(px(0.), line - px(1.));
                            window.paint_quad(fill(
                                Bounds::new(top, size(width, px(1.))),
                                palette.fg(),
                            ));
                        }
                    }
                }

                let mut caret_bounds = Bounds::new(origin, size(px(1.), line));
                if !loading && let Some((column, row)) = frame.cursor {
                    caret_bounds = Bounds::new(at(column, row as isize), size(cell_px, line));
                    let mut block = caret_bounds;
                    let (x, y) = motion.shift;
                    block.origin += point(cell_px * x, line * y);
                    for &(start, end, cover) in &motion.fades {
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
                                Bounds::new(at(col, row as isize), size(cell_px, line)),
                                Hsla { a: cover, ..bg },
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
                    } else if focused && motion.shift != (0., 0.) {
                        // Keep the glyphs fixed to the grid while the block crosses them.
                        window.paint_quad(fill(
                            block,
                            Hsla {
                                a: 1. - 0.45 * x.abs().max(y.abs()).min(1.),
                                ..palette.cursor()
                            },
                        ));
                    } else if focused {
                        window.paint_quad(fill(block, palette.cursor()));
                        // Redraw the covered glyph in the background color.
                        let covered = frame.rows.get(row).and_then(|runs| {
                            runs.iter().find(|run| {
                                run.col <= column && column < run.col + run.width && run.uniform()
                            })
                        });
                        if let Some(run) = covered
                            && let Some(ch) = run.slice(&(column..column + 1)).chars().next()
                            && !ch.is_whitespace()
                        {
                            let glyph = ch.to_string();
                            paint(
                                window,
                                block.origin,
                                &glyph,
                                1,
                                Face {
                                    bold: run.bold,
                                    italic: run.italic,
                                    underline: blitz_core::UnderlineStyle::None,
                                    underline_color: None,
                                    strikethrough: false,
                                    overline: false,
                                },
                                palette.background(),
                            );
                        }
                    } else {
                        window.paint_quad(outline(
                            block,
                            palette.cursor(),
                            gpui::BorderStyle::Solid,
                        ));
                    }
                }
                cx.set_text_rendering_mode(previous);
                caret_bounds
            });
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
        .map(|d| match hovered {
            Some(_) => d.cursor_pointer(),
            None => d.cursor_text(),
        })
        .opacity(opacity)
        .font_family(families[0].clone())
        .capture_any_mouse_down(cx.listener(|app, _: &MouseDownEvent, _, _| {
            app.ui.pressed_link = None;
            // The menu closes itself before this press arrives.
            app.ui.menu_was_open = app.menu.is_some();
        }))
        .on_mouse_move(cx.listener(move |app, event: &MouseMoveEvent, _, cx| {
            // A dragged tab or file is not the program's pointer.
            if cx.has_active_drag() {
                return;
            }
            let idle = event.pressed_button.is_none() && app.menu.is_none();
            if mouse_tracking && !event.modifiers.shift && app.menu.is_none() {
                if let Some(cell) = grid_cell_at(app, id, event.position)
                    && pointer_moved(app, id, cell)
                {
                    let btn = event.pressed_button.and_then(map_mouse_button);
                    send_mouse(
                        app,
                        id,
                        blitz_core::MouseAction::Motion,
                        btn,
                        cell,
                        mouse_mods(event.modifiers),
                        btn.is_some(),
                    );
                }
                if !idle {
                    return;
                }
            }
            if !idle {
                app.ui.coverage.borrow_mut().pointers.remove(&id);
                links::hover(app, id, None, cx);
                return;
            }
            let Some(cell) = grid_cell_at(app, id, event.position) else {
                app.ui.coverage.borrow_mut().pointers.remove(&id);
                links::hover(app, id, None, cx);
                return;
            };
            let covered = app.live.get(&id).is_some_and(|tab| {
                app.ui
                    .link
                    .as_ref()
                    .is_some_and(|hover| hover.covers(id, &tab.frame, cell))
            });
            if covered {
                return;
            }
            if app.ui.link.as_ref().is_none_or(|hover| hover.within(id))
                && !pointer_moved(app, id, cell)
            {
                return;
            }
            let link = link_at(app, id, event.position);
            links::hover(app, id, link, cx);
        }))
        .on_drop(cx.listener(move |app, paths: &ExternalPaths, window, cx| {
            app.drop_paths(id, paths.paths(), window, cx);
        }))
        .on_hover(cx.listener(move |app, inside: &bool, _, cx| {
            if !*inside {
                app.ui.coverage.borrow_mut().pointers.remove(&id);
                // The pane being entered may have marked its own link already.
                if app.ui.link.as_ref().is_some_and(|link| link.within(id)) {
                    links::hover(app, id, None, cx);
                }
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                let Some(cell) = cell_at(app, id, event.position) else {
                    // Not painted yet: focus the pane at least.
                    app.dispatch(Action::Select(id), window, cx);
                    return;
                };
                if mouse_tracking && !event.modifiers.shift {
                    app.dispatch(Action::Select(id), window, cx);
                    let btn = blitz_core::MouseButton::Left;
                    app.ui.mouse_tracked = Some((id, btn, cell));
                    send_mouse(
                        app,
                        id,
                        blitz_core::MouseAction::Press,
                        Some(btn),
                        cell,
                        mouse_mods(event.modifiers),
                        true,
                    );
                    return;
                }
                let unit = Unit::from_clicks(event.click_count);
                let extend = event.modifiers.shift && unit == Unit::Cell;
                app.ui.selecting = true;
                // It opens on release, so dragging from a link still selects its text.
                if event.click_count == 1
                    && !event.modifiers.shift
                    && !event.first_mouse
                    && !app.ui.menu_was_open
                {
                    app.ui.pressed_link = link_at(app, id, event.position).map(|link| link.target);
                }
                app.dispatch(Action::SelectText(id, cell, unit, extend), window, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                if mouse_tracking
                    && !event.modifiers.shift
                    && let Some(cell) = cell_at(app, id, event.position)
                {
                    app.dispatch(Action::Select(id), window, cx);
                    let btn = blitz_core::MouseButton::Middle;
                    app.ui.mouse_tracked = Some((id, btn, cell));
                    send_mouse(
                        app,
                        id,
                        blitz_core::MouseAction::Press,
                        Some(btn),
                        cell,
                        mouse_mods(event.modifiers),
                        true,
                    );
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                if mouse_tracking
                    && !event.modifiers.shift
                    && let Some(cell) = cell_at(app, id, event.position)
                {
                    app.dispatch(Action::Select(id), window, cx);
                    let btn = blitz_core::MouseButton::Right;
                    app.ui.mouse_tracked = Some((id, btn, cell));
                    send_mouse(
                        app,
                        id,
                        blitz_core::MouseAction::Press,
                        Some(btn),
                        cell,
                        mouse_mods(event.modifiers),
                        true,
                    );
                    return;
                }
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
                let at =
                    cell_at(app, id, event.position).map(|cell| (cell.col as u16, cell.row as u16));
                app.dispatch(Action::Scroll(id, lines, at), window, cx);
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
