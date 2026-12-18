//! Split panes: the shown split's terminals, the dividers between them, the maximized pane's
//! restore button and where a dragged tab would land.
//!
//! Element's pane tree, reworked where Element stopped short: dividers are hairlines in a gap
//! wide enough to grab, panes keep a minimum size instead of a fixed 10–90% range, and a
//! double-click shares a split equally. Focus shows by dimming the other panes, as in WezTerm
//! and Windows Terminal's unfocused appearance, rather than a border. Closest Affect UI
//! pattern: Resizable, a grab strip over a hairline; here the strip is the gap itself. A tab
//! dragged over the terminal shows the split that was in view and lands on the nearest side of
//! the pane under the pointer, or along the whole edge near the terminal's border. See
//! `docs/design-system.md`.

use std::{cell::Cell, rc::Rc, time::Instant};

use blitz_core::{
    TabId,
    panes::{Dir, Node, Path, Rect, Side},
};
use gpui::{
    AnyElement, Bounds, Context, CursorStyle, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, SharedString,
    StatefulInteractiveElement, Styled, Window, canvas, div, prelude::FluentBuilder, px, relative,
};

use super::{icons, terminal, theme};
use crate::{Action, Blitz, Dock};

/// Space between panes, wide enough to grab. Its hairline runs down the middle.
pub const GAP: f32 = 9.;
/// The least a pane shrinks to when a divider moves: about 16 columns by 3 rows of 12 px type,
/// with the terminal's padding.
pub const MIN_PANE: (f32, f32) = (160., 72.);
/// Near the terminal's border, a dragged tab lands along the whole edge instead of one pane's.
const EDGE: f32 = 28.;

/// Pointer state for panes. Layout itself belongs to the application.
#[derive(Default)]
pub struct PaneState {
    /// The panes' area from the last paint.
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The split a dragged tab is looking at.
    pub peek: Option<TabId>,
    /// Where a dragged tab would land.
    preview: Option<Preview>,
    /// The divider being dragged.
    divider: Option<(Path, Dir)>,
}

struct Preview {
    dock: Dock,
    target: Rect,
    reveal: theme::Tween,
}

impl PaneState {
    fn preview_drop(&mut self, landing: Option<(Dock, Rect)>, now: Instant, reduced: bool) {
        self.preview = landing.map(|(dock, target)| {
            let reveal = match &self.preview {
                Some(previous) if previous.dock == dock => previous.reveal,
                _ => theme::Tween::at(1.).from(0., theme::BASE, theme::EASE_OUT, now, reduced),
            };
            Preview {
                dock,
                target,
                reveal,
            }
        });
    }
}

fn cursor(dir: Dir) -> CursorStyle {
    match dir {
        Dir::Row => CursorStyle::ResizeColumn,
        Dir::Column => CursorStyle::ResizeRow,
    }
}

/// The cursor a divider drag holds, if one is under way.
pub fn resize_cursor(state: &PaneState) -> Option<CursorStyle> {
    state.divider.as_ref().map(|(_, dir)| cursor(*dir))
}

fn rect(bounds: Bounds<Pixels>) -> Rect {
    Rect::new(
        f32::from(bounds.origin.x),
        f32::from(bounds.origin.y),
        f32::from(bounds.size.width),
        f32::from(bounds.size.height),
    )
}

/// The panes' area in window coordinates. Before the first paint, a guess the size of the
/// default window keeps keyboard commands working.
pub fn area(app: &Blitz) -> Rect {
    app.ui
        .panes
        .area
        .get()
        .map_or(Rect::new(0., 36., 1040., 644.), rect)
}

