//! Dragging a tab: along the strip, onto the terminal, or into another window.

use super::{
    BUTTON, FADE, PIN_PAD, PINNED_WIDTH, RibbonState, TAB_END_PAD, TAB_LINE_HEIGHT, TAB_PAD,
    TabMetrics,
    layout::{Axis, Layout},
};
use crate::{
    Action, Blitz,
    ui::{
        icons::{self, icon},
        theme::{self, Tween},
    },
};
use blitz_core::TabId;
use gpui::{
    AnyWindowHandle, Bounds, Context, Hsla, MouseButton, MouseMoveEvent, MouseUpEvent,
    ParentElement, Pixels, SharedString, Styled, Window, div, point, prelude::FluentBuilder, px,
    size,
};
use std::borrow::Cow;

/// Only the trigger travels with the pointer. No terminal pixels or session state.
#[derive(Clone)]
#[cfg_attr(test, derive(Default))]
pub(in crate::ui) struct DragTab {
    pub(super) title: SharedString,
    pub(super) leading: Option<Cow<'static, [u8]>>,
    pub(super) collapsed: bool,
    pub(super) elevated: bool,
    pub(super) fg: Hsla,
    pub(super) bg: Hsla,
    pub(super) radius: f32,
    pub(super) font_size: f32,
    pub(super) border: Hsla,
    pub width: Pixels,
    pub height: f32,
    pub offset: gpui::Point<Pixels>,
}

impl DragTab {
    pub(in crate::ui) fn bounds(&self, pointer: gpui::Point<Pixels>) -> Bounds<Pixels> {
        Bounds::new(pointer - self.offset, size(self.width, px(self.height)))
    }

    pub(in crate::ui) fn element(&self) -> gpui::Div {
        let fg = self.fg;
        div()
            .w(self.width)
            .h(px(self.height))
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(if self.leading.as_deref() == Some(icons::PIN) {
                PIN_PAD
            } else {
                TAB_PAD
            }))
            .pr(px(TAB_END_PAD))
            .rounded(px(self.radius))
            .overflow_hidden()
            .bg(self.bg)
            .border_1()
            .border_color(self.border)
            .font_family(theme::UI_FONT)
            .text_size(px(self.font_size))
            .line_height(px(TAB_LINE_HEIGHT))
            .text_color(fg)
            .children(
                self.leading
                    .clone()
                    .map(|path| icons::icon_cow(path, icons::SIZE, fg)),
            )
            .when(self.collapsed, |d| {
                d.child(icon(icons::COPY, icons::SIZE, fg))
            })
            .when(self.elevated, |d| {
                d.child(icon(icons::SHIELD, icons::SIZE, fg))
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .size(px(BUTTON))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(icons::CLOSE, icons::SIZE, fg)),
            )
            .opacity(0.8)
    }
}

pub(in crate::ui) fn floating(state: &RibbonState) -> Option<gpui::Div> {
    let (tab, position) = state.floating.as_ref()?;
    let origin = tab.bounds(*position).origin;
    Some(tab.element().absolute().left(origin.x).top(origin.y))
}

/// A tab dragged from another window, in strip content coordinates like a [`Press`]. Its
/// ID belongs to the source window, so no tab here carries it.
#[derive(Clone, Copy)]
pub(super) struct Incoming {
    pub(super) id: TabId,
    pub(super) center: f32,
    pub(super) pinned: bool,
    pub(super) len: f32,
}

/// A press on a tab, which becomes a drag once it moves. Positions run along the axis.
pub(super) struct Press {
    pub(super) visual: DragTab,
    #[cfg(windows)]
    pub(super) popup: Option<async_channel::Sender<()>>,
    pub(super) id: TabId,
    pub(super) index: usize,
    /// The initial pointer position, in both directions, so a drag can start vertically.
    pub(super) start: (f32, f32),
    pub(super) pointer: f32,
    pub(super) scroll: f32,
    pub(super) slot: f32,
    pub(super) len: f32,
    pub(super) moved: bool,
    pub(super) drag: f32,
    /// The tab focused before the press, whose split a drag over the terminal shows.
    pub(super) previous: Option<TabId>,
}

impl Press {
    pub(super) fn is_drag_at(&self, position: gpui::Point<Pixels>) -> bool {
        let dx = f32::from(position.x) - self.start.0;
        let dy = f32::from(position.y) - self.start.1;
        self.moved || dx.hypot(dy) > DRAG_SLOP
    }
}

