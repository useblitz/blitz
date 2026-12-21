//! The ribbon: tabs, the new-tab button, draggable space and window controls in one 36 px bar.
//!
//! Element's title bar, nearly one to one: flat on the terminal's background, 26 px tabs with
//! 7 px default corners, muted inactive labels, a shared close/activity slot, an inline rename that keeps
//! the label's place, pointer-tracked reordering and tabs that grow open. Refinements from
//! Affect UI: the selection fill glides between tabs like its segmented control, the strip fades
//! at an overflowing edge, and reduced motion is honored. See `docs/design-system.md`.
//!
//! With `ui.vertical_tabs`, the same tabs run down a column on the left, after Element's
//! sidebar, and the bar keeps only the draggable space, the settings warning and the window
//! controls. Layout, motion, dragging and scrolling are shared and work along either axis.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Instant,
};

use blitz_core::TabId;
use gpui::{
    AnyElement, AnyWindowHandle, Context, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Pixels, ScrollEvent, SharedString, StatefulInteractiveElement,
    Styled, Window, WindowControlArea, div, linear_color_stop, linear_gradient, point,
    prelude::FluentBuilder, px,
};

mod drag;
mod field;
mod item;
mod layout;

#[cfg(test)]
use drag::{DRAG_SLOP, insertion_index};
pub(super) use drag::{
    DragTab, cancel_drag, clear_incoming, dragging, floating, pointer_move, pointer_up, pressing,
    preview_incoming, take_incoming,
};
use drag::{Incoming, Press};
use field::tab_search;
pub(super) use field::{ask_field, search_close, search_width, settings_field};
#[cfg(test)]
use item::{TabSlot, tab_slot};
use item::{TabView, tab_element};
use layout::{Axis, FieldLayout, Layout};

use super::{
    icons::{self, icon},
    theme::{self, Tween},
};
use crate::{Action, Blitz, i18n::Text};

pub const RIBBON_HEIGHT: f32 = 36.;
pub(super) const TAB_HEIGHT: f32 = 26.;
/// Space before the first tab. It scrolls away with the strip.
pub const GUTTER: f32 = 8.;
const TAB_INSET: f32 = 5.;
/// Where a tab's label begins, which the terminal text lines up with.
pub const TAB_PAD: f32 = 10.;
const TAB_GAP: f32 = 4.;
const TAB_MIN: f32 = 140.;
/// Pinned tabs: pin, a short title and the close slot.
const PINNED_WIDTH: f32 = 120.;
/// Pinned tabs start closer to the edge, since the pin leads instead of text.
const PIN_PAD: f32 = 6.;
const CLOSE_INSET: f32 = 3.;
const BUTTON: f32 = 26.;
const TAB_END_PAD: f32 = 2.;
const DRAG_SPACE: f32 = 24.;
const FADE: f32 = 16.;
/// Element's 300 px sidebar narrowed for tab titles.
const COLUMN_WIDTH: f32 = 220.;
/// Line height for tab labels and the tab-shaped chrome that labels itself like they do.
pub(super) const TAB_LINE_HEIGHT: f32 = 16.;

/// The metrics tabs draw with, shared by the other tab-shaped chrome, such as the ribbon's
/// download track, so the two cannot drift apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TabMetrics {
    /// The configured maximum horizontal tab width (`ui.tab_width`). Ribbon tabs shrink from
    /// it toward `TAB_MIN` when crowded; a standalone tab-shaped surface takes it as-is, so
    /// its width never shifts as its label changes.
    pub(super) width: f32,
    /// Tab height in either orientation (`ui.tab_height`).
    pub(super) height: f32,
    /// Control corner radius (`ui.border_radius`), as tabs draw it.
    pub(super) radius: f32,
    /// Interface text size (`ui.font_size`), as tab labels draw it.
    pub(super) font_size: f32,
}

impl TabMetrics {
    pub(super) fn from_app(app: &Blitz) -> Self {
        let ui = &app.config.settings.ui;
        let palette = app.palette();
        Self {
            width: ui.tab_width,
            height: ui.tab_height,
            radius: palette.radius,
            font_size: palette.font_size,
        }
    }

    /// The tab radius on a surface of the given height: the tab radius itself, capped at
    /// half the height so a thin track stays a pill and a zero radius stays square.
    pub(super) fn radius_at(self, height: f32) -> f32 {
        self.radius.min(height / 2.).max(0.)
    }
}

/// Keep the settings categories and controls reachable at the minimum window width.
pub(super) fn column_width(app: &Blitz, window: &Window) -> f32 {
    if !app.config.settings.ui.vertical_tabs || app.gated() {
        0.
    } else if app.strip.active() == Some(crate::SETTINGS) {
        (f32::from(window.viewport_size().width) - 264.).clamp(96., COLUMN_WIDTH)
    } else {
        COLUMN_WIDTH
    }
}
/// Rows sit almost flush, like Element's QuickPick rows, with a hairline of air.
const ROW_GAP: f32 = 2.;
/// Between the last row and the split button.
const SPLIT_GAP: f32 = 4.;

/// Visual state of the tabs. Behavior lives in the application.
#[derive(Default)]
pub struct RibbonState {
    floating: Option<(DragTab, gpui::Point<Pixels>)>,
    search: Option<Tween>,
    search_overhang: f32,
    hovered_group: Option<TabId>,
    rails: HashMap<TabId, Tween>,
    filter: String,
    /// Each tab's start and length along the axis.
    pos: HashMap<TabId, Tween>,
    len: HashMap<TabId, Tween>,
    born: HashMap<TabId, Instant>,
    titles: HashMap<TabId, super::text_swap::TextSwap>,
    ready: bool,
    arrival: theme::Arrival,
    indicator: Option<(Tween, Tween)>,
    hovered: Option<TabId>,
    press: Option<Press>,
    scroll: Option<Tween>,
    last_active: Option<TabId>,
    last_extent: (f32, f32),
    layout: Layout,
    field: Rc<RefCell<Option<FieldLayout>>>,
    selecting: bool,
    /// A tab dragged in from another window, reserving its slot in this strip.
    incoming: Option<Incoming>,
    /// The other window a dragged tab is currently over.
    external: Option<AnyWindowHandle>,
    /// The split button's bottom-left corner in window coordinates.
    split: (f32, f32),
    /// Whether the popover was open when the chevron was pressed. The press closes it first,
    /// since it lands outside the menu, so a second press toggles it shut instead of reopening.
    popover_was_open: bool,
    /// The top-left Blitz logo button's bottom-left corner in window coordinates.
    app_menu_anchor: (f32, f32),
    /// Whether the Blitz logo menu was open when the logo button was pressed.
    app_menu_was_open: bool,
}