pub fn view(app: &mut Blitz, window: &mut Window, cx: &mut Context<Blitz>) -> AnyElement {
    let area = app.ui.panes.area.clone();
    let root = div()
        .id("panes")
        .relative()
        .flex()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .when(!app.config.settings.ui.vertical_tabs, |d| {
            d.overflow_hidden()
        })
        .child(
            canvas(move |bounds, _, _| area.set(Some(bounds)), |_, _, _, _| {})
                .absolute()
                .size_full(),
        );
    let Some(shown) = app.shown() else {
        return root.into_any_element();
    };
    let visible = app.visible();
    app.ui.restored_panes.retain(|id, _| visible.contains(id));
    app.ui.canvases.retain(|id, _| visible.contains(id));
    app.ui.glides.retain(|id, _| visible.contains(id));
    app.ui
        .cells
        .borrow_mut()
        .retain(|id, _| visible.contains(id));
    let zoom = app.panes.zoomed(shown);
    let tree = match zoom {
        Some(zoom) => Node::Leaf(zoom),
        None => app.panes.tree(shown).cloned().unwrap_or(Node::Leaf(shown)),
    };
    let split = matches!(tree, Node::Split { .. });
    let content = node(app, &tree, &mut Path::new(), (shown, split), window, cx);
    let hidden = zoom.map(|_| app.panes.members(shown).len() - 1);
    root.child(content)
        .children(hidden.map(|n| restore(app, n, cx)))
        .children(preview(app, window))
        .into_any_element()
}

fn node(
    app: &mut Blitz,
    node: &Node,
    path: &mut Path,
    (focus, split): (TabId, bool),
    window: &mut Window,
    cx: &mut Context<Blitz>,
) -> AnyElement {
    let (dir, ratio, first, second) = match node {
        Node::Leaf(id) => {
            let focused = *id == focus;
            return terminal::pane(app, *id, (focused, split && !focused), window, cx);
        }
        Node::Split {
            dir,
            ratio,
            first,
            second,
        } => (dir, ratio, first, second),
    };
    path.push(false);
    let a = self::node(app, first, path, (focus, split), window, cx);
    path.pop();
    path.push(true);
    let b = self::node(app, second, path, (focus, split), window, cx);
    path.pop();
    // Both sides start at their share and give up the gap in proportion, so the split matches
    // the layout's ratio of the space without the gap.
    let side = |child: AnyElement, share: f32, lower: bool| {
        div()
            .flex()
            .flex_basis(relative(share))
            .flex_shrink(1.)
            .min_w_0()
            .min_h_0()
            .when(lower || !app.config.settings.ui.vertical_tabs, |d| {
                d.overflow_hidden()
            })
            .child(child)
    };
    div()
        .flex()
        .when(*dir == Dir::Column, |d| d.flex_col())
        .flex_1()
        .min_w_0()
        .min_h_0()
        .child(side(a, *ratio, false))
        .child(divider(app, path.clone(), *dir, cx))
        .child(side(b, 1. - *ratio, *dir == Dir::Column))
        .into_any_element()
}

/// A number for each split, from its path, for element ids.
fn key(path: &[bool]) -> usize {
    path.iter().fold(1, |n, &step| n * 2 + usize::from(step))
}

/// The gap between two sides of a split: a hairline that turns the accent while hovered or
/// held. Dragging moves it; a double-click shares the split equally.
fn divider(app: &Blitz, path: Path, dir: Dir, cx: &mut Context<Blitz>) -> AnyElement {
    let palette = app.palette();
    let held = app
        .ui
        .panes
        .divider
        .as_ref()
        .is_some_and(|(held, _)| *held == path);
    let group = SharedString::from(format!("divider-{}", key(&path)));
    let accent = palette.accent();
    let mid = px(((GAP - 1.) / 2.).floor());
    let line = div()
        .absolute()
        .bg(if held { accent } else { palette.divider() })
        .group_hover(group.clone(), move |s| s.bg(accent));
    // Only the hairline crosses the title bar. Lower subtrees clip at their horizontal split.
    let ui = &app.config.settings.ui;
    let extension = if ui.vertical_tabs && !ui.compact {
        ui.tab_height + 10.
    } else {
        0.
    };
    let (bar, line) = match dir {
        Dir::Row => (
            div().w(px(GAP)).h_full(),
            line.top(px(-extension)).bottom_0().left(mid).w(px(1.)),
        ),
        Dir::Column => (
            div().h(px(GAP)).w_full(),
            line.left_0().right_0().top(mid).h(px(1.)),
        ),
    };
    bar.id(("divider", key(&path)))
        .relative()
        .flex_none()
        .group(group)
        .cursor(cursor(dir))
        .child(line)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if event.click_count >= 2 {
                    app.ui.panes.divider = None;
                    app.dispatch(Action::Balance(path.clone()), window, cx);
                } else {
                    app.ui.panes.divider = Some((path.clone(), dir));
                    cx.notify();
                }
            }),
        )
        .into_any_element()
}