pub(super) const DRAG_SLOP: f32 = 5.;

/// Shows the gap a tab dragged in from another window would take in this strip.
pub(in crate::ui) fn preview_incoming(
    app: &mut Blitz,
    id: TabId,
    pinned: bool,
    position: gpui::Point<Pixels>,
) {
    let fallback_width = TabMetrics::from_app(app).width;
    let state = &mut app.ui.tabs;
    let layout = &state.layout;
    let scroll = state.scroll.map(|s| s.target()).unwrap_or_default();
    let at = layout.axis.of(position);
    let center = at - layout.origin + scroll;
    let len = match layout.axis {
        Axis::Down => layout.tab_height,
        Axis::Across => state
            .incoming
            .filter(|tab| tab.id == id)
            .map_or(if pinned { PINNED_WIDTH } else { fallback_width }, |tab| {
                tab.len
            }),
    };
    state.incoming = Some(Incoming {
        id,
        center,
        pinned,
        len,
    });
}

/// Clears the incoming tab gap. Returns whether one was shown.
pub(in crate::ui) fn clear_incoming(app: &mut Blitz) -> bool {
    let floating = app.ui.tabs.floating.take().is_some();
    app.ui.tabs.incoming.take().is_some() || floating
}

/// Settle the lifted trigger into its gap without replaying the new-tab animation.
pub(in crate::ui) fn take_incoming(app: &mut Blitz) -> Option<usize> {
    let state = &mut app.ui.tabs;
    let incoming = state.incoming.take()?;
    state.floating = None;
    state.len.insert(incoming.id, Tween::at(incoming.len));
    state
        .pos
        .insert(incoming.id, Tween::at(incoming.center - incoming.len / 2.));
    Some(insertion_index(&state.layout, incoming, app.strip.order()))
}

pub(super) fn insertion_index(layout: &Layout, incoming: Incoming, order: &[TabId]) -> usize {
    let target = layout
        .arrange_drag(
            incoming.id,
            incoming.center - incoming.len / 2.,
            incoming.len,
        )
        .0;
    if let Some(&neighbor) = layout.ids.get(target) {
        order
            .iter()
            .position(|&tab| tab == neighbor)
            .unwrap_or(order.len())
    } else if let Some(&last) = layout.ids.last() {
        order
            .iter()
            .position(|&tab| tab == last)
            .map_or(order.len(), |index| index + 1)
    } else {
        0
    }
}

/// The frontmost Blitz window other than `source` containing a screen point, and its bounds.
fn window_at(
    cx: &mut Context<Blitz>,
    source: AnyWindowHandle,
    screen: gpui::Point<Pixels>,
) -> Option<(AnyWindowHandle, Bounds<Pixels>)> {
    let handles = {
        let app: &mut gpui::App = std::borrow::BorrowMut::borrow_mut(cx);
        match app.window_stack() {
            Some(handles) => handles,
            None => {
                let mut handles = app.windows();
                handles.reverse();
                handles
            }
        }
    };
    for handle in handles {
        if handle == source {
            continue;
        }
        let Some(typed) = handle.downcast::<Blitz>() else {
            continue;
        };
        let Ok(bounds) = typed.update(cx, |_, window, _| window.bounds()) else {
            continue;
        };
        if bounds.contains(&screen) {
            return Some((handle, bounds));
        }
    }
    None
}

/// Whether a tab press is active in this window.
pub(in crate::ui) fn pressing(app: &Blitz) -> bool {
    app.ui.tabs.press.is_some()
}

/// Cancels a drag interrupted by focus loss, clearing every window's preview.
pub(in crate::ui) fn cancel_drag(app: &mut Blitz, cx: &mut Context<Blitz>) {
    app.ui.tabs.selecting = false;
    if let Some(handle) = app.ui.tabs.external.take() {
        clear_target(cx, handle);
    }
    app.ui.tabs.press = None;
    app.ui.tabs.incoming = None;
    app.ui.tabs.floating = None;
    crate::ui::panes::clear_drop(app);
    cx.notify();
}