impl RibbonState {
    fn reveal(&mut self, window: &Window, reduced: bool) -> f32 {
        let opacity = self.arrival.opacity(Instant::now(), reduced);
        if opacity < 1. {
            window.request_animation_frame();
        }
        opacity
    }

    pub(super) fn begin_restore(&mut self) {
        // The empty ribbon can already have painted while waiting for the server.
        // Lay out all restored tabs at their final widths instead of growing each one.
        self.ready = false;
        self.arrival = theme::Arrival::Pending;
    }
}

/// Room the window controls take on the right of the ribbon.
fn controls_width() -> f32 {
    if cfg!(target_os = "windows") {
        3. * BUTTON + 2. * 4. + 6.
    } else {
        0.
    }
}

pub fn ribbon(app: &mut Blitz, window: &mut Window, cx: &mut Context<Blitz>) -> AnyElement {
    let metrics = TabMetrics::from_app(app);
    let ribbon_height = metrics.height + 10.;
    let maximized = window.is_maximized();
    let viewport = f32::from(window.viewport_size().width);
    // Onboarding has no tabs: the ribbon keeps only the drag area and window controls.
    let gated = app.gated();
    let vertical = app.config.settings.ui.vertical_tabs && !gated;
    let compact =
        vertical && viewport - column_width(app, window) - controls_width() - DRAG_SPACE < 160.;
    let download = if app.settings.preparing {
        None
    } else {
        super::download::ribbon_trailing(app, compact, window, cx)
    };
    let download_hairline = if app.settings.preparing {
        None
    } else {
        super::download::ribbon_hairline(app, window, cx)
    };
    let lead = if cfg!(target_os = "macos") && !vertical {
        78.
    } else {
        0.
    };
    let tabs = (!vertical && !gated && app.restored).then(|| {
        let logo_w = BUTTON + TAB_GAP;
        let avail =
            (viewport - lead - controls_width() - 2. * BUTTON - logo_w - DRAG_SPACE).max(0.);
        let tabs = app.tabs();
        // Keep at least one minimum-width result beside the field.
        let limit = (avail - 2. * GUTTER - TAB_MIN.min(metrics.width) - TAB_GAP).max(BUTTON);
        let logo = logo_button(app, cx);
        let (search, width) = tab_search(app, limit, window, cx);
        let origin = lead + GUTTER + logo_w + width;
        let room = (avail - GUTTER - width).max(0.);
        let mut layout = Layout::across(
            metrics.width,
            &tabs,
            room,
            origin,
            app.ui.tabs.incoming.as_mut(),
        );
        if tabs.is_empty() && app.tab_search.query().is_some() {
            layout.view = room.min(90.);
        }
        layout.tab_height = metrics.height;
        app.ui.tabs.app_menu_anchor = (lead + GUTTER, (ribbon_height + BUTTON) / 2.);
        app.ui.tabs.split = (origin + layout.view, (ribbon_height + BUTTON) / 2.);
        let strip = strip(app, &tabs, layout, window, cx);
        let opacity = app.ui.tabs.reveal(window, app.ui.reduced.unwrap_or(false));
        div()
            .flex()
            .flex_none()
            .items_center()
            .h_full()
            .opacity(opacity)
            .child(logo)
            .child(search)
            .child(strip)
            .child(split_button(app, cx))
    });

    // The remaining space moves the window; a double-click there opens a tab.
    let space = div()
        .id("drag-space")
        .flex_1()
        .min_w(px(DRAG_SPACE))
        .h_full()
        .when(cfg!(target_os = "windows"), |d| {
            d.window_control_area(WindowControlArea::Drag)
        })
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, event: &MouseDownEvent, window, cx| {
                if event.click_count == 2 {
                    cx.stop_propagation();
                    app.dispatch(Action::New, window, cx);
                } else if !cfg!(target_os = "windows") {
                    window.start_window_move();
                }
            }),
        );

    div()
        .id("ribbon")
        .relative()
        .flex_none()
        .h(px(ribbon_height))
        .w_full()
        .flex()
        .items_center()
        .pl(px(if vertical {
            app.ui.tabs.search_overhang
        } else {
            lead
        }))
        .text_size(px(metrics.font_size))
        .line_height(px(TAB_LINE_HEIGHT))
        .children(tabs)
        .child(space)
        .children(download)
        .when(!gated, |bar| {
            bar.children(update_ready(app, compact, cx))
                .children(settings_warning(app, compact, cx))
        })
        .when(cfg!(target_os = "windows"), |d| {
            d.child(window_controls(app.palette(), maximized))
        })
        .children(download_hairline)
        .into_any_element()
}

