//! The text fields drawn like tabs: tab search, rename, settings and Ask AI.

use super::{BUTTON, CLOSE_INSET, TAB_GAP, layout::FieldLayout, plain_icon_button};
use crate::{
    Action, Blitz,
    i18n::Text,
    ui::{
        icons,
        theme::{self, Tween},
    },
};
use blitz_core::TabId;
use gpui::{
    AnyElement, Bounds, ContentMask, Context, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled,
    TextAlign, TextRun, Window, canvas, div, fill, font, point, prelude::FluentBuilder, px, size,
};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
    time::Instant,
};

/// Both searches expand from a square trigger and reverse smoothly on blur.
pub(in crate::ui) fn search_width(
    state: &mut Option<Tween>,
    open: bool,
    limit: f32,
    reduced: bool,
    window: &mut Window,
) -> f32 {
    let now = Instant::now();
    let progress = state.get_or_insert_with(|| Tween::at(0.));
    progress.retarget(
        if open { 1. } else { 0. },
        theme::BASE,
        theme::EASE_OUT,
        now,
        reduced,
    );
    if progress.running(now) {
        window.request_animation_frame();
    }
    let t = progress.value(now);
    BUTTON + (limit.clamp(BUTTON, 200.) - BUTTON) * t
}

pub(in crate::ui) fn search_close(
    p: theme::Palette,
    id: &'static str,
    cx: &mut Context<Blitz>,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .group(id)
        .flex_none()
        .size(px(BUTTON))
        .p(px(CLOSE_INSET))
        .child(
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(p.nested_radius()))
                .group_hover(id, move |s| s.bg(p.active_bg()))
                .child(icons::hoverable(
                    icons::CLOSE,
                    icons::SIZE,
                    id,
                    p.muted(),
                    p.fg(),
                )),
        )
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _: &MouseDownEvent, _, cx| cx.stop_propagation()),
        )
}

pub(super) fn tab_search(
    app: &mut Blitz,
    limit: f32,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) -> (AnyElement, f32) {
    let p = app.palette();
    let open = app.tab_search.query().is_some();
    let focused = app.tab_search.focused();
    let width = search_width(
        &mut app.ui.tabs.search,
        open,
        limit,
        app.ui.reduced.unwrap_or(false),
        window,
    );
    let width = if limit > 200. {
        BUTTON + (width - BUTTON) * (limit.min(340.) - BUTTON) / (200. - BUTTON)
    } else {
        width
    };
    let mut search = div()
        .id("tab-search")
        .ml(px(TAB_GAP))
        .flex_none()
        .w(px(width))
        .h(px(BUTTON))
        .flex()
        .items_center()
        .overflow_hidden()
        .rounded(px(p.radius))
        .when(width > BUTTON, |d| d.bg(p.hover()))
        .when(focused, |d| d.shadow(p.accent_ring()))
        .when(open, |d| d.cursor_text())
        .when(!open, |d| {
            d.cursor_pointer().hover(move |s| s.bg(p.active_bg()))
        })
        .group("tab-search")
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, _: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if !app.tab_search.focused() {
                    if app.tab_search.query().is_some() {
                        app.tab_search.focus();
                        window.notify_text_input_changed(&app.focus);
                        cx.notify();
                    } else {
                        app.dispatch(
                            if app.active().is_some() {
                                Action::SearchOutput
                            } else {
                                Action::SearchTabs
                            },
                            window,
                            cx,
                        );
                    }
                }
            }),
        )
        .on_mouse_down_out(cx.listener(|app, _: &MouseDownEvent, window, cx| {
            if app.tab_search.focused()
                && !app.menu.as_ref().is_some_and(|menu| menu.search_options())
            {
                app.tab_search.blur();
                window.notify_text_input_changed(&app.focus);
                cx.notify();
            }
        }))
        .child(
            div()
                .flex_none()
                .size(px(BUTTON))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icons::hoverable(
                    icons::SEARCH,
                    icons::SIZE,
                    "tab-search",
                    p.muted(),
                    p.fg(),
                )),
        );
    if let Some(query) = app.tab_search.query() {
        let mut scope = div()
            .id("search-scope")
            .group("search-scope")
            .flex_none()
            .flex()
            .items_center()
            .cursor_pointer()
            .text_color(p.muted())
            .hover(move |s| s.text_color(p.fg()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    app.menu = Some(app.search_menu(event.position));
                    cx.notify();
                }),
            );
        if limit >= 245. {
            scope = scope.child(app.tr(if app.find.output {
                Text::OutputScope
            } else {
                Text::TabScope
            }));
        }
        search = search.child(scope.child(icons::hoverable(
            icons::CHEVRON,
            15.,
            "search-scope",
            p.muted(),
            p.fg(),
        )));
        let mut field = div()
            .relative()
            .ml(px(8.))
            .flex_1()
            .min_w_0()
            .h(px(16.))
            .overflow_hidden()
            .whitespace_nowrap();
        if query.is_empty() {
            field = field.child(
                div()
                    .pl(px(2.))
                    .text_color(p.muted())
                    .text_ellipsis()
                    .child(if limit < 130. {
                        app.tr(Text::Search)
                    } else {
                        app.tr(if app.find.output {
                            Text::FindOutput
                        } else {
                            Text::SearchTabs
                        })
                    }),
            );
        } else if !focused {
            field = field.child(div().text_ellipsis().child(query.to_owned()));
        }
        if let crate::TabSearch::Editing(edit) = &app.tab_search {
            field = field.child(text_field(
                p,
                None,
                edit.text.clone(),
                (edit.selection.clone(), edit.cursor),
                app.ui.tabs.field.clone(),
                app.ui.caret.clone(),
                cx,
            ));
        }
        let close =
            search_close(p, "close-tab-search", cx).on_click(cx.listener(|app, _, window, cx| {
                cx.stop_propagation();

                app.dispatch(Action::ClearTabSearch, window, cx);
            }));
        search = search.child(field);
        if app.find.output && !query.is_empty() {
            if app.find.options[2] && app.frame().matches.is_none() {
                search = search.child(div().text_color(p.muted()).child("!"));
            }
            if limit >= 200. {
                for (id, icon, step) in [
                    ("find-prev", icons::CHEVRON_UP, -1),
                    ("find-next", icons::CHEVRON_DOWN, 1),
                ] {
                    search = search.child(plain_icon_button(p, id, icon, 15.).on_click(
                        cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            app.sync_find(step);
                        }),
                    ));
                }
            }
        }
        search = search.child(close);
    }
    (search.into_any_element(), width)
}

