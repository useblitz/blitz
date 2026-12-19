//! The context menu.
//!
//! Element's menu: a black panel with a hairline border and 12 px corners, rows shaped like
//! tabs, rules between sections, and an entrance that fades in while dropping 4 px. It hangs
//! 4 px below the pointer, above it when there is no room, and stays 8 px inside the window.
//! From Affect UI's `context-menu-clean.tsx`: one highlight glides between rows, and the panel
//! grows past its 196 px width for long labels. Keys belong to the app.
//!
//! Element's `Menu.tsx`: rows with an icon keep a 16 px icon slot so their labels align, while
//! a row without one starts at the menu's leading inset. Drawn glyphs are muted; shell logos
//! keep their own colors. From Affect's `dropdown-menu-clean.tsx`: radio rows show a check where
//! the shortcut would be, toggle rows show a compact switch there, and choosing a shell keeps
//! the new-tab menu open. A settings choice closes its menu.

use std::time::Instant;

use gpui::{
    AnyElement, Context, HighlightStyle, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point,
    StatefulInteractiveElement, Styled, StyledText, Window, anchored, deferred, div, img, point,
    prelude::FluentBuilder, px,
};

use super::{
    icons::{self, icon},
    switch::{self, Size as SwitchSize},
    theme::{self, Tween},
};
use crate::{
    Action, Blitz, Text,
    menu::{BarMode, Glyph},
};

const BAR_HEIGHT: f32 = 368.;
const WIDTH: f32 = 196.;
const MAX_WIDTH: f32 = 320.;
/// For rows that are sentences, such as settings problems.
const WIDE_MAX_WIDTH: f32 = 480.;
const ROW: f32 = 26.;
const SEARCH_HEIGHT: f32 = super::settings::INPUT_HEIGHT + 4.;
const ICON_SLOT: f32 = 16.;
const RULE: f32 = 9.;
const PAD: f32 = 4.;
const OFFSET: f32 = 4.;
const EDGE: f32 = 8.;
/// The Type Tester's text box, the space above it, and its note while a font is missing.
const TESTER_TEXT: f32 = 104.;
const TESTER_GAP: f32 = 4.;
const TESTER_NOTE: f32 = 22.;

#[derive(Default)]
pub struct MenuState {
    opened: Option<(Point<Pixels>, Instant)>,
    glow: Option<Tween>,
    bar_height: Option<Tween>,
    sections: [Option<Tween>; 2],
    tester: Option<Tween>,
    switch: Option<Tween>,
    choices: gpui::ScrollHandle,
    last_choice: Option<usize>,
    bar_query: Option<String>,
    bar_mode: Option<BarMode>,
    mode: super::text_swap::TextSwap,
    placeholder: super::text_swap::TextSwap,
}

/// Where the menu's top goes: below the point, above it, or as low as the window allows.
fn place_top(y: f32, height: f32, viewport: f32) -> (f32, bool) {
    let limit = viewport - EDGE;
    let below = y + OFFSET;
    if below + height <= limit {
        return (below, false);
    }
    let above = y - OFFSET - height;
    if above >= EDGE {
        return (above, true);
    }
    ((limit - height).max(EDGE), false)
}

fn disclosure(tween: &mut Tween, open: bool, now: Instant, reduced: bool) -> f32 {
    // A fast ease-out revealed most rows on the first frame of a long list.
    tween.retarget(
        if open { 1. } else { 0. },
        200,
        (0.42, 0., 0.58, 1.),
        now,
        reduced,
    );
    tween.value(now)
}

fn bar_height(tween: &mut Option<Tween>, target: f32, now: Instant, reduced: bool) -> f32 {
    let tween = tween.get_or_insert(Tween::at(target));
    tween.retarget(target, theme::GLOW, theme::EASE_MOVE, now, reduced);
    tween.value(now)
}