/// Clears another window's drag previews.
fn clear_target(cx: &mut Context<Blitz>, handle: AnyWindowHandle) {
    let Some(typed) = handle.downcast::<Blitz>() else {
        return;
    };
    let _ = typed.update(cx, |target, _, cx| {
        let dock = crate::ui::panes::clear_drop(target);
        let incoming = clear_incoming(target);
        if dock || incoming {
            cx.notify();
        }
    });
}

/// Pointer motion anywhere in the window: drag reordering, cross-window drags and rename
/// selection.
pub(in crate::ui) fn pointer_move(
    app: &mut Blitz,
    event: &MouseMoveEvent,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) {
    let x = f32::from(event.position.x);
    let pressed = event.pressed_button == Some(MouseButton::Left);
    if app.ui.tabs.selecting {
        if pressed {
            let index = app.ui.tabs.field.borrow().as_ref().map(|f| f.index_for(x));
            if let (Some(index), Some(rename)) = (index, app.editor())
                && rename.cursor != index
            {
                app.dispatch(Action::Caret(index, true), window, cx);
            }
        } else {
            app.ui.tabs.selecting = false;
        }
    }
    let Some(press) = app.ui.tabs.press.as_ref() else {
        return;
    };
    if !pressed {
        finish(app, window, cx, event.position);
        return;
    }
    let layout = &app.ui.tabs.layout;
    let at = layout.axis.of(event.position);
    let delta = at - press.pointer;
    if !press.moved && press.is_drag_at(event.position) {
        if let Some(press) = app.ui.tabs.press.as_mut() {
            press.moved = true;
        }
        app.ui.tabs.hovered = None;
    }
    let Some(press) = app.ui.tabs.press.as_mut().filter(|press| press.moved) else {
        return;
    };
    let (id, previous) = (press.id, press.previous);
    let source_handle = window.window_handle();
    let source_bounds = window.bounds();
    let screen = point(
        source_bounds.origin.x + event.position.x,
        source_bounds.origin.y + event.position.y,
    );
    let inside_source = source_bounds.contains(&screen);
    let visual = press.visual.clone();
    app.ui.tabs.floating = Some((visual.clone(), event.position));
    #[cfg(windows)]
    if visual.bounds(screen).is_contained_within(&source_bounds) {
        press.popup = None;
    } else {
        app.ui.tabs.floating = None;
        let popup = press
            .popup
            .get_or_insert_with(|| crate::ui::tab_popup::open(visual, screen, cx));
        let _ = popup.try_send(());
    }
    let external = app.ui.tabs.external;
    if !inside_source && app.transferable(id) {
        match window_at(cx, source_handle, screen) {
            Some((handle, bounds)) => {
                if external != Some(handle) {
                    if let Some(prev) = external {
                        clear_target(cx, prev);
                    }
                    app.ui.tabs.external = Some(handle);
                }
                let local = point(screen.x - bounds.origin.x, screen.y - bounds.origin.y);
                crate::ui::panes::clear_drop(app);
                let pinned = app.live.get(&id).is_some_and(|tab| tab.pinned);
                if let Some(typed) = handle.downcast::<Blitz>() {
                    let _ = typed.update(cx, |target, _, target_cx| {
                        target.drag_over_from_other(id, pinned, local, target_cx);
                        #[cfg(not(windows))]
                        {
                            target.ui.tabs.floating = Some((visual, local));
                        }
                    });
                }
                if let Some(press) = app.ui.tabs.press.as_mut() {
                    press.drag = press.slot;
                }
                cx.notify();
                return;
            }
            None => {
                if let Some(prev) = external {
                    clear_target(cx, prev);
                }
                app.ui.tabs.external = None;
            }
        }
    } else if let Some(prev) = external {
        clear_target(cx, prev);
        app.ui.tabs.external = None;
    }
    // Over the terminal, the tab docks instead of reordering, so it waits in its slot.
    if crate::ui::panes::drag_over(app, id, previous, event.position) {
        if let Some(press) = app.ui.tabs.press.as_mut() {
            press.drag = press.slot;
        }
        cx.notify();
        return;
    }
    let state = &mut app.ui.tabs;
    let Some(press) = state.press.as_mut() else {
        return;
    };
    let layout = &state.layout;
    // Scroll the strip when the pointer presses against an overflowing edge.
    let max = layout.max_scroll();
    let mut scroll = state.scroll.map(|s| s.target()).unwrap_or_default();
    if inside_source && max > 0. {
        if at < layout.origin + FADE {
            scroll = (scroll - 6.).max(0.);
        } else if at > layout.origin + layout.view - FADE {
            scroll = (scroll + 6.).min(max);
        }
        state.scroll = Some(Tween::at(scroll));
    }
    let limit = (layout.content - layout.gap - press.len).max(layout.lead);
    press.drag = (press.slot + delta + scroll - press.scroll).clamp(layout.lead, limit);
    cx.notify();
}

