//! A centered settings form with a horizontal category strip and a collapsible search field.

use std::time::Instant;

use super::{
    icons::{self, icon},
    switch::{self, Size as SwitchSize},
    tabs,
    theme::{self, Tween},
};
use crate::{
    Blitz,
    i18n::Text,
    settings::{Field, GROUPS, STEPS, Target},
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, InteractiveElement, IntoElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Window, canvas, div, point, prelude::FluentBuilder, px,
};

pub(super) const INPUT_HEIGHT: f32 = 28.;
const FORM_WIDTH: f32 = 720.;
/// Room on either side of a category's label, so every button in the strip has the same
/// padding whatever the language.
const CATEGORY_PAD: f32 = 10.;
const GAP: f32 = 4.;

// The margins stay inside the scrollable surface so the wheel works across the window.
fn form_inset(width: f32) -> f32 {
    ((width - FORM_WIDTH) / 2.)
        .floor()
        .max(if width < 500. { 10. } else { 24. })
}

/// Each category button's width: its translated label, measured, plus the padding.
fn category_widths(app: &Blitz, window: &Window) -> Vec<f32> {
    let p = app.palette();
    GROUPS
        .iter()
        .map(|label| {
            let label = app.tr(*label);
            let line = window.text_system().shape_line(
                label.clone(),
                px(p.font_size),
                &[gpui::TextRun {
                    len: label.len(),
                    font: gpui::font(theme::UI_FONT),
                    color: p.fg(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            );
            f32::from(line.width).ceil() + 2. * CATEGORY_PAD
        })
        .collect()
}

/// The left and right edge of one category button, gaps included.
fn category_span(widths: &[f32], index: usize) -> (f32, f32) {
    let start = widths[..index].iter().sum::<f32>() + GAP * index as f32;
    (start, start + widths[index])
}

fn button(app: &Blitz, target: Target, cx: &mut Context<Blitz>) -> Stateful<Div> {
    let p = app.palette();
    div()
        .id(format!("settings-{target:?}"))
        .flex()
        .items_center()
        .gap(px(7.))
        .flex_none()
        .rounded(px(p.radius))
        .h(px(if matches!(target, Target::Group(_)) {
            app.config.settings.ui.tab_height
        } else {
            INPUT_HEIGHT
        }))
        .px(px(8.))
        .cursor_pointer()
        // These draw their own hover and focus. GPUI allows one hover style per element.
        .when(
            !matches!(
                target,
                Target::Search | Target::Group(_) | Target::PluginInstall | Target::PluginSwitch(_)
            ),
            |d| {
                d.when(
                    app.settings.keyboard_navigation && app.settings.focus == target,
                    |d| d.bg(p.hover()),
                )
                .hover(move |d| d.bg(p.hover()))
            },
        )
        .on_click(cx.listener(move |app, _: &ClickEvent, w, cx| {
            cx.stop_propagation();
            if app.settings.focus == target && app.editor().is_some() {
                return;
            }

            app.activate_setting(target, w, cx);
        }))
}

fn search(app: &mut Blitz, limit: f32, window: &mut Window, cx: &mut Context<Blitz>) -> AnyElement {
    let p = app.palette();
    let focused = app.settings.focus == Target::Search;
    let query = &app.settings.query.text;
    let open = focused || !query.is_empty();
    let width = tabs::search_width(
        &mut app.ui.settings_search,
        open,
        limit,
        app.ui.reduced.unwrap_or(false),
        window,
    );
    let mut field = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(16.))
        .whitespace_nowrap()
        .overflow_hidden();
    if query.is_empty() {
        let label = if limit < 130. {
            app.tr(Text::Search)
        } else {
            app.tr(Text::SearchSettings)
        };
        field = field.child(
            div()
                .pl(px(2.))
                .text_color(p.muted())
                .text_ellipsis()
                .child(label),
        );
    } else if !focused {
        field = field.child(div().text_ellipsis().child(query.clone()));
    }
    if focused {
        field = field.children(tabs::settings_field(app, cx));
    }
    let mut search = button(app, Target::Search, cx)
        .w(px(width))
        .h(px(tabs::TAB_HEIGHT))
        .px_0()
        .gap_0()
        .overflow_hidden()
        .group("settings-search")
        .when(width > tabs::TAB_HEIGHT, |d| d.bg(p.hover()))
        .when(focused, |d| d.shadow(p.accent_ring()))
        .when(open, |d| d.cursor_text())
        .when(!open, |d| {
            d.border_1()
                .border_color(p.border())
                .hover(move |d| d.bg(p.active_bg()))
        })
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(tabs::TAB_HEIGHT - if open { 0. } else { 2. }))
                .child(icons::hoverable(
                    icons::SEARCH,
                    icons::SIZE,
                    "settings-search",
                    p.muted(),
                    p.fg(),
                )),
        )
        .when(open, |d| d.child(field));
    if open {
        search = search.child(
            tabs::search_close(p, "clear-search", cx).on_click(cx.listener(
                |app, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();

                    app.settings.clear_search();
                    cx.notify();
                },
            )),
        );
    }
    search.into_any_element()
}

