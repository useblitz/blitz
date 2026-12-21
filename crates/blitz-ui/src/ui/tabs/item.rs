//! One tab: its pill, label, close slot and rename field.

use super::{
    BUTTON, CLOSE_INSET, PIN_PAD, TAB_END_PAD, TAB_PAD,
    drag::{DragTab, Press},
    field::text_field,
    layout::{Axis, FieldLayout},
};
use crate::{
    Action, Blitz,
    ui::{
        icons::{self, icon},
        theme,
    },
};
use gpui::{
    AnyElement, Bounds, Context, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseUpEvent, ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled, div,
    point, prelude::FluentBuilder, px,
};
use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

/// What one tab needs to draw itself.
pub(super) struct TabView<'a> {
    pub(super) tab: &'a crate::Tab,
    pub(super) index: usize,
    /// Left, top, width and height in strip coordinates.
    pub(super) rect: (f32, f32, f32, f32),
    pub(super) label: f32,
    pub(super) title: gpui::Div,
    pub(super) drag_title: SharedString,
    pub(super) pinned: bool,
    pub(super) hovered: bool,
    pub(super) reduced: bool,
    pub(super) field: Option<(String, Range<usize>, usize)>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum TabSlot {
    Spinner,
    Activity,
    Close,
    Empty,
}

pub(super) fn tab_slot(tab: &crate::Tab, hovered: bool, editing: bool) -> TabSlot {
    if tab.loading {
        TabSlot::Spinner
    } else if editing {
        TabSlot::Empty
    } else if hovered || tab.active {
        TabSlot::Close
    } else if tab.activity {
        TabSlot::Activity
    } else {
        TabSlot::Empty
    }
}