pub fn menu(app: &mut Blitz, window: &mut Window, cx: &mut Context<Blitz>) -> Option<AnyElement> {
    let palette = app.palette();
    let reduced = app.ui.reduced.unwrap_or(false);
    let Some(menu) = app.menu.as_ref() else {
        app.ui.menu = MenuState::default();
        return None;
    };
    let now = Instant::now();
    let centered = menu.popover || menu.setting_choices() || menu.wide || menu.bar.is_some();
    let bar = menu.bar.is_some();
    let bar_mode = menu.bar_mode();
    let can_cycle = app.can_cycle_bar() || bar_mode == Some(BarMode::PluginSearch);
    let history = menu.history();
    let viewport = window.viewport_size();
    let position = if bar {
        point(viewport.width / 2., viewport.height * 0.14)
    } else {
        menu.position
    };
    let footer_height = if bar { 34. } else { 0. };
    let input_height = if bar { 42. } else { SEARCH_HEIGHT };
    let next_mode = bar_mode.map(BarMode::next).unwrap_or(BarMode::Commands);
    let mode = app.tr(match next_mode {
        BarMode::Commands => Text::CommandsMode,
        BarMode::CommandHistory => Text::HistoryMode,
        BarMode::DirectoryHistory => Text::DirectoryHistoryMode,
        // The cycle never lands on a plugin search; Commands is the safe label.
        BarMode::PluginSearch => Text::CommandsMode,
    });
    let placeholder = if let Some(current_mode) = bar_mode {
        let commands = app.tr(Text::SearchCommands);
        let history_prompt = app.tr(Text::SearchHistory);
        let directories_prompt = app.tr(Text::SearchDirectoryHistory);
        let search_prompt: gpui::SharedString = menu
            .bar_search_provider()
            .and_then(|index| app.shells.bar_searches.get(index))
            .map_or_else(gpui::SharedString::default, |search| {
                search.name.clone().into()
            });
        let prompt = match current_mode {
            BarMode::Commands => &commands,
            BarMode::CommandHistory => &history_prompt,
            BarMode::DirectoryHistory => &directories_prompt,
            BarMode::PluginSearch => &search_prompt,
        };
        let prefix = prompt_prefix(&[
            &commands,
            &history_prompt,
            &directories_prompt,
            &search_prompt,
        ]);
        let hidden = menu.query.as_ref().is_some_and(|q| !q.text.is_empty());
        let suffix = app.ui.menu.placeholder.render(
            prompt[prefix.len()..].to_owned().into(),
            now,
            reduced || hidden,
            window,
        );
        div()
            .flex()
            .when(!prefix.is_empty(), |d| {
                d.child(div().flex_none().child(prefix.to_owned()))
            })
            .child(suffix.flex_1().min_w_0())
    } else {
        div().child(app.tr(Text::Search))
    };
    let hint = app.tr(if history {
        Text::InsertHint
    } else {
        Text::RunHint
    });
    let footer = bar.then(|| {
        div()
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .h(px(footer_height))
            .mt(px(PAD))
            .px(px(8.))
            .border_t_1()
            .border_color(palette.border())
            .text_size(px(11.))
            .text_color(palette.muted())
            .child(div().when(can_cycle, |d| {
                d.child(
                    div()
                        .id("bar-mode")
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(6.))
                        .h(px(26.))
                        .rounded(px(palette.nested_radius()))
                        .cursor_pointer()
                        .hover(|d| d.bg(palette.hover()))
                        .on_click(cx.listener(move |app, _, w, cx| {
                            app.dispatch(Action::CommandBar(next_mode), w, cx);
                        }))
                        .child("Tab")
                        .child(
                            app.ui
                                .menu
                                .mode
                                .render(mode, now, reduced, window)
                                .w(px(120.))
                                .text_color(palette.fg()),
                        ),
                )
            }))
            .when(menu.selected.is_some(), |d| {
                d.child(div().pr(px(6.)).child(hint))
            })
    });
    let selected = menu.selected;
    let history_font = (bar_mode == Some(BarMode::CommandHistory))
        .then(|| app.fonts.terminal(&app.config.settings)[0].clone());
    let items = menu.items.clone();
    let max_width = if bar {
        480.
    } else if menu.wide {
        WIDE_MAX_WIDTH
    } else {
        MAX_WIDTH
    };
    let typing = menu.typing();
    // The specimen, the font that draws it, and a note while that is not the chosen font.
    let tester = menu.tester.as_ref().map(|tester| {
        let family = app
            .settings
            .value(crate::settings::Field::Font, &app.config.settings);
        let (font, real) = app.fonts.specimen(&family);
        let note = (!real).then(|| {
            app.format(
                Text::TesterFallback,
                &[
                    ("name", &family),
                    ("fallback", blitz_settings::DEFAULT_FONT),
                ],
            )
        });
        let text = specimen(
            &tester.edit.text,
            tester.edit.selection.clone(),
            tester.edit.cursor,
            tester.typing,
            palette,
        );
        (tester.open, text, font, note)
    });
    let tester_label = app.tr(Text::TypeTester);
    let terminal = app.config.settings.terminal.clone();
    let search = menu.query.as_ref().map(|query| {
        div()
            .id("menu-search")
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .h(px(input_height))
            .flex_shrink_0()
            .mb(px(PAD))
            .border_b_1()
            .border_color(palette.border())
            .child(icon(icons::SEARCH, icons::SIZE, palette.muted()))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h(px(16.))
                    .overflow_hidden()
                    .when(query.text.is_empty(), |d| {
                        d.child(
                            div()
                                .pl(px(2.))
                                .text_color(palette.muted())
                                .child(placeholder),
                        )
                    })
                    // While the Type Tester has the keys, the query is only drawn.
                    .when(typing, |d| {
                        d.child(
                            div()
                                .pl(px(2.))
                                .whitespace_nowrap()
                                .text_color(palette.fg())
                                .child(query.text.clone()),
                        )
                    })
                    .when(!typing, |d| {
                        d.children(super::tabs::settings_field(app, cx))
                    }),
            )
            .when(typing, |d| {
                d.cursor_text().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|app, _: &MouseDownEvent, window, cx| {
                        if let Some(tester) = app.menu.as_mut().and_then(|m| m.tester.as_mut()) {
                            tester.typing = false;
                        }
                        window.notify_text_input_changed(&app.focus);
                        cx.notify();
                    }),
                )
            })
            .when(bar, |d| {
                d.child(
                    div()
                        .id("close-bar")
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(26.))
                        .rounded(px(palette.nested_radius()))
                        .cursor_pointer()
                        .hover(|d| d.bg(palette.hover()))
                        .on_click(cx.listener(|app, _, w, cx| app.dispatch(Action::Cancel, w, cx)))
                        .child(icon(icons::CLOSE, icons::SIZE, palette.muted())),
                )
            })
    });
    let search_height = if search.is_some() {
        input_height + footer_height
    } else {
        0.
    };
    let tester_area = TESTER_TEXT
        + TESTER_GAP
        + if tester.as_ref().is_some_and(|t| t.3.is_some()) {
            TESTER_NOTE
        } else {
            0.
        };
    let no_matches = app.tr(menu.empty_label());
    let state = &mut app.ui.menu;
    if state.opened.map(|(p, _)| p) != Some(position) {
        state.opened = Some((position, now));
        state.glow = None;
        state.bar_height = None;
        state.sections = [None, None];
        state.switch = None;
        state.tester = None;
        state.choices = gpui::ScrollHandle::new();
        state.last_choice = None;
    }
    // A new filter selects the first result even if the pointer previously scrolled
    // away from it. Don't animate across rows that have just disappeared.
    let query = menu.query.as_ref().filter(|_| bar).map(|edit| &edit.text);
    if state.bar_query.as_ref() != query || state.bar_mode != bar_mode {
        state.bar_query = query.cloned();
        state.bar_mode = bar_mode;
        state.choices.set_offset(Point::default());
        state.last_choice = None;
        state.glow = None;
    }
    let mut expansion = [0.; 2];
    let mut remaining = [0.; 2];
    for (index, section) in state.sections.iter_mut().enumerate() {
        let tween = section.get_or_insert(Tween::at(0.));
        expansion[index] = disclosure(tween, menu.expanded == Some(index), now, reduced);
        remaining[index] = expansion[index]
            * ROW
            * items
                .iter()
                .filter(|row| row.choice() && row.section_index() == index)
                .count() as f32;
    }

    // The Type Tester sits below the choices: a rule, its row, then the specimen unfolding.
    let tester_t = tester.as_ref().map_or(0., |(open, ..)| {
        disclosure(
            state.tester.get_or_insert(Tween::at(0.)),
            *open,
            now,
            reduced,
        )
    });
    let tester_height = if tester.is_some() {
        RULE + ROW + tester_t * tester_area
    } else {
        0.
    };
    let chrome = search_height + tester_height;

    // Row offsets inside the list, for the gliding highlight.
    let mut rows = Vec::with_capacity(items.len());
    let mut y = 0.;
    let mut extra = 0;
    for (i, item) in items.iter().enumerate() {
        let title = item
            .section
            .filter(|_| i == 0 || items[i - 1].section != item.section);
        let divider = i > 0 && (item.separator_before || title.is_some());
        if title.is_some() {
            y += ROW;
            extra += 1;
        }
        if divider {
            extra += 1;
            y += RULE;
        }
        let height = if item.choice() {
            let index = item.section_index();
            let visible = remaining[index].clamp(0., ROW);
            remaining[index] -= visible;
            visible
        } else {
            ROW
        };
        rows.push((y, height, title, divider, i + extra));
        y += height;
    }
    let height = y.max(ROW) + chrome + 2. * PAD + 2.;
    let height = if bar {
        let target = height
            .min(BAR_HEIGHT)
            .min((f32::from(viewport.height) - 2. * EDGE).max(0.));
        bar_height(&mut state.bar_height, target, now, reduced)
    } else if search.is_some() {
        height.min(320. + tester_height)
    } else {
        height
    };
    let (top, above) = if bar {
        let available = f32::from(viewport.height);
        (
            f32::from(position.y)
                .min(available - BAR_HEIGHT - EDGE)
                .max(EDGE),
            false,
        )
    } else {
        place_top(f32::from(position.y), height, f32::from(viewport.height))
    };

    let started = state.opened.map(|(_, t)| t).unwrap_or(now);
    let t = theme::progress(started, theme::BASE, now, reduced);
    let eased = theme::bezier(theme::EASE_OUT, t);
    let shift = (1. - eased) * if above { 4. } else { -4. };

    let glow = selected
        .and_then(|i| rows.get(i).copied())
        .map(|(top, height, ..)| {
            // Keep the highlight inside the unfolding list when the checked row is last.
            let top = top + height - ROW;
            let tween = state.glow.get_or_insert(Tween::at(top));
            tween.retarget(top, theme::GLOW, theme::EASE, now, reduced);
            tween.value(now)
        });
    if selected.is_none() {
        state.glow = None;
    }
    let toggle = items.iter().find(|item| item.toggle).map(|item| {
        let (value, running) = switch::progress(&mut state.switch, item.checked, now, reduced);
        (value, running)
    });
    let switching = toggle.is_some_and(|(_, running)| running);
    if t < 1.
        || switching
        || state.sections.iter().flatten().any(|t| t.running(now))
        || state.tester.is_some_and(|t| t.running(now))
        || state.glow.is_some_and(|g| g.running(now))
        || state.bar_height.is_some_and(|h| h.running(now))
    {
        window.request_animation_frame();
    }
    let selected_item = selected.and_then(|i| items.get(i));
    let glow_danger = selected_item.is_some_and(|i| i.danger);
    let glow_visible = selected_item.is_some_and(|i| i.enabled);

    let mut list = div().relative().flex().flex_col();
    if let Some(top) = glow.filter(|_| glow_visible) {
        list = list.child(
            div()
                .absolute()
                .left(px(PAD))
                .right(px(PAD))
                .top(px(top))
                .h(px(ROW))
                .rounded(px(palette.nested_radius()))
                .bg(if glow_danger {
                    palette.danger_hover()
                } else if bar {
                    palette.active_bg()
                } else {
                    palette.hover()
                }),
        );
    }
    for (i, item) in items.into_iter().enumerate() {
        let (_, height, title, divider, _) = rows[i];
        let enabled = menu.command(i).is_some();
        let trigger = item.trigger();
        let expansion = expansion[item.section_index()];
        let danger = item.danger;
        if divider {
            list = list.child(div().flex_none().h(px(1.)).my(px(4.)).bg(palette.border()));
        }
        if let Some(title) = title {
            list = list.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(ROW))
                    .px(px(14.))
                    .text_size(px(11.))
                    .text_color(palette.muted())
                    .child(title),
            );
        }
        let label = item.row_label();
        let has_icon = item.icon.is_some();
        let glyph = item.icon.map(|glyph| {
            div()
                .flex_none()
                .size(px(ICON_SLOT))
                .flex()
                .items_center()
                .justify_center()
                .child(match glyph {
                    Glyph::Mask(data) => {
                        icon(data, icons::menu_size(data), palette.muted()).into_any_element()
                    }
                    Glyph::MaskOwned(data) => {
                        icons::icon_cow(data, icons::SIZE, palette.muted()).into_any_element()
                    }
                    // Element: logos fill the 16 px slot, since smaller they lose their shape.
                    Glyph::Swatch(slot) => div()
                        .size(px(12.))
                        .rounded_full()
                        .bg(palette.tint(slot))
                        .into_any_element(),
                    Glyph::Logo(image) => img(image).size(px(ICON_SLOT)).into_any_element(),
                })
        });
        // The check takes the shortcut's place at the row's end.
        let trailing = if trigger {
            Some(
                icon(icons::CHEVRON, icons::SIZE, palette.muted())
                    .with_transformation(gpui::Transformation::rotate(gpui::radians(
                        std::f32::consts::PI * expansion,
                    )))
                    .into_any_element(),
            )
        } else if item.toggle {
            Some(
                div()
                    .flex_none()
                    .pl(px(12.))
                    .child(switch::switch(
                        palette,
                        toggle.map_or(0., |(value, _)| value),
                        SwitchSize::Compact,
                    ))
                    .into_any_element(),
            )
        } else if item.checked {
            Some(
                div()
                    .flex_none()
                    .pl(px(12.))
                    .child(icon(icons::CHECK, icons::SIZE, palette.fg()))
                    .into_any_element(),
            )
        } else if !item.shortcut.is_empty() {
            Some(
                div()
                    .flex_none()
                    .pl(px(12.))
                    .text_size(px(10.))
                    .text_color(palette.muted())
                    .child(item.shortcut)
                    .into_any_element(),
            )
        } else {
            None
        };
        let row = div()
            .id(("menu-item", i))
            .flex_none()
            .relative()
            .mx(px(PAD))
            .flex()
            .items_center()
            .gap(px(8.))
            .h(px(ROW))
            .pl(px(if has_icon { 8. } else { 10. }))
            .pr(px(if item.checked || item.toggle || trigger {
                6.
            } else {
                10.
            }))
            .rounded(px(palette.nested_radius()))
            .whitespace_nowrap()
            .text_color(if danger {
                palette.danger_text()
            } else {
                palette.fg()
            })
            .when(enabled, |d| d.cursor_pointer())
            .when(!item.enabled, |d| d.opacity(0.4))
            .on_mouse_move(cx.listener(move |app, _: &MouseMoveEvent, window, cx| {
                let current = app.menu.as_ref().and_then(|m| m.selected);
                if enabled && current != Some(i) {
                    app.dispatch(Action::Hover(i), window, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |app, _: &MouseUpEvent, window, cx| {
                    if enabled {
                        app.dispatch(Action::Choose(i), window, cx);
                    }
                }),
            )
            .children(glyph)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .when_some(history_font.clone(), |d, font| d.font_family(font))
                    .child(label),
            )
            .children(trailing);
        list = if height < ROW {
            list.child(div().flex_none().h(px(height)).overflow_hidden().child(row))
        } else {
            list.child(row)
        };
    }

    if rows.is_empty() && search.is_some() {
        list = list.child(
            div()
                .h(px(ROW))
                .flex()
                .items_center()
                .px(px(14.))
                .text_color(palette.muted())
                .child(no_matches),
        );
    }
    let stop = |_: &mut Blitz, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Blitz>| {
        cx.stop_propagation()
    };
    // Keep font choices reachable in windows shorter than the full menu.
    let list = if search.is_some() || height > f32::from(viewport.height) - 2. * EDGE {
        if selected != state.last_choice
            && let Some(i) = selected
        {
            // The absolute highlight precedes the option rows.
            state
                .choices
                .scroll_to_item(rows[i].4 + usize::from(glow_visible));
        }
        state.last_choice = selected;
        let list_height = ((viewport.height - px(2. * EDGE)).min(px(height))
            - px(chrome + 2. * (PAD + 1.)))
        .max(px(0.));
        list.id("setting-options")
            .overflow_y_scroll()
            .track_scroll(&state.choices)
            .when(bar, |d| d.h(list_height))
            .when(!bar, |d| d.max_h(list_height))
            .into_any_element()
    } else {
        list.into_any_element()
    };
    // After the new-tab menu's shell disclosure: one row with a turning chevron, opening to an
    // editable specimen set like the terminal. Its height unfolds with the same 200 ms ease.
    let type_tester = tester.map(|(_, text, font, note)| {
        let size = terminal.font_size.clamp(11., 20.);
        div()
            .flex_none()
            .flex()
            .flex_col()
            .child(div().flex_none().h(px(1.)).my(px(4.)).bg(palette.border()))
            .child(
                div()
                    .id("type-tester")
                    .flex_none()
                    .mx(px(PAD))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(ROW))
                    .pl(px(10.))
                    .pr(px(6.))
                    .rounded(px(palette.nested_radius()))
                    .cursor_pointer()
                    .hover(|d| d.bg(palette.hover()))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|app, _: &MouseUpEvent, window, cx| {
                            if let Some(menu) = &mut app.menu {
                                menu.toggle_tester();
                            }
                            window.notify_text_input_changed(&app.focus);
                            cx.notify();
                        }),
                    )
                    .child(div().flex_1().min_w_0().child(tester_label))
                    .child(
                        icon(icons::CHEVRON, icons::SIZE, palette.muted()).with_transformation(
                            gpui::Transformation::rotate(gpui::radians(
                                std::f32::consts::PI * tester_t,
                            )),
                        ),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(tester_t * tester_area))
                    .overflow_hidden()
                    .child(
                        div()
                            .pt(px(TESTER_GAP))
                            .mx(px(PAD))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .id("type-tester-text")
                                    .h(px(TESTER_TEXT))
                                    .p(px(10.))
                                    .rounded(px(palette.nested_radius()))
                                    .border_1()
                                    .border_color(if typing {
                                        palette.accent()
                                    } else {
                                        palette.border()
                                    })
                                    .overflow_hidden()
                                    .cursor_text()
                                    .font_family(font)
                                    .text_size(px(size))
                                    .line_height(px((size * terminal.line_height).round()))
                                    .font_weight(gpui::FontWeight(terminal.font_weight))
                                    .text_color(palette.term_fg())
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|app, _: &MouseDownEvent, window, cx| {
                                            cx.stop_propagation();
                                            if let Some(tester) =
                                                app.menu.as_mut().and_then(|m| m.tester.as_mut())
                                            {
                                                tester.typing = true;
                                                tester.edit.move_to(tester.edit.text.len(), false);
                                            }
                                            window.notify_text_input_changed(&app.focus);
                                            cx.notify();
                                        }),
                                    )
                                    .child(text),
                            )
                            .children(note.map(|note| {
                                div()
                                    .pt(px(6.))
                                    .px(px(2.))
                                    .h(px(TESTER_NOTE))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(11.))
                                    .text_color(palette.muted())
                                    .child(note)
                            })),
                    ),
            )
    });
    let panel = div()
        .id("menu")
        .occlude()
        .relative()
        .top(px(shift))
        .opacity(eased)
        .min_w(px(WIDTH))
        .max_w(px(max_width))
        .when(!bar, |d| d.pb(px(PAD)))
        .when(search.is_none(), |d| d.pt(px(PAD)))
        .rounded(px(palette.panel_radius()))
        .border_1()
        .border_color(palette.border())
        .bg(palette.background())
        .shadow(theme::menu_shadow())
        .font_family(theme::UI_FONT)
        .text_size(px(palette.font_size))
        .line_height(px(16.))
        .on_mouse_down_out(cx.listener(|app, _: &MouseDownEvent, window, cx| {
            if app.menu.is_some() {
                app.dispatch(Action::Cancel, window, cx);
            }
        }))
        .on_mouse_down(MouseButton::Left, cx.listener(stop))
        .on_mouse_down(MouseButton::Right, cx.listener(stop))
        .on_mouse_down(MouseButton::Middle, cx.listener(stop))
        .when(search.is_some(), |d| {
            d.w(if bar {
                (viewport.width - px(2. * EDGE)).min(px(max_width))
            } else {
                px(if menu.theme_combobox() { WIDTH } else { 260. })
            })
        })
        .children(search)
        .child(list)
        .children(type_tester)
        .children(footer);

    Some(
        deferred(
            anchored()
                .anchor(if centered {
                    gpui::Anchor::TopCenter
                } else {
                    gpui::Anchor::TopLeft
                })
                .position(point(position.x, px(top)))
                .snap_to_window_with_margin(px(EDGE))
                .child(panel),
        )
        .with_priority(1)
        .into_any_element(),
    )
}