fn categories(
    app: &mut Blitz,
    width: f32,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) -> AnyElement {
    let p = app.palette();
    let widths = category_widths(app, window);
    let page = &app.settings;
    let group = page.group;
    let searching = !page.query.text.trim().is_empty();
    let indicator = &mut app.ui.category_indicator;
    // The whole strip, with a little room to spare.
    let overflow = width < category_span(&widths, GROUPS.len() - 1).1 + 6.;
    if searching || overflow {
        *indicator = None;
    }
    if overflow {
        let anchor = page.category_anchor.clone();
        let open = app.menu.as_ref().is_some_and(|menu| menu.setting_choices())
            && matches!(page.focus, Target::Group(_));
        return button(app, Target::Group(group), cx)
            .relative()
            .hover(move |d| d.bg(p.hover()))
            .when(
                page.keyboard_navigation && matches!(page.focus, Target::Group(_)),
                |d| d.bg(p.hover()),
            )
            .border_1()
            .border_color(if open { p.accent() } else { p.border() })
            .child(if searching {
                app.tr(Text::AllCategories)
            } else {
                app.tr(GROUPS[group])
            })
            .child(icon(icons::CHEVRON, icons::SIZE, p.muted()))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), _, _| {
                        anchor.set(Some(point(bounds.center().x, bounds.bottom())))
                    },
                )
                .absolute()
                .inset_0(),
            )
            .into_any_element();
    }
    page.category_anchor.set(None);
    let mut strip = div()
        .relative()
        .flex()
        .gap(px(GAP))
        .h(px(app.config.settings.ui.tab_height));
    if !searching {
        let (lo, hi) = category_span(&widths, group);
        let edges = indicator.get_or_insert_with(|| (Tween::at(lo), Tween::at(hi)));
        let now = Instant::now();
        theme::glide(edges, lo, hi, now, app.ui.reduced.unwrap_or(false));
        if edges.0.running(now) || edges.1.running(now) {
            window.request_animation_frame();
        }
        let left = edges.0.value(now);
        strip = strip.child(
            div()
                .absolute()
                .left(px(left))
                .w(px(edges.1.value(now) - left))
                .h_full()
                .rounded(px(p.radius))
                .bg(p.active_bg()),
        );
    }
    for (i, label) in GROUPS.iter().enumerate() {
        let selected = !searching && group == i;
        let target = Target::Group(i);
        strip = strip.child(
            button(app, target, cx)
                .w(px(widths[i]))
                .border_1()
                .border_color(if selected {
                    p.active_border()
                } else {
                    gpui::transparent_black()
                })
                .px(px(4.))
                .justify_center()
                .when(!selected, |d| {
                    d.hover(move |d| d.bg(p.hover()).text_color(p.fg()))
                })
                .text_color(if selected { p.active_fg() } else { p.muted() })
                .when(page.keyboard_navigation && page.focus == target, |d| {
                    d.border_1().border_color(p.muted())
                })
                .child(app.tr(*label)),
        );
    }
    strip.into_any_element()
}

fn navigation(app: &mut Blitz, width: f32, window: &mut Window, cx: &mut Context<Blitz>) -> Div {
    let p = app.palette();
    let short = window.viewport_size().height < px(360.);
    let strip = categories(app, width, window, cx);
    let ai_enabled = app.ai_mode() != blitz_settings::AiMode::Off;
    let ask_ai = ai_enabled.then(|| {
        div()
            .id("settings-ask-ai")
            .flex_none()
            .size(px(28.))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(p.radius))
            .cursor_pointer()
            .hover(move |d| d.bg(p.hover()))
            .on_click(cx.listener(|app, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                app.dispatch(crate::Action::Ask(None), window, cx);
            }))
            .child(icon(icons::FROST, icons::SIZE, p.accent()))
    });
    let file = button(app, Target::File, cx)
        .size(px(28.))
        .px_0()
        .justify_center()
        .child(icon(icons::CODE, icons::SIZE, p.muted()));
    let heading = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .child(
            div()
                .flex_none()
                .text_size(px(15.))
                .line_height(px(20.))
                .child(app.tr(Text::Settings)),
        )
        .child(div().flex_1())
        .child(search(
            app,
            width - if ai_enabled { 156. } else { 122. },
            window,
            cx,
        ))
        .children(ask_ai)
        .child(file);
    div()
        .flex()
        .flex_col()
        .flex_none()
        .pt(px(if short { 4. } else { 22. }))
        .pb(px(if short { 4. } else { 14. }))
        .gap(px(if short { 4. } else { 14. }))
        .child(heading)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(strip)
                .when(app.settings.writing() && width >= 400., |d| {
                    d.child(
                        div()
                            .pr(px(8.))
                            .text_color(p.muted())
                            .child(app.tr(Text::Saving)),
                    )
                }),
        )
}