/// Over a maximized pane: how many panes it hides, and a button bringing them back.
fn restore(app: &Blitz, hidden: usize, cx: &mut Context<Blitz>) -> AnyElement {
    let palette = app.palette();
    let label = if hidden == 1 {
        app.tr(crate::i18n::Text::HiddenPane).to_string()
    } else {
        let count = hidden.to_string();
        app.format(crate::i18n::Text::HiddenPanes, &[("count", &count)])
    };
    div()
        .id("restore-panes")
        .absolute()
        .top(px(5.))
        .right(px(8.))
        .h(px(26.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(palette.radius))
        // It floats over the terminal, whose text cursor would otherwise show through.
        .cursor_pointer()
        .bg(palette.background())
        .text_size(px(11.))
        .text_color(palette.muted())
        .group("restore-panes")
        .hover(move |s| s.bg(palette.active_bg()).text_color(palette.fg()))
        .child(icons::hoverable(
            icons::UNZOOM,
            icons::SIZE,
            "restore-panes",
            palette.muted(),
            palette.fg(),
        ))
        .child(SharedString::from(label))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
        )
        .on_click(cx.listener(|app, _, window, cx| app.dispatch(Action::Zoom, window, cx)))
        .into_any_element()
}

/// The space a dragged tab would take: half a pane, or half the terminal along an edge.
fn preview(app: &Blitz, window: &mut Window) -> Option<AnyElement> {
    let Preview { target, reveal, .. } = *app.ui.panes.preview.as_ref()?;
    let area = rect(app.ui.panes.area.get()?);
    let now = Instant::now();
    if reveal.running(now) {
        window.request_animation_frame();
    }
    let progress = reveal.value(now);
    let inset = (1. - progress) * 8_f32.min(target.w.min(target.h) / 2.);
    let blue = theme::drop_blue();
    Some(
        div()
            .absolute()
            .left(px(target.x - area.x + inset))
            .top(px(target.y - area.y + inset))
            .w(px(target.w - 2. * inset))
            .h(px(target.h - 2. * inset))
            .bg(Hsla {
                a: 0.22 * progress,
                ..blue
            })
            .border_1()
            .border_color(Hsla {
                a: 0.85 * progress,
                ..blue
            })
            .into_any_element(),
    )
}

/// The edge of `area` within [`EDGE`] of a point, if any.
fn near_edge(area: Rect, x: f32, y: f32) -> Option<Side> {
    [
        (x - area.x, Side::Left),
        (area.x + area.w - x, Side::Right),
        (y - area.y, Side::Up),
        (area.y + area.h - y, Side::Down),
    ]
    .into_iter()
    .filter(|(distance, _)| *distance < EDGE)
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .map(|(_, side)| side)
}

/// Where a tab dropped at `at` would land, among the visible panes other than itself.
fn landing(visible: &[(TabId, Rect)], dragged: TabId, area: Rect, at: (f32, f32)) -> Option<Dock> {
    let targets: Vec<&(TabId, Rect)> = visible.iter().filter(|(id, _)| *id != dragged).collect();
    let first = targets.first()?;
    if visible.len() > 1
        && let Some(side) = near_edge(area, at.0, at.1)
    {
        return Some(Dock::Edge(first.0, side));
    }
    targets
        .iter()
        .find(|(_, r)| r.contains(at.0, at.1))
        .map(|(id, r)| Dock::Pane(*id, r.nearest_side(at.0, at.1)))
}

/// A dragged tab moved. Over the terminal, it looks at the split that was in view before the
/// press, `previous`, and picks where it would land. Returns whether it is over the terminal.
pub fn drag_over(
    app: &mut Blitz,
    dragged: TabId,
    previous: Option<TabId>,
    position: Point<Pixels>,
) -> bool {
    if dragged == crate::SETTINGS || previous == Some(crate::SETTINGS) {
        return false;
    }
    let Some(bounds) = app.ui.panes.area.get() else {
        return false;
    };
    let over = bounds.contains(&position);
    app.ui.panes.peek = if over { previous } else { None };
    if !over {
        app.ui.panes.preview = None;
        return false;
    }
    // The peek can change before its terminals have painted their first frame.
    let area = rect(bounds);
    let visible = app
        .shown()
        .map(|id| app.panes.rects(id, area, GAP))
        .unwrap_or_default();
    let at = (f32::from(position.x), f32::from(position.y));
    let drop = landing(&visible, dragged, area, at).and_then(|dock| {
        let target = match dock {
            Dock::Pane(id, side) => visible.iter().find(|(pane, _)| *pane == id)?.1.half(side),
            Dock::Edge(_, side) => area.half(side),
        };
        Some((dock, target))
    });
    app.ui
        .panes
        .preview_drop(drop, Instant::now(), app.ui.reduced.unwrap_or(false));
    true
}