/// The vertical tabs: rows down the left, the split button under the last one, and empty
/// space below where a double-click opens a tab, as on the ribbon.
pub fn column(app: &mut Blitz, window: &mut Window, cx: &mut Context<Blitz>) -> Option<AnyElement> {
    if !app.config.settings.ui.vertical_tabs || !app.restored || app.gated() {
        return None;
    }
    let metrics = TabMetrics::from_app(app);
    let height = f32::from(window.viewport_size().height);
    let tabs = app.tabs();
    let mut layout = Layout::down(
        metrics.height,
        &tabs,
        height,
        cfg!(target_os = "macos"),
        app.ui.tabs.incoming.is_some(),
    );
    if tabs.is_empty() && app.tab_search.query().is_some() {
        layout.view = layout.tab_height;
    }
    let top = layout.origin - BUTTON - SPLIT_GAP;
    let column = column_width(app, window);
    let viewport = f32::from(window.viewport_size().width);
    let logo_w = BUTTON + TAB_GAP;
    let limit = (viewport - controls_width() - DRAG_SPACE - 2. * GUTTER - logo_w).max(BUTTON);
    let logo = logo_button(app, cx);
    let (search, width) = tab_search(app, limit, window, cx);
    app.ui.tabs.search_overhang = (logo_w + width + GUTTER - column).max(0.);
    app.ui.tabs.app_menu_anchor = (GUTTER, top + BUTTON);
    let bottom = layout.origin + layout.view + SPLIT_GAP + BUTTON;
    app.ui.tabs.split = (GUTTER, bottom);
    let strip = strip(app, &tabs, layout, window, cx);
    let split = split_button(app, cx);
    let opacity = app.ui.tabs.reveal(window, app.ui.reduced.unwrap_or(false));
    Some(
        div()
            .id("tab-column")
            .opacity(opacity)
            .flex_none()
            .w(px(column_width(app, window)))
            .h_full()
            .flex()
            .flex_col()
            .pt(px(top))
            .text_size(px(metrics.font_size))
            .line_height(px(TAB_LINE_HEIGHT))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, event: &MouseDownEvent, window, cx| {
                    if event.click_count == 2 {
                        cx.stop_propagation();
                        app.dispatch(Action::New, window, cx);
                    }
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .w(px(logo_w + width + GUTTER))
                    .mb(px(SPLIT_GAP))
                    .child(logo)
                    .child(search),
            )
            .child(strip)
            .child(split.mt(px(SPLIT_GAP)).pl(px(GUTTER)))
            .into_any_element(),
    )
}