pub(super) fn tab_element(
    palette: theme::Palette,
    view: TabView,
    field_layout: &Rc<RefCell<Option<FieldLayout>>>,
    caret: &Rc<Cell<Option<Bounds<Pixels>>>>,
    cx: &mut Context<Blitz>,
) -> AnyElement {
    let TabView {
        tab,
        index,
        rect: (left, top, width, height),
        label,
        title,
        drag_title,
        pinned,
        hovered,
        reduced,
        field,
    } = view;
    let id = tab.id;
    let active = tab.active;
    // On the selection fill already: the focused pane's tab, or one beside it in its split,
    // which keeps the muted label so the focused one stands out.
    let filled = active || tab.shown;
    let editing = field.is_some();
    let text = if active {
        palette.active_fg()
    } else if hovered && tab.shown {
        palette.fg()
    } else {
        palette.muted()
    };

    let elevated = tab.elevated;
    let collapsed = tab.collapsed;
    let settings_icon = if tab.icon.is_some() {
        icons::LOGO
    } else {
        icons::GEAR
    };
    let tab_icon = tab.icon.clone();
    let drag_icon = tab_icon.clone();
    let mut element = div()
        .id(("tab", id.0 as usize))
        .absolute()
        .top(px(top))
        .left(px(left))
        .w(px(width))
        .h(px(height))
        .flex()
        .items_center()
        .gap(px(6.))
        .overflow_hidden()
        .rounded(px(palette.radius))
        .text_color(text)
        .pl(px(if pinned { PIN_PAD } else { TAB_PAD }))
        .pr(px(TAB_END_PAD))
        .border_1()
        .border_color(if editing {
            palette.accent()
        } else if let Some(slot) = tab.tint {
            palette.tint(slot)
        } else if active {
            palette.active_border()
        } else {
            gpui::transparent_black()
        })
        .when(!active && !editing, |d| d.cursor_pointer())
        .when(hovered && !filled, |d| d.bg(palette.hover()))
        .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
            let state = &mut app.ui.tabs;
            if *hovered {
                state.hovered = Some(id);
            } else if state.hovered == Some(id) {
                state.hovered = None;
            }
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if event.click_count >= 2 {
                    app.ui.tabs.press = None;
                    app.dispatch(Action::Rename(id), window, cx);
                    return;
                }

                let previous = app.strip.active();
                let state = &mut app.ui.tabs;
                let layout = &state.layout;
                let slot = layout.starts.get(index).copied().unwrap_or(layout.lead);
                let origin = match layout.axis {
                    Axis::Across => point(px(layout.origin + left), px(top)),
                    Axis::Down => point(px(left), px(layout.origin + top)),
                };
                state.press = Some(Press {
                    visual: DragTab {
                        title: drag_title.clone(),
                        collapsed,
                        leading: if id == crate::SETTINGS {
                            Some(Cow::Borrowed(settings_icon))
                        } else if let Some(custom) = drag_icon.clone() {
                            Some(custom)
                        } else {
                            pinned.then_some(Cow::Borrowed(icons::PIN))
                        },
                        elevated,
                        fg: palette.active_fg(),
                        bg: palette.active_bg(),
                        radius: palette.radius,
                        font_size: palette.font_size,
                        border: palette.active_border(),
                        width: px(width),
                        height,
                        offset: event.position - origin,
                    },
                    #[cfg(windows)]
                    popup: None,
                    previous,
                    id,
                    index,
                    start: (f32::from(event.position.x), f32::from(event.position.y)),
                    pointer: layout.axis.of(event.position),
                    scroll: state.scroll.map(|s| s.target()).unwrap_or_default(),
                    slot,
                    len: layout.lens.get(index).copied().unwrap_or(layout.tab_height),
                    moved: false,
                    drag: slot,
                });
                if !active {
                    app.dispatch(Action::Select(id), window, cx);
                }
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                app.dispatch(Action::Menu(id, event.position), window, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
        )
        .on_mouse_up(
            MouseButton::Middle,
            cx.listener(move |app, _: &MouseUpEvent, window, cx| {
                app.dispatch(Action::Close(id), window, cx);
            }),
        );

    if id == crate::SETTINGS {
        element = element.child(icon(settings_icon, icons::SIZE, text).opacity(label));
    } else if let Some(custom) = tab_icon {
        element = element.child(icons::icon_cow(custom, icons::SIZE, text).opacity(label));
    } else if pinned {
        element = element.child(icon(icons::PIN, icons::SIZE, text).opacity(label));
    }
    if collapsed {
        element = element.child(icon(icons::COPY, icons::SIZE, text).opacity(label));
    }
    if tab.elevated {
        element = element.child(icon(icons::SHIELD, icons::SIZE, text).opacity(label));
    }

    // The label keeps its place while being renamed; the field is laid over it.
    let title = title.opacity(if editing { 0. } else { label });
    let mut slot = div().relative().flex_1().min_w_0().h(px(16.)).child(title);
    if let Some((text, selection, cursor)) = field {
        slot = slot.child(text_field(
            palette,
            Some(id),
            text,
            (selection, cursor),
            field_layout.clone(),
            caret.clone(),
            cx,
        ));
    }
    element = element.child(slot);

    // The close button and the activity mark share one fixed slot, so the tab never reflows.
    let mut trailing = div()
        .relative()
        .flex_none()
        .size(px(BUTTON))
        .flex()
        .items_center()
        .justify_center();
    let slot = tab_slot(tab, hovered, editing);
    if slot == TabSlot::Spinner {
        let spinner = icon(icons::SPINNER, icons::SIZE, text).when(!reduced, |svg| {
            svg.with_timed_transformation(gpui::TimedTransformation::rotation(
                std::time::Duration::from_millis(800),
                gpui::Transformation::default(),
            ))
        });
        trailing = trailing.child(spinner);
    } else if slot == TabSlot::Activity {
        trailing = trailing.child(icon(icons::ACTIVITY, icons::SIZE, palette.accent()));
    }
    if slot == TabSlot::Close {
        let group: SharedString = format!("close-tab-{}", id.0).into();
        trailing = trailing.child(
            div()
                .id(("close", id.0 as usize))
                .cursor_pointer()
                .group(group.clone())
                .absolute()
                .top_0()
                .left(px(2.))
                .size_full()
                .p(px(CLOSE_INSET))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
                )
                .on_click(cx.listener(move |app, _, window, cx| {
                    app.dispatch(Action::Close(id), window, cx)
                }))
                .child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(palette.nested_radius()))
                        .group_hover(group, move |s| s.bg(palette.hover()))
                        .when(!hovered, |d| d.opacity(0.7))
                        .child(icon(icons::CLOSE, icons::SIZE, text)),
                ),
        );
    }
    element.child(trailing).into_any_element()
}