fn control(app: &Blitz, field: Field, value: &str, cx: &mut Context<Blitz>) -> AnyElement {
    use Field::*;
    let p = app.palette();
    let target = Target::Control(field);
    let anchor = app.settings.anchors[field as usize].clone();
    let editing = app
        .settings
        .draft
        .as_ref()
        .is_some_and(|(f, _)| *f == field);
    let open = app.settings.focus == target
        && app.menu.as_ref().is_some_and(|menu| menu.setting_choices());
    let mut input =
        button(app, target, cx)
            .relative()
            .border_1()
            .border_color(if open || editing {
                p.accent()
            } else {
                p.border()
            });
    let numeric = matches!(
        field,
        Radius | Size | Height | UiSize | Weight | Tracking | PadX | PadY | TabWidth | TabHeight
    );
    let dropdown = matches!(
        field,
        SoundPack
            | Theme
            | Language
            | Font
            | Cursor
            | Smoothing
            | LogLevel
            | Titles
            | Smooth
            | Scrolling
            | AiSource
            | AiBuiltinModel
            | AiReasoning
            | AiModel
            | AiRouterModel
    );
    let loading = matches!(field, AiModel | AiRouterModel) && app.loading_models();
    let text = if loading {
        app.tr(Text::AiLoadingModels).to_string()
    } else if matches!(field, AiModel | AiRouterModel) {
        // The list shows the full IDs.
        crate::ai::model_name(&field.display(value, app)).to_owned()
    } else {
        field.display(value, app)
    };
    if editing {
        input = input.cursor_text().child(
            div()
                .relative()
                .w_full()
                .h(px(16.))
                .overflow_hidden()
                .children(tabs::settings_field(app, cx)),
        );
    } else {
        input = input.child(
            div()
                .flex_1()
                .min_w_0()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .when(numeric, |d| d.text_center())
                .when(text.is_empty() || loading, |d| d.text_color(p.muted()))
                .child(if text.is_empty() {
                    app.tr(Text::None)
                } else {
                    text.into()
                }),
        );
    }
    if numeric {
        let step = |up: bool, cx: &mut Context<Blitz>| {
            div()
                .id((if up { "increase" } else { "decrease" }, field as usize))
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.))
                .rounded(px(p.radius))
                .cursor_pointer()
                .hover(move |d| d.bg(p.active_bg()))
                .child(icon(
                    if up { icons::ADD } else { icons::MINIMIZE },
                    icons::SIZE,
                    p.fg(),
                ))
                .on_click(
                    cx.listener(move |app, _: &ClickEvent, _, cx| app.step_setting(field, up, cx)),
                )
        };
        return div()
            .flex()
            .items_center()
            .gap(px(3.))
            .child(step(false, cx))
            .child(input.w(px(if field == Height { 62. } else { 42. })))
            .child(step(true, cx))
            .into_any_element();
    }
    input
        .w(px(174.))
        .when(dropdown && !editing, |d| {
            d.child(icon(icons::CHEVRON, icons::SIZE, p.muted())).child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), _, _| anchor.set(point(bounds.center().x, bounds.bottom())),
                )
                .absolute()
                .inset_0(),
            )
        })
        .into_any_element()
}

fn row(
    app: &mut Blitz,
    field: Field,
    stack: bool,
    problem: Option<String>,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) -> AnyElement {
    let p = app.palette();
    let label = app.tr(field.title());
    let description = app.tr(field.about());
    let value = app.settings.value(field, &app.config.settings);
    let changed = app.setting_changed(field);
    let toggle = matches!(
        field,
        Field::Glass
            | Field::Sounds
            | Field::Motion
            | Field::Vertical
            | Field::LastTab
            | Field::Confirm
            | Field::Ligatures
            | Field::Compact
            | Field::Topmost
            | Field::Updates
            | Field::History
            | Field::BarHistory
            | Field::Banner
            | Field::Open
            | Field::ProgramBg
    );
    let mut title = div()
        .flex()
        .items_center()
        .min_h(px(24.))
        .gap(px(6.))
        .child(label);
    if changed || problem.is_some() {
        title = title.child(
            button(app, Target::Reset(field), cx)
                .h(px(24.))
                .px(px(4.))
                .text_size(px(11.))
                .text_color(p.accent())
                .gap(px(3.))
                .child(icon(icons::RESET, icons::SIZE, p.accent()))
                .child(app.tr(Text::Reset)),
        );
    }
    let copy = div()
        .min_w_0()
        .flex()
        .flex_col()
        .when(!stack, |d| d.flex_1())
        .child(title)
        .child(div().text_color(p.muted()).child(description))
        .when_some(problem, |d, msg| {
            d.child(div().text_color(p.warning()).child(msg))
        });
    let row = div()
        .id(("setting", field as usize))
        .flex()
        .flex_none()
        .w_full()
        .gap(px(if stack { 6. } else { 12. }))
        .px(px(8.))
        // The title reserves a 24 px Reset target around a 16 px line. Account for
        // that extra leading and the font's own whitespace inside the hover fill.
        .pt(px(1.))
        .pb(px(if stack { 8. } else { 5. }))
        .rounded(px(p.radius))
        .when(stack, |d| d.flex_col())
        .when(!stack, |d| d.items_center())
        .child(copy);
    if toggle {
        let target = Target::Control(field);
        let now = Instant::now();
        let reduced = app.ui.reduced.unwrap_or(false);
        let (progress, running) = switch::progress(
            app.ui.switches.entry(field).or_default(),
            value == "true",
            now,
            reduced,
        );
        if running {
            window.request_animation_frame();
        }
        row.cursor_pointer()
            .hover(move |d| d.bg(p.hover()))
            .when(
                app.settings.keyboard_navigation && app.settings.focus == target,
                |d| d.bg(p.hover()),
            )
            .child(switch::switch(p, progress, SwitchSize::Regular))
            .on_click(
                cx.listener(move |app, _: &ClickEvent, w, cx| app.activate_setting(target, w, cx)),
            )
            .into_any_element()
    } else {
        row.child(control(app, field, &value, cx))
            .into_any_element()
    }
}