/// The top-left Blitz logo trigger that opens the application menu.
fn logo_button(app: &Blitz, cx: &mut Context<Blitz>) -> gpui::Stateful<gpui::Div> {
    let palette = app.palette();
    let open = app.menu.as_ref().is_some_and(|menu| menu.app_menu);
    div()
        .id("blitz-app-menu")
        .ml(px(GUTTER))
        .cursor_pointer()
        .flex_none()
        .size(px(BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .group("blitz-app-menu")
        .child(icons::hoverable(
            icons::LOGO,
            icons::SIZE,
            "blitz-app-menu",
            if open {
                palette.active_fg()
            } else {
                palette.muted()
            },
            palette.active_fg(),
        ))
        .capture_any_mouse_down(cx.listener(|app, _: &MouseDownEvent, _, _| {
            app.ui.tabs.app_menu_was_open = app.menu.as_ref().is_some_and(|m| m.app_menu);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if !std::mem::take(&mut app.ui.tabs.app_menu_was_open) {
                    app.dispatch(Action::AppMenu, window, cx);
                }
            }),
        )
}

/// The split button, as in Windows Terminal: the plus opens a tab with the chosen shell and
/// the chevron toggles the new-tab popover.
fn split_button(app: &Blitz, cx: &mut Context<Blitz>) -> gpui::Div {
    let palette = app.palette();
    let popover = app.menu.as_ref().is_some_and(|menu| menu.popover);
    let plus = icon_button(palette, "new-tab", icons::ADD, icons::SIZE)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
        )
        .on_click(cx.listener(|app, _, window, cx| app.dispatch(Action::New, window, cx)));
    let chevron = div()
        .id("new-tab-menu")
        .cursor_pointer()
        .flex_none()
        .size(px(BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(palette.radius))
        .group("new-tab-menu")
        .when(popover, |d| d.bg(palette.active_bg()))
        .hover(move |s| s.bg(palette.active_bg()))
        .child(icons::hoverable(
            icons::CHEVRON,
            icons::SIZE,
            "new-tab-menu",
            if popover {
                palette.fg()
            } else {
                palette.muted()
            },
            palette.fg(),
        ))
        .capture_any_mouse_down(cx.listener(|app, _: &MouseDownEvent, _, _| {
            app.ui.tabs.popover_was_open = app.menu.as_ref().is_some_and(|m| m.popover);
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if !std::mem::take(&mut app.ui.tabs.popover_was_open) {
                    app.dispatch(Action::NewTabMenu(false), window, cx);
                }
            }),
        );
    div()
        .flex_none()
        .flex()
        .items_center()
        .child(plus)
        .child(chevron)
}

// Pane focus can change the representative without changing the visible group tab.
fn visual_id(tab: &crate::Tab) -> TabId {
    if tab.collapsed {
        tab.group.unwrap_or(tab.id)
    } else {
        tab.id
    }
}

fn rail_thickness(axis: Axis, progress: f32) -> f32 {
    let base = match axis {
        Axis::Across => 4.,
        Axis::Down => 3.,
    };
    base + 17. * progress
}

/// The tabs along their axis: sliding, growing open, the gliding selection fill, dragging and
/// soft edges where they overflow.
fn strip(
    app: &mut Blitz,
    tabs: &[crate::Tab],
    layout: Layout,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) -> AnyElement {
    let palette = app.palette();
    let now = Instant::now();
    let reduced = app.ui.reduced.unwrap_or(false);
    let rename = app
        .rename
        .as_ref()
        .map(|(id, r)| (*id, r.text.clone(), r.selection.clone(), r.cursor));
    let axis = layout.axis;
    let row = column_width(app, window) - TAB_INSET - GUTTER;

    let state = &mut app.ui.tabs;
    // Filtering reveals existing tabs immediately, without replaying tab creation.
    let filter = if app.find.output {
        ""
    } else {
        app.tab_search.query().unwrap_or_default()
    };
    if state.layout.axis != axis || state.filter != filter {
        filter.clone_into(&mut state.filter);
        state.pos.clear();
        state.len.clear();
        state.born.clear();
        state.indicator = None;
        state.scroll = None;
        state.press = None;
        state.floating = None;
        state.incoming = None;
        state.external = None;
        state.ready = false;
    }
    let targets = match (&state.press, state.incoming.as_ref()) {
        (Some(press), _) if press.moved => layout.arrange(Some(press)).1,
        (_, Some(incoming)) => {
            layout
                .arrange_drag(
                    incoming.id,
                    incoming.center - incoming.len / 2.,
                    incoming.len,
                )
                .1
        }
        _ => layout.starts.clone(),
    };
    let dragged = state
        .press
        .as_ref()
        .filter(|p| p.moved)
        .map(|p| p.id)
        .or_else(|| state.incoming.as_ref().map(|i| i.id));

    // Keep the selected tab in view when the selection changes.
    let max_scroll = layout.max_scroll();
    let scroll = state.scroll.get_or_insert(Tween::at(0.));
    if scroll.target() > max_scroll {
        *scroll = Tween::at(max_scroll);
    }
    let active = tabs.iter().position(|t| t.active);
    let visual_ids: Vec<_> = tabs.iter().map(visual_id).collect();
    let active_id = active.map(|i| visual_ids[i]);
    let extent = (layout.view, layout.content);
    let resized = extent != state.last_extent;
    state.last_extent = extent;
    if (active_id != state.last_active || resized) && dragged.is_none() {
        if let Some(i) = active {
            let (left, right) = (
                layout.starts[i] - layout.lead,
                layout.starts[i] + layout.lens[i],
            );
            let current = scroll.target();
            let wanted = if left < current {
                left.max(0.)
            } else if right > current + layout.view {
                right - layout.view
            } else {
                current
            };
            scroll.retarget(
                wanted,
                theme::SLOW,
                theme::EASE_MOVE,
                now,
                reduced || !state.ready || active_id == state.last_active,
            );
        }
        state.last_active = active_id;
    }
    let scroll_at = scroll.value(now);
    let mut animating = scroll.running(now);

    // Tabs slide to their slots and grow open; the dragged tab tracks the pointer directly.
    state.pos.retain(|id, _| visual_ids.contains(id));
    state.len.retain(|id, _| visual_ids.contains(id));
    state.titles.retain(|id, _| visual_ids.contains(id));
    state.born.retain(|id, start| {
        visual_ids.contains(id) && now.saturating_duration_since(*start).as_millis() < 400
    });
    let mut starts = Vec::with_capacity(tabs.len());
    let mut lens = Vec::with_capacity(tabs.len());
    let mut labels = Vec::with_capacity(tabs.len());
    for (i, id) in visual_ids.iter().enumerate() {
        let (target_start, target_len) = (targets[i], layout.lens[i]);
        let fresh = !state.len.contains_key(id);
        if fresh && state.ready {
            state.born.insert(*id, now);
        }
        let len = state.len.entry(*id).or_insert_with(|| {
            let tween = Tween::at(target_len);
            if fresh && state.ready {
                tween.from(0., theme::SLOW, theme::EASE_MOVE, now, reduced)
            } else {
                tween
            }
        });
        len.retarget(target_len, theme::SLOW, theme::EASE_MOVE, now, reduced);
        let slot = state
            .pos
            .entry(*id)
            .or_insert_with(|| Tween::at(target_start));
        if Some(tabs[i].id) == dragged {
            *slot = Tween::at(target_start);
        } else {
            slot.retarget(target_start, theme::SLOW, theme::EASE_MOVE, now, reduced);
        }
        animating |= slot.running(now) || len.running(now);
        starts.push(slot.value(now));
        lens.push(len.value(now));
        // A new tab's label waits for the tab to open, then fades in.
        let label = state.born.get(id).map_or(1., |start| {
            let t = theme::progress(*start, theme::SLOW, now, reduced);
            ((t - 0.4) / 0.6).clamp(0., 1.)
        });
        animating |= label < 1.;
        labels.push(label);
    }
    state.ready = true;

    // The selection fill glides like Affect's segmented control: the leading edge moves first.
    // It spans every tab on screen, so a split's tabs read as one selection.
    let shown: Vec<usize> = (0..tabs.len())
        .filter(|&i| tabs[i].shown && Some(tabs[i].id) != dragged)
        .collect();
    let indicator = (!shown.is_empty()).then(|| {
        let follow = shown
            .iter()
            .any(|&i| state.born.contains_key(&visual_ids[i]));
        let span = |starts: &[f32], lens: &[f32]| {
            shown.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &i| {
                (lo.min(starts[i]), hi.max(starts[i] + lens[i]))
            })
        };
        let (lo, hi) = if follow {
            span(&starts, &lens)
        } else {
            span(&targets, &layout.lens)
        };
        let edges = state
            .indicator
            .get_or_insert((Tween::at(lo), Tween::at(hi)));
        if follow {
            *edges = (Tween::at(lo), Tween::at(hi));
        } else {
            let curve = match axis {
                Axis::Across => (0.25, 0.78, 0.3, 1.),
                Axis::Down => theme::GLIDE,
            };
            theme::glide_with(edges, lo, hi, now, reduced, curve);
        }
        let (l, r) = edges;
        animating |= l.running(now) || r.running(now);
        (l.value(now), r.value(now))
    });
    if shown.is_empty() {
        state.indicator = None;
    }
    let hovered = state.hovered;
    state.layout = layout.clone();
    if animating {
        window.request_animation_frame();
    }

    // Left, top, width and height of something spanning `start..start + len` on the axis.
    let top = TAB_INSET;
    let rect = |start: f32, len: f32| match axis {
        Axis::Across => (start - scroll_at, top, len, layout.tab_height),
        Axis::Down => (TAB_INSET, start - scroll_at, row, len),
    };

    let strip = div()
        .id("tab-strip")
        .relative()
        .flex_none()
        .overflow_hidden()
        .on_scroll(cx.listener(wheel));
    let mut strip = match axis {
        Axis::Across => strip.w(px(layout.view)).h_full(),
        Axis::Down => strip.w_full().h(px(layout.view)),
    };
    if tabs.is_empty() && app.tab_search.query().is_some() {
        return strip
            .flex()
            .items_center()
            .pl(px(GUTTER))
            .text_color(palette.muted())
            .whitespace_nowrap()
            .child(app.tr(Text::NoMatches))
            .into_any_element();
    }

    if let Some((lo, hi)) = indicator {
        let (left, top, width, height) = rect(lo, (hi - lo).max(0.));
        strip = strip.child(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(width))
                .h(px(height))
                .rounded(px(palette.radius))
                .bg(palette.active_bg()),
        );
    }

    let field_layout = app.ui.tabs.field.clone();
    let caret = app.ui.caret.clone();
    for (i, tab) in tabs.iter().enumerate() {
        if Some(tab.id) == dragged {
            continue;
        }
        let field = rename
            .as_ref()
            .filter(|r| r.0 == tab.id)
            .map(|r| (r.1.clone(), r.2.clone(), r.3));
        let automatic = !tab.collapsed
            && field.is_none()
            && app
                .live
                .get(&tab.id)
                .is_some_and(|live| live.name.is_none());
        let drag_title: SharedString = tab.title.clone().into();
        let title = app.ui.tabs.titles.entry(visual_ids[i]).or_default().render(
            drag_title.clone(),
            now,
            reduced || !automatic,
            window,
        );
        let view = TabView {
            tab,
            index: i,
            rect: rect(starts[i], lens[i]),
            label: labels[i],
            title,
            drag_title,
            pinned: tab.pinned,
            hovered: hovered == Some(tab.id),
            reduced,
            field,
        };
        strip = strip.child(tab_element(palette, view, &field_layout, &caret, cx));
    }

    // Draw above the tabs so widening a rail never shifts labels or changes drag targets.
    let spans = group_spans(tabs, &starts, &lens);
    let searching =
        !app.find.output && app.tab_search.query().is_some_and(|q| !q.trim().is_empty());
    let state = &mut app.ui.tabs;
    state
        .rails
        .retain(|group, _| spans.iter().any(|s| s.0 == *group));
    if searching || dragged.is_some() || !spans.iter().any(|s| Some(s.0) == state.hovered_group) {
        state.hovered_group = None;
    }
    for (group, lo, hi, tint) in spans {
        let collapsed = app.collapsed.iter().any(|ids| ids.contains(&group));
        let hot = !searching && dragged.is_none() && state.hovered_group == Some(group);
        let motion = state.rails.entry(group).or_insert_with(|| Tween::at(0.));
        motion.retarget(
            if hot { 1. } else { 0. },
            theme::BASE,
            theme::EASE_OUT,
            now,
            reduced,
        );
        if motion.running(now) {
            window.request_animation_frame();
        }
        let t = motion.value(now);
        let thickness = rail_thickness(axis, t);
        let start = (lo - scroll_at).max(0.);
        let len = (hi - scroll_at).min(layout.view) - start;
        if len <= 0. {
            continue;
        }
        let (x, y, w, h) = match axis {
            Axis::Across => (start, 0., len, thickness),
            Axis::Down => (0., start, thickness, len),
        };
        let glyph = icons::group_arrow(matches!(axis, Axis::Down), collapsed);
        let color = tint.map_or_else(|| palette.warning(), |slot| palette.tint(slot));
        let rail = div()
            .flex_none()
            .w(px(w))
            .h(px(h))
            .bg(color)
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center()
            .when(t > 0. && len >= 15., |d| {
                // Choose whichever of black and white has higher contrast on the rail.
                let ink = if super::glass::luminance(color.into()) + 0.05 > (1.05_f32 * 0.05).sqrt()
                {
                    gpui::black()
                } else {
                    gpui::white()
                };
                d.child(icon(glyph, icons::SIZE, ink).opacity(t))
            });
        let target = if hot {
            thickness.max(TAB_INSET)
        } else {
            TAB_INSET
        };
        let (width, height) = match axis {
            Axis::Across => (len, target),
            Axis::Down => (target, len),
        };
        strip = strip.child(
            div()
                .id(("group-rail", group.0 as usize))
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(width))
                .h(px(height))
                .when(!searching && dragged.is_none(), |d| {
                    d.occlude()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                        )
                        .on_click(cx.listener(move |app, _, window, cx| {
                            cx.stop_propagation();
                            app.dispatch(Action::ToggleGroupTabs(group), window, cx);
                        }))
                })
                .child(rail),
        );
        // One non-occluding hover area spans the tabs, their gaps and the rail.
        // Only the rail above handles clicks, so tab selection and dragging still work.
        if !searching && dragged.is_none() {
            let (width, height) = match axis {
                Axis::Across => (len, TAB_INSET + layout.tab_height),
                Axis::Down => (TAB_INSET + row, len),
            };
            strip = strip.child(
                div()
                    .id(("group-hover", group.0 as usize))
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(width))
                    .h(px(height))
                    .on_hover(cx.listener(move |app, hover: &bool, _, cx| {
                        let current = &mut app.ui.tabs.hovered_group;
                        if *hover {
                            *current = Some(group)
                        } else if *current == Some(group) {
                            *current = None
                        }
                        cx.notify();
                    })),
            );
        }
    }

    // Soft edges where tabs are scrolled out of view (Affect's segmented control).
    let bg: Hsla = palette.background();
    let clear = Hsla { a: 0., ..bg };
    let angle = if axis == Axis::Across { 90. } else { 180. };
    let edge = || match axis {
        Axis::Across => div().absolute().top_0().w(px(FADE)).h_full(),
        Axis::Down => div().absolute().left_0().w_full().h(px(FADE)),
    };
    if scroll_at > 0.5 {
        let fade = linear_gradient(
            angle,
            linear_color_stop(bg, 0.),
            linear_color_stop(clear, 1.),
        );
        strip = strip.child(edge().left_0().top_0().bg(fade));
    }
    if layout.has_trailing_tabs(scroll_at) {
        let fade = linear_gradient(
            angle,
            linear_color_stop(clear, 0.),
            linear_color_stop(bg, 1.),
        );
        let edge = match axis {
            Axis::Across => edge().right_0(),
            Axis::Down => edge().bottom_0(),
        };
        strip = strip.child(edge.bg(fade));
    }
    strip.into_any_element()
}
/// The extent of each run of tabs split together and out of view, along the axis.
fn group_spans(
    tabs: &[crate::Tab],
    starts: &[f32],
    lens: &[f32],
) -> Vec<(TabId, f32, f32, Option<u8>)> {
    let mut spans: Vec<(TabId, f32, f32, Option<u8>)> = Vec::new();
    for (i, tab) in tabs.iter().enumerate() {
        let Some(group) = tab.group else {
            continue;
        };
        let (lo, hi) = (starts[i], starts[i] + lens[i]);
        match spans.last_mut() {
            Some((last, start, end, tint)) if *last == group => {
                if *tint != tab.group_tint {
                    *tint = None;
                }
                *start = start.min(lo);
                *end = end.max(hi);
            }
            _ => spans.push((group, lo, hi, tab.group_tint)),
        }
    }
    spans
}