pub(in crate::ui) fn pointer_up(
    app: &mut Blitz,
    event: &MouseUpEvent,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) {
    app.ui.tabs.selecting = false;
    finish(app, window, cx, event.position);
}

/// Lets go of a dragged tab: it lands in this window, moves to another window, tears out
/// into a new one, or settles into its slot.
fn finish(
    app: &mut Blitz,
    window: &mut Window,
    cx: &mut Context<Blitz>,
    position: gpui::Point<Pixels>,
) {
    let Some(press) = app.ui.tabs.press.take() else {
        if let Some(handle) = app.ui.tabs.external.take() {
            clear_target(cx, handle);
        }
        return;
    };
    let external = app.ui.tabs.external.take();
    app.ui.tabs.floating = None;
    // The release can be the first event beyond the drag threshold.
    if !press.is_drag_at(position) {
        if let Some(handle) = external {
            clear_target(cx, handle);
        }
        return;
    }
    let bounds = window.bounds();
    let screen = point(bounds.origin.x + position.x, bounds.origin.y + position.y);
    if bounds.contains(&screen) {
        if let Some(handle) = external {
            clear_target(cx, handle);
        }
        let dock = crate::ui::panes::take_dock(app);
        let state = &mut app.ui.tabs;
        if let Some(dock) = dock {
            state.pos.insert(press.id, Tween::at(press.slot));
            app.dispatch(Action::Dock(press.id, dock), window, cx);
            return;
        }
        let (target, _) = state.layout.arrange(Some(&press));
        state.pos.insert(press.id, Tween::at(press.drag));
        cx.notify();
        if target != press.index {
            // A filtered slot names a neighbor in the full strip, not a model index.
            if let Some(neighbor) = state.layout.ids.get(target)
                && let Some(index) = app.strip.order().iter().position(|tab| tab == neighbor)
            {
                app.dispatch(Action::Move(press.id, index), window, cx);
            }
        }
        return;
    }
    // Outside this window: reattach to another window, or tear out into a new one.
    crate::ui::panes::clear_drop(app);
    if let Some((handle, target_bounds)) = window_at(cx, window.window_handle(), screen) {
        if let Some(prev) = external.filter(|handle_| *handle_ != handle) {
            clear_target(cx, prev);
        }
        let local = point(
            screen.x - target_bounds.origin.x,
            screen.y - target_bounds.origin.y,
        );
        if app.transferable(press.id)
            && let Some(seed) = app.tab_transfer(press.id)
            && let Some(typed) = handle.downcast::<Blitz>()
        {
            let imported = typed.update(cx, |target, target_window, target_cx| {
                target.import_tab(seed, local, target_window, target_cx)
            });
            if matches!(imported, Ok(true)) {
                app.ui.tabs.pos.remove(&press.id);
                app.take_tab(press.id);
                app.persist();
                cx.notify();
                if app.strip.order().is_empty() {
                    window.remove_window();
                }
                return;
            }
        }
        clear_target(cx, handle);
        snap_back(app, &press, cx);
        return;
    }
    if let Some(handle) = external {
        clear_target(cx, handle);
    }
    if app.tearable(press.id) && app.tear_off(press.id, position, window, cx) {
        // The tab stays here until the new window has attached to its session.
        app.ui.tabs.pos.insert(press.id, Tween::at(press.slot));
        cx.notify();
        return;
    }
    snap_back(app, &press, cx);
}

/// Returns a tab that did not leave this window to its slot.
fn snap_back(app: &mut Blitz, press: &Press, cx: &mut Context<Blitz>) {
    crate::ui::panes::take_dock(app);
    app.ui.tabs.pos.insert(press.id, Tween::at(press.slot));
    cx.notify();
}

/// Whether a tab is being dragged, which holds the pointer until it is released.
pub(in crate::ui) fn dragging(state: &RibbonState) -> bool {
    state.press.as_ref().is_some_and(|p| p.moved)
        || state.incoming.is_some()
        || state.floating.is_some()
}
