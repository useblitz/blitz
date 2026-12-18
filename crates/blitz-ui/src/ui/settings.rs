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
    settings::{Field, GROUPS, Target},
};
use gpui::{
    AnyElement, ClickEvent, Context, Div, InteractiveElement, IntoElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Window, canvas, div, point, prelude::FluentBuilder, px,
};

pub(super) const INPUT_HEIGHT: f32 = 28.;
const FORM_WIDTH: f32 = 720.;
const CATEGORY_WIDTHS: [f32; GROUPS.len()] = [74., 84., 42., 68., 32., 64.];
const GAP: f32 = 4.;

// The margins stay inside the scrollable surface so the wheel works across the window.
fn form_inset(width: f32) -> f32 {
    ((width - FORM_WIDTH) / 2.)
        .floor()
        .max(if width < 500. { 10. } else { 24. })
}

fn category_span(index: usize) -> (f32, f32) {
    let start = CATEGORY_WIDTHS[..index].iter().sum::<f32>() + GAP * index as f32;
    (start, start + CATEGORY_WIDTHS[index])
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
        .on_click(cx.listener(move |app, _: &ClickEvent, _, cx| {
            cx.stop_propagation();
            if app.settings.focus == target && app.editor().is_some() {
                return;
            }

            app.activate_setting(target, cx);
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
    let page = &app.settings;
    let group = page.group;
    let searching = !page.query.text.trim().is_empty();
    let indicator = &mut app.ui.category_indicator;
    let overflow = width < 322.;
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
        let (lo, hi) = category_span(group);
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
                .w(px(CATEGORY_WIDTHS[i]))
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
        .child(search(app, width - 122., window, cx))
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
                cx.listener(move |app, _: &ClickEvent, _, cx| app.activate_setting(target, cx)),
            )
            .into_any_element()
    } else {
        row.child(control(app, field, &value, cx))
            .into_any_element()
    }
}

fn sample(app: &Blitz) -> Div {
    let p = app.palette();
    let settings = &app.config.settings;
    let t = &settings.terminal;
    div()
        .mt(px(12.))
        .mx(px(8.))
        .p(px(14.))
        .border_1()
        .border_color(p.border())
        .rounded(px(p.radius))
        .font_family(app.fonts.terminal(settings)[0].clone())
        .text_size(px(t.font_size))
        .font_weight(gpui::FontWeight(t.font_weight))
        .line_height(px((t.font_size * t.line_height).round()))
        .text_color(p.term_fg())
        .overflow_hidden()
        .child(div().child("Aa Bb Cc   0O  1Il  [] {}"))
        .child(div().child("0123456789   =>   !=   ~"))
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

pub fn view(app: &mut Blitz, window: &mut Window, cx: &mut Context<Blitz>) -> AnyElement {
    let p = app.palette();
    let width = f32::from(window.viewport_size().width) - tabs::column_width(app, window);
    let inset = form_inset(width);
    let available = width - 2. * inset;
    let stack = available < 440.;
    let header = navigation(app, available, window, cx).px(px(inset));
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
    let page_error = app.settings.error.clone();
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
    if !searching && group == crate::settings::PLUGINS_GROUP {
        list = list.child(plugin_install(app, cx));
        let plugins: Vec<_> = app
            .managed_plugins()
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
        if last.is_none() {
            list = list.child(
                div()
                    .p(px(8.))
                    .text_color(p.muted())
                    .child(app.tr(Text::NoMatchingSettings)),
            );
        } else if !searching && group == 1 {
            list = list.child(sample(app));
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
        assert_eq!(category_span(0), (0., 74.));
        assert_eq!(category_span(1), (78., 162.));
        assert_eq!(category_span(2), (166., 208.));
        assert_eq!(category_span(3), (212., 280.));
        assert_eq!(category_span(4), (284., 316.));
        assert_eq!(category_span(5), (320., 384.));
    }
}