/// Element's `SettingsWarning`: between the draggable space and the window controls, a quiet
/// warning-colored button counting the settings that fell back to defaults, or saying the file
/// was not applied. It opens a menu of the problems instead of Element's settings tab.
fn settings_warning(app: &Blitz, compact: bool, cx: &mut Context<Blitz>) -> Option<AnyElement> {
    let palette = app.palette();
    let config = &app.config;
    let label = if config.error.is_some() {
        app.tr(Text::SettingsNotApplied).to_string()
    } else {
        match app.problems().len() {
            0 => return None,
            1 => app.tr(Text::InvalidSetting).to_string(),
            n => {
                let count = n.to_string();
                app.format(Text::InvalidSettings, &[("count", &count)])
            }
        }
    };
    let center = Rc::new(Cell::default());
    let anchor = center.clone();
    Some(
        div()
            .id("settings-warning")
            .relative()
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, (), _, _| anchor.set(point(bounds.center().x, bounds.bottom())),
                )
                .absolute()
                .inset_0(),
            )
            .flex_none()
            .h(px(BUTTON))
            .mr(px(4.))
            .px(px(if compact { 2. } else { 10. }))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(palette.radius))
            .text_size(px(11.))
            .text_color(palette.warning())
            .cursor_pointer()
            .hover(move |s| s.bg(palette.warning_hover()))
            .child(icon(icons::ALERT, icons::SIZE, palette.warning()))
            .when(!compact, |button| button.child(SharedString::from(label)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    let at = center.get();

                    app.dispatch(Action::SettingsMenu(at), window, cx);
                }),
            )
            .into_any_element(),
    )
}