fn permission_copy(permission: blitz_plugins::Permission) -> (Text, Text) {
    use blitz_plugins::Permission;
    match permission {
        Permission::CustomTabs => (Text::PermCustomTabs, Text::PermCustomTabsAbout),
        Permission::KeyboardInput => (Text::PermKeyboard, Text::PermKeyboardAbout),
        Permission::MouseInput => (Text::PermMouse, Text::PermMouseAbout),
        Permission::Timers => (Text::PermTimers, Text::PermTimersAbout),
        Permission::TerminalRead => (Text::PermTerminalRead, Text::PermTerminalReadAbout),
        Permission::TerminalWrite => (Text::PermTerminalWrite, Text::PermTerminalWriteAbout),
        Permission::Network => (Text::PermNetwork, Text::PermNetworkAbout),
        Permission::Filesystem => (Text::PermFilesystem, Text::PermFilesystemAbout),
        Permission::LocalIpc => (Text::PermLocalIpc, Text::PermLocalIpcAbout),
    }
}

/// Advances and draws one switch of the Plugins page.
fn plugin_switch(
    app: &mut Blitz,
    target: Target,
    on: bool,
    size: SwitchSize,
    window: &mut Window,
) -> Div {
    let p = app.palette();
    let reduced = app.ui.reduced.unwrap_or(false);
    let tween = app.ui.plugin_switches.entry(target).or_default();
    let (progress, running) = switch::progress(tween, on, Instant::now(), reduced);
    if running {
        window.request_animation_frame();
    }
    switch::switch(p, progress, size)
}

/// One plugin: a settings row that opens to its permissions on Element's nested rail.
fn plugin_row(
    app: &mut Blitz,
    index: usize,
    plugin: &blitz_plugins::PluginInfo,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) -> Div {
    let p = app.palette();
    let enabled = app.config.prefs.plugin_enabled(&plugin.id);
    let open = app.settings.open_plugins.contains(&plugin.id);
    let keyboard = app.settings.keyboard_navigation;
    let focus = app.settings.focus;
    let tint = if enabled { p.fg() } else { p.muted() };
    let glyph = match &plugin.icon {
        Some(svg) if svg.format == blitz_plugins::IconFormat::Svg => {
            icons::icon_cow(svg.bytes.clone(), icons::SIZE, tint)
        }
        _ => icon(icons::PLUGINS, icons::SIZE, tint),
    };
    let copy = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(div().text_color(tint).child(plugin.name.clone()))
        .when(!plugin.description.is_empty(), |d| {
            d.child(
                div()
                    .text_color(p.muted())
                    .child(plugin.description.clone()),
            )
        });
    let target = Target::PluginSwitch(index);
    let toggle = button(app, target, cx)
        .px(px(6.))
        .when(keyboard && focus == target, |d| d.bg(p.active_bg()))
        .child(plugin_switch(
            app,
            target,
            enabled,
            SwitchSize::Regular,
            window,
        ));
    let header = button(app, Target::Plugin(index), cx)
        .h_auto()
        .w_full()
        .gap(px(10.))
        .py(px(6.))
        .pr(px(2.))
        .child(glyph)
        .child(copy)
        .child(icon(
            if open {
                icons::CHEVRON_UP
            } else {
                icons::CHEVRON
            },
            icons::SIZE,
            p.muted(),
        ))
        .child(toggle);
    let item = div().flex().flex_col().flex_none().mb(px(6.)).child(header);
    if !open {
        return item;
    }

    let mut details = div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .mt(px(2.))
        // The rail runs down from the center of the plugin's icon.
        .ml(px(15.))
        .pl(px(9.))
        .border_l_1()
        .border_color(p.border());
    for &permission in plugin.permissions.iter().filter(|p| p.is_implemented()) {
        let (title, about) = permission_copy(permission);
        let granted =
            app.config
                .prefs
                .permission_granted(&plugin.id, permission.key(), plugin.is_bundled());
        let target = Target::PluginPermission(index, permission);
        details = details.child(
            button(app, target, cx)
                .h_auto()
                .w_full()
                .gap(px(12.))
                .py(px(4.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(app.tr(title))
                        .child(div().text_color(p.muted()).child(app.tr(about))),
                )
                .child(plugin_switch(
                    app,
                    target,
                    granted,
                    SwitchSize::Compact,
                    window,
                )),
        );
    }
    for (setting_index, setting) in plugin.settings.iter().enumerate() {
        details = details.child(plugin_setting_row(
            app,
            index,
            setting_index,
            plugin,
            setting,
            window,
            cx,
        ));
    }
    if !plugin.settings.is_empty() {
        details = details.child(
            div()
                .px(px(8.))
                .py(px(2.))
                .text_color(p.muted())
                .child(app.tr(Text::PluginSettingsNewTabs)),
        );
    }
    let origin = match &plugin.source {
        blitz_plugins::PluginSource::Installed {
            repo: Some(repo), ..
        } => format!("{repo}, v{}", plugin.version),
        _ => format!("v{}", plugin.version),
    };
    details = details.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .min_h(px(INPUT_HEIGHT))
            .child(
                div()
                    .px(px(8.))
                    .min_w_0()
                    .text_ellipsis()
                    .text_color(p.muted())
                    .child(origin),
            )
            .when(!plugin.is_bundled(), |d| {
                d.child(
                    button(app, Target::PluginRemove(index), cx)
                        .text_color(p.danger_text())
                        .child(app.tr(Text::PluginRemove)),
                )
            }),
    );
    item.child(details)
}