/// Ends a tab drag over the terminal: where it lands, if anywhere.
pub fn take_dock(app: &mut Blitz) -> Option<Dock> {
    app.ui.panes.peek = None;
    app.ui.panes.preview.take().map(|p| p.dock)
}

/// Clears the pane drag preview, including the split it was looking at.
pub fn clear_drop(app: &mut Blitz) -> bool {
    let peek = app.ui.panes.peek.take().is_some();
    let dock = app.ui.panes.preview.take().is_some();
    peek || dock
}

/// Moves the held divider with the pointer.
pub fn pointer_move(
    app: &mut Blitz,
    event: &MouseMoveEvent,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) {
    let Some((path, dir)) = app.ui.panes.divider.clone() else {
        return;
    };
    if event.pressed_button != Some(MouseButton::Left) {
        pointer_up(app, cx);
        return;
    }
    let at = match dir {
        Dir::Row => event.position.x,
        Dir::Column => event.position.y,
    };
    app.dispatch(Action::Divider(path, f32::from(at)), window, cx);
}

/// Lets go of a divider; the panes' shells take their new size.
pub fn pointer_up(app: &mut Blitz, cx: &mut Context<Blitz>) {
    if app.ui.panes.divider.take().is_some() {
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: TabId = TabId(1);
    const B: TabId = TabId(2);
    const AREA: Rect = Rect {
        x: 0.,
        y: 0.,
        w: 1000.,
        h: 600.,
    };

    #[test]
    fn preview_keeps_animating_across_moves_and_respects_reduced_motion() {
        let mut state = PaneState::default();
        let start = Instant::now();
        let later = start + std::time::Duration::from_millis(theme::BASE / 2);
        let left = Some((Dock::Pane(A, Side::Left), AREA.half(Side::Left)));
        let right = Some((Dock::Pane(A, Side::Right), AREA.half(Side::Right)));
        state.preview_drop(left, start, false);
        state.preview_drop(left, later, false);
        let progress = state
            .preview
            .as_ref()
            .expect("visible drop target")
            .reveal
            .value(later);
        assert!(progress > 0. && progress < 1.);
        state.preview_drop(right, later, false);
        assert_eq!(
            state
                .preview
                .as_ref()
                .expect("visible drop target")
                .reveal
                .value(later),
            0.
        );
        state.preview_drop(None, later, false);
        assert!(state.preview.is_none());
        state.preview_drop(left, later, true);
        assert_eq!(
            state
                .preview
                .as_ref()
                .expect("visible drop target")
                .reveal
                .value(later),
            1.
        );
    }

    #[test]
    fn a_dragged_tab_lands_beside_the_pane_under_it() {
        let alone = [(A, AREA)];
        assert_eq!(
            landing(&alone, B, AREA, (900., 300.)),
            Some(Dock::Pane(A, Side::Right))
        );
        // Near the border of a single pane there is no separate edge: it is the same split.
        assert_eq!(
            landing(&alone, B, AREA, (5., 300.)),
            Some(Dock::Pane(A, Side::Left))
        );
        // A tab cannot land on itself.
        assert_eq!(landing(&alone, A, AREA, (900., 300.)), None);
    }

    #[test]
    fn near_the_border_of_a_split_a_tab_takes_the_whole_edge() {
        let split = [
            (A, Rect::new(0., 0., 495., 600.)),
            (B, Rect::new(504., 0., 496., 600.)),
        ];
        let c = TabId(3);
        assert_eq!(
            landing(&split, c, AREA, (500., 590.)),
            Some(Dock::Edge(A, Side::Down))
        );
        assert_eq!(
            landing(&split, c, AREA, (300., 100.)),
            Some(Dock::Pane(A, Side::Up))
        );
        // Moving a pane of the split itself: the other pane is the target.
        assert_eq!(
            landing(&split, A, AREA, (700., 300.)),
            Some(Dock::Pane(B, Side::Left))
        );
    }
}