/// A downloaded update, waiting for a restart. It takes the form of the settings warning in the
/// accent color, since it offers something instead of reporting a problem, and opens a menu
/// that says what the restart does before doing it.
fn update_ready(app: &Blitz, compact: bool, cx: &mut Context<Blitz>) -> Option<AnyElement> {
    if !matches!(
        cx.global::<crate::update::Updater>().phase(),
        crate::update::Phase::Ready { .. }
    ) {
        return None;
    }
    let palette = app.palette();
    let center = Rc::new(Cell::default());
    let anchor = center.clone();
    Some(
        div()
            .id("update-ready")
            .relative()
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, (), _, _| anchor.set(point(bounds.center().x, bounds.bottom())),
                )
                .absolute()
                .inset_0(),
            )
            .flex_none()
            .h(px(BUTTON))
            .mr(px(4.))
            .px(px(if compact { 2. } else { 10. }))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(palette.radius))
            .text_size(px(11.))
            .text_color(palette.accent())
            .cursor_pointer()
            .hover(move |s| s.bg(palette.active_bg()))
            .child(icon(icons::UPDATE, icons::SIZE, palette.accent()))
            .when(!compact, |button| {
                button.child(SharedString::from(app.tr(Text::UpdateReady).to_string()))
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    app.dispatch(Action::UpdateMenu(center.get()), window, cx);
                }),
            )
            .into_any_element(),
    )
}

/// Element's chrome button: a 26 px square, muted until hovered.
fn icon_button(
    palette: theme::Palette,
    name: &'static str,
    data: &'static [u8],
    size: f32,
) -> gpui::Stateful<gpui::Div> {
    plain_icon_button(palette, name, data, size).hover(move |s| s.bg(palette.active_bg()))
}

fn plain_icon_button(
    palette: theme::Palette,
    name: &'static str,
    data: &'static [u8],
    size: f32,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(name)
        .cursor_pointer()
        .flex_none()
        .size(px(BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(palette.radius))
        .group(name)
        .child(icons::hoverable(
            data,
            size,
            name,
            palette.muted(),
            palette.fg(),
        ))
}

/// Element's window controls: the same buttons as the new-tab plus, close included.
/// Sizes are tuned per glyph so each shows about the same amount of ink.
fn window_controls(palette: theme::Palette, maximized: bool) -> AnyElement {
    let button = |name: &'static str, data: &'static [u8], size: f32, area: WindowControlArea| {
        icon_button(palette, name, data, size).window_control_area(area)
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.))
        .pr(px(6.))
        .child(button(
            "minimize",
            icons::MINIMIZE,
            icons::SIZE,
            WindowControlArea::Min,
        ))
        .child(button(
            "maximize",
            if maximized {
                icons::COPY
            } else {
                icons::MAXIMIZE
            },
            12.,
            WindowControlArea::Max,
        ))
        .child(button(
            "close-window",
            icons::CLOSE,
            icons::SIZE,
            WindowControlArea::Close,
        ))
        .into_any_element()
}

/// The bottom-left corner of a tab in window coordinates, where its keyboard menu hangs.
pub fn anchor(state: &RibbonState, id: TabId) -> Option<gpui::Point<Pixels>> {
    let layout = &state.layout;
    let i = layout.ids.iter().position(|&tab| tab == id)?;
    let scroll = state.scroll.map(|s| s.target()).unwrap_or_default();
    let start = (layout.origin + layout.starts[i] - scroll).max(layout.origin);
    Some(match layout.axis {
        Axis::Across => point(px(start), px(layout.tab_height + TAB_INSET)),
        Axis::Down => {
            let bottom = (start + layout.lens[i]).min(layout.origin + layout.view);
            point(px(TAB_INSET), px(bottom))
        }
    })
}

/// The bottom center of the chevron that opens the new-tab popover.
pub fn split_anchor(state: &RibbonState) -> gpui::Point<Pixels> {
    point(px(state.split.0 + 1.5 * BUTTON), px(state.split.1))
}

/// The bottom-left corner of the top-left Blitz logo button.
pub fn app_menu_anchor(state: &RibbonState) -> gpui::Point<Pixels> {
    point(px(state.app_menu_anchor.0), px(state.app_menu_anchor.1))
}

fn wheel(app: &mut Blitz, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Blitz>) {
    let delta = event.delta.pixel_delta(px(20.));
    let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
    let state = &mut app.ui.tabs;
    // The ribbon takes either wheel, since most mice only have the vertical one.
    let step = match state.layout.axis {
        Axis::Across if dx.abs() > dy.abs() => dx,
        _ => dy,
    };
    let max = state.layout.max_scroll();
    if max <= 0. {
        return;
    }
    let current = state.scroll.map(|s| s.target()).unwrap_or_default();
    state.scroll = Some(Tween::at((current - step).clamp(0., max)));
    cx.stop_propagation();
    cx.notify();
}