/// One plugin-declared setting inside the plugin's details: a switch, a checked choice
/// menu, or an inline text edit, dressed like the settings rows above it. Reset appears
/// beside a value standing away from its declared default, as in those rows.
fn plugin_setting_row(
    app: &mut Blitz,
    index: usize,
    setting_index: usize,
    plugin: &blitz_plugins::PluginInfo,
    setting: &blitz_plugins::SettingSpec,
    window: &mut Window,
    cx: &mut Context<Blitz>,
) -> AnyElement {
    let p = app.palette();
    let target = Target::PluginSetting(index, setting_index);
    let value = app.plugin_setting_value(&plugin.id, setting);
    let mut title = div()
        .flex()
        .items_center()
        .min_h(px(24.))
        .gap(px(6.))
        .child(setting.name.clone());
    if app.plugin_setting_changed(&plugin.id, setting) {
        title = title.child(
            button(app, Target::PluginSettingReset(index, setting_index), cx)
                .h(px(24.))
                .px(px(4.))
                .text_size(px(11.))
                .text_color(p.accent())
                .gap(px(3.))
                .child(icon(icons::RESET, icons::SIZE, p.accent()))
                .child(app.tr(Text::Reset)),
        );
    }
    let mut copy = div().min_w_0().flex_1().flex().flex_col().child(title);
    if !setting.description.is_empty() {
        copy = copy.child(
            div()
                .text_color(p.muted())
                .child(setting.description.clone()),
        );
    }
    use blitz_plugins::SettingKind;
    match setting.kind {
        SettingKind::Toggle => button(app, target, cx)
            .h_auto()
            .w_full()
            .gap(px(12.))
            .py(px(4.))
            .child(copy)
            .child(plugin_switch(
                app,
                target,
                value == "true",
                SwitchSize::Regular,
                window,
            ))
            .into_any_element(),
        SettingKind::Choice | SettingKind::Text => {
            let control = if setting.kind == SettingKind::Choice {
                let anchor = app
                    .settings
                    .plugin_anchors
                    .entry((index, setting_index))
                    .or_default()
                    .clone();
                let open = app.settings.focus == target
                    && app.menu.as_ref().is_some_and(|menu| menu.setting_choices());
                let label = setting.choice_label(&value).unwrap_or(&value).to_owned();
                button(app, target, cx)
                    .relative()
                    .w(px(174.))
                    .border_1()
                    .border_color(if open { p.accent() } else { p.border() })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(label),
                    )
                    .child(icon(icons::CHEVRON, icons::SIZE, p.muted()))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), _, _| {
                                anchor.set(point(bounds.center().x, bounds.bottom()))
                            },
                        )
                        .absolute()
                        .inset_0(),
                    )
            } else {
                let editing = app
                    .settings
                    .plugin_draft
                    .as_ref()
                    .is_some_and(|(at, _)| *at == (index, setting_index));
                let mut control = button(app, target, cx)
                    .relative()
                    .w(px(174.))
                    .border_1()
                    .border_color(if editing { p.accent() } else { p.border() });
                if editing {
                    control = control.cursor_text().child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(16.))
                            .overflow_hidden()
                            .children(tabs::settings_field(app, cx)),
                    );
                } else {
                    control = control.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .when(value.is_empty(), |d| d.text_color(p.muted()))
                            .child(if value.is_empty() {
                                app.tr(Text::None)
                            } else {
                                value.clone().into()
                            }),
                    );
                }
                control
            };
            div()
                .flex()
                .w_full()
                .items_center()
                .gap(px(12.))
                .px(px(8.))
                .py(px(4.))
                .child(copy)
                .child(control)
                .into_any_element()
        }
    }
}

/// The repository field: GitHub's mark in front, Install at the end once there is something to
/// install, and the result of the last install below.
fn plugin_install(app: &Blitz, cx: &mut Context<Blitz>) -> Div {
    let p = app.palette();
    let focused = app.settings.focus == Target::PluginInstall;
    let repo = app.settings.plugin_repo.text.clone();
    let installing = app.settings.plugin_installing;
    let ready = !repo.trim().is_empty();

    let mut text = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(16.))
        .overflow_hidden()
        .whitespace_nowrap();
    if repo.is_empty() {
        text = text.child(
            div()
                .pl(px(2.))
                .text_color(p.muted())
                .text_ellipsis()
                .child(app.tr(Text::PluginRepoPlaceholder)),
        );
    } else if !focused {
        text = text.child(div().text_ellipsis().child(repo));
    }
    if focused {
        text = text.children(tabs::settings_field(app, cx));
    }
    let action = div()
        .id("plugin-install")
        .flex_none()
        .h(px(INPUT_HEIGHT - 6.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(p.nested_radius()));
    let action = if installing {
        action
            .text_color(p.muted())
            .child(app.tr(Text::PluginInstalling))
    } else {
        action
            .bg(p.active_bg())
            .text_color(p.active_fg())
            .hover(move |d| d.bg(p.hover()))
            .on_click(cx.listener(|app, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                app.install_plugin_from_repo(cx);
            }))
            .child(app.tr(Text::PluginInstall))
    };
    let field = button(app, Target::PluginInstall, cx)
        .w_full()
        .pr(px(2.))
        .border_1()
        .border_color(if focused { p.accent() } else { p.border() })
        .cursor_text()
        .child(icon(icons::GITHUB, icons::SIZE, p.muted()))
        .child(text)
        .when(ready || installing, |d| d.child(action));
    let (color, note) = match &app.settings.plugin_status {
        Some((true, message)) => (p.danger_text(), message.clone().into()),
        Some((false, message)) => (p.accent(), message.clone().into()),
        None => (p.muted(), app.tr(Text::PluginInstallAbout)),
    };
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(6.))
        .px(px(8.))
        .mb(px(14.))
        .child(field)
        .child(div().text_color(color).child(note))
}