/// The Type Tester's text. While typing, a caret in the accent marks the cursor, or the
/// selection takes the accent at 34%, as the terminal's selection does.
fn specimen(
    text: &str,
    selection: std::ops::Range<usize>,
    cursor: usize,
    typing: bool,
    palette: theme::Palette,
) -> StyledText {
    if !typing {
        return StyledText::new(text.to_owned());
    }
    if !selection.is_empty() {
        return StyledText::new(text.to_owned()).with_highlights([(
            selection,
            HighlightStyle {
                background_color: Some(palette.accent().opacity(0.34)),
                ..HighlightStyle::default()
            },
        )]);
    }
    let cursor = cursor.min(text.len());
    let shown = format!("{}{CARET}{}", &text[..cursor], &text[cursor..]);
    StyledText::new(shown).with_highlights([(
        cursor..cursor + CARET.len_utf8(),
        HighlightStyle {
            color: Some(palette.accent()),
            ..HighlightStyle::default()
        },
    )])
}

/// Drawn in the text at the cursor, since the specimen wraps and has no field layout.
const CARET: char = '|';

// Keep complete shared words stationary. Translations may put the verb at the end.
fn prompt_prefix<'a>(prompts: &[&'a str]) -> &'a str {
    let Some((&first, rest)) = prompts.split_first() else {
        return "";
    };
    let end = rest
        .iter()
        .map(|other| {
            first
                .char_indices()
                .zip(other.chars())
                .take_while(|((_, a), b)| a == b)
                .filter_map(|((i, ch), _)| ch.is_whitespace().then_some(i))
                .last()
                .unwrap_or(0)
        })
        .min()
        .unwrap_or(0);
    &first[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_share_words_but_never_partial_words() {
        assert_eq!(
            prompt_prefix(&[
                "Search commands",
                "Search command history",
                "Search directory history",
            ]),
            "Search"
        );
        assert_eq!(
            prompt_prefix(&[
                "Befehle suchen",
                "Befehlsverlauf durchsuchen",
                "Ordnerverlauf durchsuchen",
            ]),
            ""
        );
        assert_eq!(prompt_prefix(&["探す コマンド", "探す 履歴"]), "探す");
    }

    #[test]
    fn disclosure_opens_and_closes_through_the_same_midpoint() {
        let start = Instant::now();
        let at = |ms| start + std::time::Duration::from_millis(ms);
        let mut tween = Tween::at(0.);
        assert_eq!(disclosure(&mut tween, true, start, false), 0.);
        assert!((disclosure(&mut tween, true, at(100), false) - 0.5).abs() < 0.01);
        assert_eq!(disclosure(&mut tween, false, at(200), false), 1.);
        assert!((disclosure(&mut tween, false, at(300), false) - 0.5).abs() < 0.01);
        assert_eq!(disclosure(&mut tween, true, at(350), true), 1.);
    }

    #[test]
    fn hangs_below_then_above_then_clamps() {
        assert_eq!(place_top(100., 200., 600.), (104., false));
        assert_eq!(place_top(500., 200., 600.), (296., true));
        assert_eq!(place_top(150., 500., 520.), (12., false));
    }

    #[test]
    fn bar_height_animates_between_views_and_respects_reduced_motion() {
        let start = Instant::now();
        let at = |ms| start + std::time::Duration::from_millis(ms);
        let mut tween = None;
        assert_eq!(bar_height(&mut tween, 368., start, false), 368.);
        assert_eq!(bar_height(&mut tween, 160., at(10), false), 368.);
        let mid = bar_height(&mut tween, 160., at(90), false);
        assert!(mid < 368. && mid > 160.);
        assert_eq!(bar_height(&mut tween, 160., at(300), false), 160.);
        assert_eq!(bar_height(&mut tween, 368., at(310), true), 368.);
    }
}