#[cfg(test)]
mod tests {
    const TAB_MAX: f32 = 180.;

    use super::*;
    use gpui::size;

    fn tabs(n: usize) -> Vec<crate::Tab> {
        (0..n as u64)
            .map(|i| crate::Tab {
                id: TabId(i),
                title: String::new(),
                icon: None,
                pinned: false,
                active: i == 0,
                shown: i == 0,
                group_tint: None,
                tint: None,
                group: None,
                collapsed: false,
                activity: false,
                loading: false,
                elevated: false,
            })
            .collect()
    }

    #[test]
    fn collapsed_groups_keep_focus_or_last_used_tab_and_activity() {
        let ids = [TabId(1), TabId(2), TabId(3)];
        for (active, expected) in [(true, 1), (false, 3)] {
            let mut list = tabs(5);
            list[1].active = active;
            list[2].activity = true;
            crate::collapse_tabs(&mut list, &ids, &[TabId(4), TabId(3)], "Gruppe");
            assert_eq!(list[1].title, "Gruppe");
            assert!(list[1].collapsed);
            assert!(!list[0].collapsed && !list[2].collapsed);
            assert_eq!(
                list.iter().map(|tab| tab.id.0).collect::<Vec<_>>(),
                [0, expected, 4]
            );
            assert!(list[1].activity);
        }
    }

    #[test]
    fn collapsed_tab_keeps_its_visual_identity_when_pane_focus_changes() {
        let mut group = tabs(2);
        for tab in &mut group {
            tab.group = Some(TabId(0));
        }
        assert_ne!(visual_id(&group[0]), visual_id(&group[1]));
        for active in 0..2 {
            let mut list = tabs(2);
            for (i, tab) in list.iter_mut().enumerate() {
                tab.group = Some(TabId(0));
                tab.active = i == active;
            }
            crate::collapse_tabs(&mut list, &[TabId(0), TabId(1)], &[], "Group");
            assert_eq!(list[0].id, TabId(active as u64));
            assert_eq!(visual_id(&list[0]), TabId(0));
        }
    }

    #[test]
    fn group_rails_span_visible_and_background_splits() {
        let mut tabs = tabs(5);
        for (i, group) in [(1, 1), (2, 1), (3, 3), (4, 3)] {
            tabs[i].group = Some(TabId(group));
        }
        // Individual accents do not break a group rail.
        tabs[1].tint = Some(3);
        tabs[3].shown = true;
        tabs[4].shown = true;
        let starts = [0., 10., 20., 30., 40.];
        assert_eq!(
            group_spans(&tabs, &starts, &[8.; 5]),
            [(TabId(1), 10., 28., None), (TabId(3), 30., 48., None)]
        );
        tabs[1].group_tint = Some(4);
        tabs[2].group_tint = Some(4);
        assert_eq!(
            group_spans(&tabs, &starts, &[8.; 5]),
            [(TabId(1), 10., 28., Some(4)), (TabId(3), 30., 48., None)]
        );
    }

    #[test]
    fn loading_has_priority_over_hover_and_activity() {
        let mut tabs = tabs(2);
        for tab in &mut tabs {
            tab.loading = true;
            tab.activity = true;
            for hover in [false, true] {
                assert_eq!(tab_slot(tab, hover, false), TabSlot::Spinner);
            }
            tab.loading = false;
            assert_eq!(tab_slot(tab, true, false), TabSlot::Close);
        }
        assert_eq!(tab_slot(&tabs[1], false, false), TabSlot::Activity);
    }

    fn layout(n: usize) -> Layout {
        let lens = vec![100.; n];
        Layout::stack(Axis::Across, &tabs(n), lens, f32::MAX, 0., GUTTER, TAB_GAP)
    }

    fn press(id: u64, drag: f32) -> Press {
        Press {
            visual: DragTab::default(),
            #[cfg(windows)]
            popup: None,
            id: TabId(id),
            index: id as usize,
            start: (0., 0.),
            pointer: 0.,
            scroll: 0.,
            slot: GUTTER + id as f32 * 104.,
            len: 100.,
            moved: true,
            drag,
            previous: None,
        }
    }

    #[test]
    fn lifted_trigger_preserves_the_grab_point_across_window_edges() {
        let tab = DragTab {
            width: px(180.),
            height: TAB_HEIGHT,
            offset: point(px(34.), px(8.)),
            ..Default::default()
        };
        let bounds = tab.bounds(point(px(-10.), px(50.)));
        assert_eq!(bounds.origin, point(px(-44.), px(42.)));
        assert_eq!(bounds.size, size(px(180.), px(TAB_HEIGHT)));
    }

    #[test]
    fn release_above_the_strip_can_start_a_drag_without_a_move_event() {
        let mut tab = press(0, GUTTER);
        tab.moved = false;
        assert!(!tab.is_drag_at(point(px(0.), px(-DRAG_SLOP))));
        assert!(tab.is_drag_at(point(px(0.), px(-20.))));
    }

    #[test]
    fn dragging_past_a_neighbor_midpoint_takes_its_index() {
        let layout = layout(3);
        assert_eq!(layout.arrange(Some(&press(0, GUTTER))).0, 0);
        assert_eq!(layout.arrange(Some(&press(0, 70.))).0, 1);
        assert_eq!(layout.arrange(Some(&press(0, 216.))).0, 2);
        assert_eq!(layout.arrange(Some(&press(2, GUTTER))).0, 0);
    }

    #[test]
    fn neighbors_make_room_for_the_dragged_tab() {
        let (_, starts) = layout(3).arrange(Some(&press(0, 70.)));
        assert_eq!(starts[1], GUTTER);
        assert_eq!(starts[2], GUTTER + 208.);
    }

    #[test]
    fn an_unmoved_press_keeps_the_layout() {
        let layout = layout(2);
        let mut still = press(0, 30.);
        still.moved = false;
        assert_eq!(layout.arrange(Some(&still)).1, layout.starts);
    }