/// The heading over the installed plugins, in the accent like the group headings of search
/// results, with a bordered Plugins folder button and an icon-only refresh button at its end.
/// Element puts a section's action at the end of its heading, as Sessions does with its
/// sign-out action; the buttons have the Updates page's settings-control style.
fn plugins_heading(app: &Blitz, cx: &mut Context<Blitz>) -> Div {
    let p = app.palette();
    let folder_keyboard =
        app.settings.keyboard_navigation && app.settings.focus == Target::PluginsFolder;
    let refresh_keyboard =
        app.settings.keyboard_navigation && app.settings.focus == Target::PluginsRefresh;
    let folder = div()
        .id("plugins-folder")
        .flex_none()
        .h(px(INPUT_HEIGHT))
        .px(px(10.))
        .flex()
        .items_center()
        .rounded(px(p.radius))
        .border_1()
        .border_color(p.border())
        .text_color(p.fg())
        .cursor_pointer()
        .hover(move |d| d.bg(p.hover()))
        .when(folder_keyboard, |d| d.bg(p.hover()))
        .on_click(cx.listener(|app, _: &ClickEvent, w, cx| {
            cx.stop_propagation();
            app.activate_setting(Target::PluginsFolder, w, cx);
        }))
        .child(app.tr(Text::PluginsFolder));
    let refresh = div()
        .id("plugins-refresh")
        .flex_none()
        .size(px(INPUT_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(p.radius))
        .border_1()
        .border_color(p.border())
        .cursor_pointer()
        .hover(move |d| d.bg(p.hover()))
        .when(refresh_keyboard, |d| d.bg(p.hover()))
        .on_click(cx.listener(|app, _: &ClickEvent, w, cx| {
            cx.stop_propagation();
            app.activate_setting(Target::PluginsRefresh, w, cx);
        }))
        .child(icon(icons::UPDATE, icons::SIZE, p.fg()));
    let actions = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .child(folder)
        .child(refresh);
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .px(px(8.))
        .pb(px(4.))
        .child(
            div()
                .min_w_0()
                .text_ellipsis()
                .text_color(p.accent())
                .child(app.tr(Text::InstalledPlugins)),
        )
        .child(actions)
}

/// The Updates page below the updates toggle: one settings row naming the running version,
/// with the last check's outcome as its muted line and a bordered button at its end, then
/// the shipped changelog. The button reads Check now, stays disabled while a check or
/// download runs, and becomes the accent Restart to update once one is ready.
fn updates_page(app: &Blitz, cx: &mut Context<Blitz>) -> Div {
    let p = app.palette();
    let updater = cx.global::<crate::update::Updater>().clone();
    let phase = updater.phase();
    let can = updater.self_updates();
    let (status, warning): (String, bool) = match &phase {
        crate::update::Phase::Idle if can => (app.tr(Text::UpdateNotChecked).to_string(), false),
        crate::update::Phase::Idle => (app.tr(Text::UpdateUnavailable).to_string(), false),
        crate::update::Phase::Checking => (app.tr(Text::UpdateChecking).to_string(), false),
        crate::update::Phase::UpToDate => (app.tr(Text::UpdateUpToDate).to_string(), false),
        crate::update::Phase::Failed(error) => (
            app.format(Text::UpdateCheckFailed, &[("error", error)]),
            true,
        ),
        crate::update::Phase::Downloading {
            version,
            done,
            total,
        } => {
            let mut text = app.format(Text::Downloading, &[("names", version)]);
            if *total > 0 {
                text.push_str(&format!(" ({}%)", done * 100 / total));
            }
            (text, false)
        }
        crate::update::Phase::Ready {
            version,
            keeps_shells,
        } => (
            app.format(
                if *keeps_shells {
                    Text::UpdateReadyAbout
                } else {
                    Text::UpdateEndsShells
                },
                &[("version", version)],
            ),
            false,
        ),
    };
    let ready = matches!(phase, crate::update::Phase::Ready { .. });
    let busy = matches!(
        phase,
        crate::update::Phase::Checking | crate::update::Phase::Downloading { .. }
    );
    let keyboard = app.settings.keyboard_navigation && app.settings.focus == Target::Update;
    // A settings control: bordered and at input height, like the fields of other rows.
    let action = (can || ready).then(|| {
        let action = div()
            .id("update-check")
            .flex_none()
            .h(px(INPUT_HEIGHT))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(p.radius))
            .border_1();
        if busy {
            action
                .border_color(p.border())
                .text_color(p.muted())
                .when(keyboard, |d| d.bg(p.hover()))
                .child(app.tr(Text::CheckNow))
        } else {
            let primary = ready;
            action
                .border_color(if primary { p.accent() } else { p.border() })
                .text_color(if primary { p.accent() } else { p.fg() })
                .cursor_pointer()
                .hover(move |d| d.bg(p.hover()))
                .when(keyboard, |d| d.bg(p.hover()))
                .on_click(cx.listener(|app, _: &ClickEvent, w, cx| {
                    cx.stop_propagation();
                    app.activate_setting(Target::Update, w, cx);
                }))
                .when(primary, |d| {
                    d.child(icon(icons::UPDATE, icons::SIZE, p.accent()))
                })
                .child(app.tr(if primary {
                    Text::UpdateReady
                } else {
                    Text::CheckNow
                }))
        }
    });
    let version = app.format(Text::CurrentVersion, &[("version", crate::update::CURRENT)]);
    div()
        .flex()
        .flex_col()
        .flex_none()
        // The same row as the settings above it: title, muted line, control at the end.
        .child(
            div()
                .flex()
                .flex_none()
                .w_full()
                .items_center()
                .gap(px(12.))
                .px(px(8.))
                .pt(px(1.))
                .pb(px(5.))
                .mb(px(6.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().min_h(px(24.)).flex().items_center().child(version))
                        .child(
                            div()
                                .text_color(if warning { p.warning() } else { p.muted() })
                                .child(status),
                        ),
                )
                .when_some(action, |d, action| d.child(action)),
        )
        .child(changelog(app))
}