pub(in crate::ui) fn settings_field(app: &Blitz, cx: &mut Context<Blitz>) -> Option<AnyElement> {
    let edit = app.editor()?;
    let secret = matches!(app.settings.draft, Some((crate::settings::Field::AiKey, _)))
        && app.menu.is_none();
    Some(text_field(
        app.palette(),
        Some(crate::SETTINGS),
        // One byte per byte, so the caret and selection stay in place.
        if secret {
            "*".repeat(edit.text.len())
        } else {
            edit.text.clone()
        },
        (edit.selection.clone(), edit.cursor),
        app.ui.tabs.field.clone(),
        app.ui.caret.clone(),
        cx,
    ))
}

/// The Ask AI panel's question.
pub(in crate::ui) fn ask_field(app: &Blitz, cx: &mut Context<Blitz>) -> Option<AnyElement> {
    let edit = &app.ask()?.query;
    Some(text_field(
        app.palette(),
        None,
        edit.text.clone(),
        (edit.selection.clone(), edit.cursor),
        app.ui.tabs.field.clone(),
        app.ui.caret.clone(),
        cx,
    ))
}

pub(super) fn text_field(
    palette: theme::Palette,
    id: Option<TabId>,
    text: String,
    (selection, cursor): (Range<usize>, usize),
    layout: Rc<RefCell<Option<FieldLayout>>>,
    caret: Rc<Cell<Option<Bounds<Pixels>>>>,
    cx: &mut Context<Blitz>,
) -> AnyElement {
    div()
        .id(("text-field", id.map_or(usize::MAX, |id| id.0 as usize)))
        .absolute()
        .inset_0()
        .cursor_text()
        .on_mouse_down_out(cx.listener(move |app, _: &MouseDownEvent, window, cx| {
            if id == Some(crate::SETTINGS) {
                app.commit_setting(cx);
                app.settings.focus = crate::settings::Target::Idle;
                cx.notify();
            } else if id.is_some() && app.rename.is_some() {
                app.dispatch(Action::Commit, window, cx);
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|app, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let index = app
                    .ui
                    .tabs
                    .field
                    .borrow()
                    .as_ref()
                    .map(|f| f.index_for(f32::from(event.position.x)));
                if let Some(index) = index {
                    app.ui.tabs.selecting = true;
                    app.dispatch(Action::Caret(index, event.modifiers.shift), window, cx);
                }
            }),
        )
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, cx| {
                    paint_field(
                        palette, &text, &selection, cursor, bounds, &layout, &caret, window, cx,
                    )
                },
            )
            .size_full(),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn paint_field(
    palette: theme::Palette,
    text: &str,
    selection: &Range<usize>,
    cursor: usize,
    bounds: Bounds<Pixels>,
    layout: &Rc<RefCell<Option<FieldLayout>>>,
    caret: &Rc<Cell<Option<Bounds<Pixels>>>>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let runs: Vec<TextRun> = if text.is_empty() {
        Vec::new()
    } else {
        vec![TextRun {
            len: text.len(),
            font: font(theme::UI_FONT),
            color: palette.active_fg(),
            background_color: None,
            underline: None,
            strikethrough: None,
        }]
    };
    let line = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        px(palette.font_size),
        &runs,
        None,
    );
    let width = f32::from(bounds.size.width);
    let caret_x = f32::from(line.x_for_index(cursor.min(text.len())));
    // Keep the caret in view when the name is longer than the tab.
    let offset = (caret_x - (width - 2.)).max(0.);
    let origin = point(bounds.origin.x - px(offset), bounds.origin.y);
    let height = bounds.size.height;
    let (start, end) = (
        selection.start.min(text.len()),
        selection.end.min(text.len()),
    );
    window.with_content_mask(
        Some(ContentMask {
            bounds: Bounds::new(
                bounds.origin - point(px(1.), px(2.)),
                bounds.size + size(px(2.), px(4.)),
            ),
        }),
        |window| {
            if start < end {
                let left = origin.x + line.x_for_index(start);
                let right = origin.x + line.x_for_index(end);
                window.paint_quad(
                    fill(
                        Bounds::new(
                            point(left, bounds.origin.y - px(1.)),
                            size(right - left, height + px(2.)),
                        ),
                        palette.selection(),
                    )
                    .corner_radii(px(3.)),
                );
            }
            line.paint(origin, height, TextAlign::Left, None, window, cx)
                .ok();
            if start == end {
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + px(caret_x), bounds.origin.y),
                        size(px(1.), height),
                    ),
                    palette.active_fg(),
                ));
            }
        },
    );
    caret.set(Some(Bounds::new(
        point(origin.x + px(caret_x), bounds.origin.y),
        size(px(1.), height),
    )));
    *layout.borrow_mut() = Some(FieldLayout {
        line,
        origin_x: f32::from(origin.x),
    });
}