    #[test]
    fn an_incoming_tab_reserves_a_gap_without_a_lifted_tab() {
        let layout = layout(3);
        let (target, starts) = layout.arrange_drag(TabId(9), 70., 100.);
        assert_eq!(target, 1);
        assert_eq!(starts[0], GUTTER);
        assert_eq!(starts[1], GUTTER + 208.);
        assert_eq!(starts[2], GUTTER + 312.);
    }

    #[test]
    fn incoming_gap_keeps_neighbors_visible_and_matches_the_final_strip() {
        let mut incoming = Incoming {
            id: TabId(9),
            pinned: false,
            center: GUTTER,
            len: TAB_MAX,
        };
        for (count, room) in [(1, 800.), (3, 600.), (3, 500.)] {
            let layout = Layout::across(TAB_MAX, &tabs(count), room, 0., Some(&mut incoming));
            let dropped = Layout::across(TAB_MAX, &tabs(count + 1), room, 0., None);
            let (_, starts) = layout.arrange_drag(incoming.id, GUTTER, incoming.len);
            assert_eq!(starts, dropped.starts[1..]);
            assert_eq!(layout.view, dropped.view);
            assert_eq!(layout.max_scroll(), dropped.max_scroll());
            let end = layout.view + layout.max_scroll();
            assert!(starts[count - 1] + layout.lens[count - 1] <= end);
            incoming.center = end;
            assert_eq!(insertion_index(&layout, incoming, &layout.ids), count);
        }
        let column = Layout::down(TAB_HEIGHT, &tabs(1), 500., false, true);
        assert_eq!(
            column.view,
            Layout::down(TAB_HEIGHT, &tabs(2), 500., false, false).view
        );
    }

    #[test]
    fn incoming_tabs_insert_around_filtered_tabs_and_append_at_the_end() {
        let mut filtered = layout(2);
        filtered.ids = vec![TabId(1), TabId(2)];
        let order = [TabId(0), TabId(1), TabId(2)];
        let incoming = |drag: f32| Incoming {
            id: TabId(9),
            center: drag + 50.,
            pinned: false,
            len: 100.,
        };
        assert_eq!(insertion_index(&filtered, incoming(GUTTER), &order), 1);
        assert_eq!(insertion_index(&filtered, incoming(70.), &order), 2);
        assert_eq!(insertion_index(&filtered, incoming(168.), &order), 3);
        let empty = Layout::default();
        assert_eq!(insertion_index(&empty, incoming(GUTTER), &order), 0);
    }

    #[test]
    fn an_incoming_tab_holds_the_pointer_like_a_drag() {
        let mut state = RibbonState::default();
        assert!(!dragging(&state));
        state.incoming = Some(Incoming {
            id: TabId(9),
            center: GUTTER,
            pinned: false,
            len: 100.,
        });
        assert!(dragging(&state));
    }

    #[test]
    fn rows_stack_down_the_column_and_scroll_when_they_overflow() {
        let column = Layout::down(
            TAB_HEIGHT,
            &tabs(5),
            100. + 5. + 2. * (SPLIT_GAP + BUTTON) + GUTTER,
            false,
            false,
        );
        let pitch = TAB_HEIGHT + ROW_GAP;
        assert_eq!(
            column.starts,
            [0., pitch, 2. * pitch, 3. * pitch, 4. * pitch]
        );
        assert_eq!(column.view, 100.);
        assert_eq!(column.max_scroll(), 5. * pitch - 100.);
        // A row dragged below its neighbor's middle swaps with it.
        let row = Press {
            visual: DragTab::default(),
            #[cfg(windows)]
            popup: None,
            id: TabId(0),
            index: 0,
            start: (0., 0.),
            pointer: 0.,
            scroll: 0.,
            slot: 0.,
            len: TAB_HEIGHT,
            moved: true,
            drag: pitch / 2. + 1.,
            previous: None,
        };
        let (target, starts) = column.arrange(Some(&row));
        assert_eq!(target, 1);
        assert_eq!(starts[1], 0.);
    }

    #[test]
    fn column_uses_the_ribbon_space_and_keeps_the_last_label_clear() {
        let rows = tabs(20);
        for (lights, top) in [(false, 5.), (true, RIBBON_HEIGHT)] {
            let top = top + BUTTON + SPLIT_GAP;
            let layout = Layout::down(TAB_HEIGHT, &rows, 245., lights, false);
            assert_eq!(layout.origin, top);
            assert_eq!(
                layout.origin + layout.view + SPLIT_GAP + BUTTON,
                245. - GUTTER
            );
            assert!(layout.has_trailing_tabs(0.));
            let last_visible = layout.starts[19] + TAB_HEIGHT - layout.view;
            assert!(!layout.has_trailing_tabs(last_visible));
            let state = RibbonState {
                layout,
                ..Default::default()
            };
            assert_eq!(
                anchor(&state, TabId(0)),
                Some(point(px(TAB_INSET), px(top + TAB_HEIGHT)))
            );
        }
    }

    #[test]
    fn ribbon_tabs_share_the_room_within_their_limits() {
        let ribbon = Layout::across(TAB_MAX, &tabs(3), 1000., 0., None);
        assert!(ribbon.lens.iter().all(|&len| len == TAB_MAX));
        let crowded = Layout::across(TAB_MAX, &tabs(30), 600., 0., None);
        assert!(crowded.lens.iter().all(|&len| len == TAB_MIN));
        assert_eq!(crowded.view, 600.);
        assert!(crowded.max_scroll() > 0.);
    }

    #[test]
    fn ribbon_scrolls_as_soon_as_readable_tabs_stop_fitting() {
        let mut tabs = tabs(4);
        tabs[0].pinned = true;
        let fit = GUTTER + 4. * TAB_GAP + 120. + 3. * 140.;
        for (room, scroll) in [(fit, 0.), (fit - 1., 1.), (fit - 200., 200.)] {
            let layout = Layout::across(TAB_MAX, &tabs, room, 0., None);
            assert_eq!(layout.lens, [120., 140., 140., 140.]);
            assert_eq!(layout.max_scroll(), scroll);
        }
        let narrow = Layout::across(90., &tabs, 300., 0., None);
        assert_eq!(narrow.lens, [90.; 4]);
        assert!(narrow.max_scroll() > 0.);
    }
}