/// The shipped changelog under a group heading like those of search results: per version a
/// row with the date muted at its end, then each section's entries as flat lines.
/// Element and Affect UI have no changelog page; the rows follow Element's flat settings
/// list, as the Plugins page does.
fn changelog(app: &Blitz) -> Div {
    let p = app.palette();
    let mut page = div().flex().flex_col().flex_none().child(
        div()
            .flex_none()
            .px(px(8.))
            .pt(px(22.))
            .text_color(p.accent())
            .child(app.tr(Text::Changelog)),
    );
    for (index, release) in crate::update::changelog().iter().enumerate() {
        let (version, date) = match release.heading.split_once(" - ") {
            Some((version, date)) => (version.trim().to_owned(), Some(date.trim().to_owned())),
            None => (release.heading.clone(), None),
        };
        // Entries wrap onto taller lines than the settings rows, so long notes stay readable.
        let mut notes = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.))
            .px(px(8.))
            .pt(px(if index == 0 { 12. } else { 28. }))
            .line_height(px(20.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .pb(px(6.))
                    .border_b_1()
                    .border_color(p.border())
                    .child(version)
                    .when_some(date, |d, date| {
                        d.child(div().flex_none().text_color(p.muted()).child(date))
                    }),
            );
        for (section, entries) in &release.sections {
            notes = notes.child(
                div()
                    .pt(px(8.))
                    .text_color(p.muted())
                    .child(section.clone()),
            );
            for entry in entries {
                notes = notes.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(div().flex_none().text_color(p.muted()).child("•"))
                        .child(div().flex_1().min_w_0().child(entry.clone())),
                );
            }
        }
        page = page.child(notes);
    }
    page
}

fn setup_header(app: &Blitz, index: usize, short: bool) -> Div {
    let p = app.palette();
    div()
        .flex_none()
        .py(px(if short { 6. } else { 18. }))
        .text_size(px(20.))
        .line_height(px(26.))
        .text_color(p.fg())
        .child(app.tr(STEPS[index].0))
}

fn setup_actions(app: &Blitz, index: usize, cx: &mut Context<Blitz>) -> Div {
    let p = app.palette();
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .py(px(12.))
        .when(index > 0, |d| {
            d.child(button(app, Target::Back, cx).child(app.tr(Text::SetupBack)))
        })
        .child(div().flex_1())
        .when(!app.gated(), |d| {
            d.child(button(app, Target::Skip, cx).child(app.tr(Text::SetupSkip)))
        })
        .child(
            button(app, Target::Next, cx)
                .border_1()
                .border_color(p.accent())
                .text_color(p.accent())
                .child(app.tr(if index + 1 == STEPS.len() {
                    Text::SetupDone
                } else {
                    Text::SetupNext
                })),
        )
}

pub fn view(app: &mut Blitz, window: &mut Window, cx: &mut Context<Blitz>) -> AnyElement {
    let p = app.palette();
    let width = f32::from(window.viewport_size().width) - tabs::column_width(app, window);
    let inset = form_inset(width);
    let available = width - 2. * inset;
    let stack = available < 440.;
    if app.settings.preparing {
        return super::download::preparation(app, window, cx);
    }
    let setup = app.settings.setup;
    let header = match setup {
        Some(i) => setup_header(app, i, window.viewport_size().height < px(400.)),
        None => navigation(app, available, window, cx),
    }
    .px(px(inset));
    let searching = !app.settings.query.text.trim().is_empty();
    let scroll = app.settings.scroll.clone();
    let group = app.settings.group;
    let fields: Vec<Field> = app
        .settings
        .fields(&app.language, &app.config.settings)
        .collect();
    if fields.contains(&Field::AiKey) {
        app.check_ai_key(cx);
    }
    let problems: Vec<(String, String)> = app
        .problems()
        .iter()
        .map(|problem| (problem.key.clone(), app.notice(problem)))
        .collect();
    let page_error = app
        .settings
        .error
        .clone()
        .or_else(|| app.settings.preparation_error.clone());
    let config_error = app.config_error();
    let message = page_error.as_ref().or(config_error.as_ref());
    let mut list = div()
        .id("settings-list")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .track_scroll(&scroll)
        .px(px(inset))
        .pb(px(28.))
        .child(
            div()
                .flex_none()
                .px(px(8.))
                .text_color(p.warning())
                .when_some(message, |d, msg| d.pb(px(8.)).child(msg.clone())),
        );
    if setup.is_none() && !searching && group == crate::settings::PLUGINS_GROUP {
        list = list.child(plugin_install(app, cx));
        list = list.child(plugins_heading(app, cx));
        let plugins: Vec<_> = app
            .managed_plugins()
            .into_iter()
            .map(|(index, plugin)| (index, plugin.clone()))
            .collect();
        for (index, plugin) in plugins {
            list = list.child(plugin_row(app, index, &plugin, window, cx));
        }
    } else {
        let mut last = None;
        for field in fields {
            let problem = problems
                .iter()
                .find(|(key, _)| key == field.key())
                .map(|(_, message)| message.clone());
            let group = field.group();
            let nested = field.ai_mode().is_some();
            // The rail runs on between nested rows, so their gap is inside it.
            let mut item = div().flex_none().when(!nested, |d| d.mb(px(6.)));
            if searching && last != Some(group) {
                item = item.child(
                    div()
                        .px(px(8.))
                        .pt(px(12.))
                        .text_color(p.accent())
                        .child(app.tr(GROUPS[group])),
                );
            }
            let content = row(app, field, stack, problem, window, cx);
            list = list.child(if nested {
                item.ml(px(12.))
                    .pl(px(7.))
                    .pb(px(6.))
                    .border_l_1()
                    .border_color(p.border())
                    .child(content)
            } else {
                item.child(content)
            });
            last = Some(group);
        }
        if setup.is_none() && !searching && group == crate::settings::UPDATES_GROUP {
            list = list.child(updates_page(app, cx));
        }
        if app.settings.shell_step() {
            list = list.child(div().flex_none().p(px(8.)).child(app.tr(Text::SourceShell)));
            let options = std::iter::once((
                None,
                app.tr(Text::SystemDefault).to_string(),
                app.tr(Text::SystemDefaultAbout).to_string(),
            ))
            .chain(
                app.shells
                    .shells
                    .iter()
                    .enumerate()
                    .map(|(i, shell)| (Some(i), shell.name.clone(), shell.description.clone())),
            );
            for (choice, name, about) in options {
                let selected = choice == app.shell;
                // Element's radio card: the name, then one muted line on what sets it apart.
                list = list.child(
                    button(app, Target::Shell(choice), cx)
                        .h_auto()
                        .min_h(px(40.))
                        .py(px(8.))
                        .px(px(10.))
                        .gap(px(10.))
                        .items_start()
                        .mb(px(6.))
                        .border_1()
                        .border_color(if selected { p.accent() } else { p.border() })
                        .child(div().flex_none().mt(px(1.)).child(
                            choice.and_then(|i| app.logos[i].clone()).map_or_else(
                                || icon(icons::TERMINAL, icons::SIZE, p.muted()).into_any_element(),
                                |image| gpui::img(image).size(px(16.)).into_any_element(),
                            ),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(div().text_color(p.fg()).child(name))
                                .when(!about.is_empty(), |d| {
                                    d.child(div().text_color(p.muted()).child(about))
                                }),
                        )
                        .child(
                            div()
                                .flex_none()
                                .mt(px(1.))
                                .size(px(icons::SIZE))
                                .when(selected, |d| {
                                    d.child(icon(icons::CHECK, icons::SIZE, p.accent()))
                                }),
                        ),
                );
            }
        }
        if last.is_none() {
            list = list.child(
                div()
                    .p(px(8.))
                    .text_color(p.muted())
                    .child(app.tr(Text::NoMatchingSettings)),
            );
        }
    }
    div()
        .flex()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .capture_any_mouse_down(cx.listener(|app, _: &gpui::MouseDownEvent, _, cx| {
            if app.settings.keyboard_navigation {
                app.settings.keyboard_navigation = false;
                cx.notify();
            }
        }))
        .text_size(px(p.font_size))
        .line_height(px(16.))
        .flex_col()
        .child(header)
        .child(list.min_w_0())
        .when_some(setup, |d, i| {
            d.child(setup_actions(app, i, cx).mx(px(inset)))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_windows_center_the_form_without_a_sidebar() {
        for width in [1040., 1920., 3440.] {
            assert_eq!(width - 2. * form_inset(width), FORM_WIDTH);
        }
        assert_eq!(form_inset(700.), 24.);
        assert_eq!(form_inset(360.), 10.);
    }

    #[test]
    fn category_highlight_matches_the_button_and_gap() {
        let widths = [60., 80., 40.];
        assert_eq!(category_span(&widths, 0), (0., 60.));
        assert_eq!(category_span(&widths, 1), (64., 144.));
        assert_eq!(category_span(&widths, 2), (148., 188.));
    }
}
