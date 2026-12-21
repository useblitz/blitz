//! Onboarding's own parts: the welcome page over its pixel art, each step's heading and
//! actions, the terminal preview, and the shortcuts shown while downloads finish. The rows of
//! a step are the Settings form's, in `settings`.

use std::time::{Duration, Instant};

use super::{
    pixels::{self, Colors, Scene},
    settings::{button, control, title},
    theme::mix,
};
use crate::{
    Blitz,
    i18n::Text,
    settings::{Field, STEPS, Target},
};
use gpui::{
    AnyElement, Context, Div, Hsla, IntoElement, ParentElement, SharedString, Stateful, Styled,
    Window, div, prelude::FluentBuilder, px,
};
/// How often the art redraws, about 30 times a second: smooth enough for chunky pixels.
const FRAME: Duration = Duration::from_millis(33);
/// Below this window height the pages drop their secondary lines.
const SHORT: f32 = 500.;

/// What onboarding's art remembers between frames.
#[derive(Default)]
pub(super) struct State {
    since: Option<Instant>,
    ticking: bool,
}

/// Redraws after one frame's time, for as long as the art keeps asking.
fn tick(app: &mut Blitz, cx: &mut Context<Blitz>) {
    if app.ui.onboarding.ticking {
        return;
    }
    app.ui.onboarding.ticking = true;
    cx.spawn(async move |view, cx| {
        cx.background_executor().timer(FRAME).await;
        let _ = view.update(cx, |app, cx| {
            app.ui.onboarding.ticking = false;
            cx.notify();
        });
    })
    .detach();
}

/// The animated scene, filling the room left to it.
fn art(app: &mut Blitz, cx: &mut Context<Blitz>) -> Div {
    let colors = Colors::on(app.palette().background());
    let still = app.ui.reduced.unwrap_or(false);
    if !still {
        tick(app, cx);
    }
    let since = *app.ui.onboarding.since.get_or_insert_with(Instant::now);
    let scene = Scene {
        colors,
        time: since.elapsed().as_secs_f32(),
        still,
    };
    div()
        .flex_1()
        .w_full()
        .min_h_0()
        .overflow_hidden()
        .child(pixels::scene(scene).size_full())
}

/// A button of onboarding's navigation, dressed like the settings' other buttons; the one
/// that moves forward takes the accent.
fn action(app: &Blitz, target: Target, forward: bool, cx: &mut Context<Blitz>) -> Stateful<Div> {
    let p = app.palette();
    button(app, target, cx)
        .px(px(10.))
        .border_1()
        .border_color(if forward { p.accent() } else { p.border() })
        .text_color(if forward { p.accent() } else { p.fg() })
}

/// The first page: the scene, the name, and one button to go on.
pub(super) fn welcome(app: &mut Blitz, window: &mut Window, cx: &mut Context<Blitz>) -> AnyElement {
    let p = app.palette();
    let short = window.viewport_size().height < px(SHORT);
    let problem: Option<SharedString> = app
        .settings
        .error
        .clone()
        .or_else(|| app.settings.preparation_error.clone())
        .or_else(|| app.config_error())
        .map(Into::into);
    let language = app.settings.value(Field::Language, &app.config.settings);
    let copy = div()
        .flex_none()
        .flex()
        .flex_col()
        .items_center()
        .w_full()
        .px(px(16.))
        // Well clear of the art.
        .pt(px(if short { 16. } else { 56. }))
        .pb(px(if short { 8. } else { 24. }))
        .child(title(app.tr(STEPS[0].title)))
        .child(
            div()
                .mt(px(4.))
                .max_w(px(560.))
                .text_center()
                .text_color(p.muted())
                .child(app.tr(STEPS[0].about)),
        )
        .when_some(problem, |d, problem| {
            d.child(
                div()
                    .mt(px(8.))
                    .max_w(px(440.))
                    .text_center()
                    .text_color(p.warning())
                    .child(problem),
            )
        })
        .child(
            div()
                .mt(px(if short { 10. } else { 20. }))
                .flex()
                .flex_wrap()
                .justify_center()
                .items_center()
                .gap(px(10.))
                .child(action(app, Target::Next, true, cx).child(app.tr(Text::SetupStart)))
                .child(action(app, Target::Defaults, false, cx).child(app.tr(Text::SetupDefaults))),
        )
        .child(
            div()
                .mt(px(if short { 8. } else { 18. }))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .text_color(p.muted())
                        .child(app.tr(Text::LanguageTitle)),
                )
                .child(div().text_color(p.fg()).child(control(
                    app,
                    Field::Language,
                    &language,
                    cx,
                ))),
        );
    div()
        .flex()
        .flex_1()
        .flex_col()
        .min_h_0()
        .min_w_0()
        .overflow_hidden()
        .text_size(px(p.font_size))
        .line_height(px(16.))
        .child(art(app, cx))
        .child(copy)
        .into_any_element()
}

/// A later step's heading and the line under it.
pub(super) fn header(app: &Blitz, step: usize, window: &Window) -> Div {
    let p = app.palette();
    let short = window.viewport_size().height < px(SHORT);
    // Spaced as the Settings heading is.
    div().flex_none().child(
        div()
            .px(px(8.))
            .pt(px(if short { 4. } else { 22. }))
            .pb(px(if short { 4. } else { 14. }))
            .child(title(app.tr(STEPS[step].title)))
            .when(!short, |d| {
                d.child(div().text_color(p.muted()).child(app.tr(STEPS[step].about)))
            }),
    )
}
/// Back, the step's place among all of them, and on.
pub(super) fn actions(app: &Blitz, step: usize, cx: &mut Context<Blitz>) -> Div {
    let p = app.palette();
    // Gallery dots, rounded like the other controls, the current page's stretched.
    let dots = div()
        .flex()
        .flex_none()
        .gap(px(6.))
        .children((0..STEPS.len()).map(|i| {
            div()
                .h(px(6.))
                .w(px(if i == step { 16. } else { 6. }))
                .rounded(px(p.radius.min(3.)))
                .bg(if i == step {
                    p.fg()
                } else {
                    mix(p.muted(), p.background(), 0.55)
                })
        }));
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        // In line with the rows above.
        .px(px(8.))
        .py(px(12.))
        .child(
            div()
                .flex()
                .flex_1()
                .child(action(app, Target::Back, false, cx).child(app.tr(Text::SetupBack))),
        )
        .child(dots)
        .child(
            div()
                .flex()
                .flex_1()
                .justify_end()
                .gap(px(6.))
                .when(!app.gated(), |d| {
                    d.child(action(app, Target::Skip, false, cx).child(app.tr(Text::SetupSkip)))
                })
                .child(action(app, Target::Next, true, cx).child(app.tr(
                    if step + 1 == STEPS.len() {
                        Text::SetupDone
                    } else {
                        Text::SetupNext
                    },
                ))),
        )
}

/// A few lines of a terminal in the chosen theme, font and size.
pub(super) fn preview(app: &Blitz) -> Div {
    let p = app.palette();
    let ansi = p.ansi().map(|c| Hsla::from(gpui::rgb(c.0)));
    let settings = &app.config.settings;
    // Geist Mono stands in while the chosen font downloads.
    let (family, _) = app
        .fonts
        .specimen(&app.settings.value(Field::Font, settings));
    let size = app
        .settings
        .value(Field::Size, settings)
        .parse()
        .unwrap_or(settings.terminal.font_size)
        .min(20.);
    let fg = p.term_fg();
    let prompt = [("~/code/blitz ", ansi[4]), ("❯ ", ansi[2])];
    let line = |spans: &[(&'static str, Hsla)]| {
        div().flex().whitespace_nowrap().children(
            spans
                .iter()
                .map(|&(text, color)| div().flex_none().text_color(color).child(text)),
        )
    };
    div().flex_none().px(px(8.)).pb(px(10.)).child(
        div()
            .overflow_hidden()
            .px(px(12.))
            .py(px(10.))
            .rounded(px(p.panel_radius()))
            .border_1()
            .border_color(p.border())
            .font_family(family)
            .text_size(px(size))
            .line_height(px((size * settings.terminal.line_height).round()))
            .child(line(&[prompt[0], prompt[1], ("cargo test", fg)]))
            .child(line(&[("   Compiling ", ansi[10]), ("blitz", fg)]))
            .child(line(&[
                ("test ", fg),
                ("tabs::restore ", ansi[6]),
                ("... ", fg),
                ("ok", ansi[2]),
            ]))
            .child(line(&[
                ("warning", ansi[3]),
                (": unused ", fg),
                ("`coffee`", ansi[5]),
            ]))
            .child(
                line(&[prompt[0], prompt[1]]).child(
                    div()
                        .flex_none()
                        .w(px((size * 0.6).round()))
                        .h(px((size * 1.2).round()))
                        .bg(p.cursor()),
                ),
            ),
    )
}

/// A few shortcuts worth knowing, shown under the download track.
pub(super) fn shortcuts(app: &Blitz, window: &Window) -> Div {
    let p = app.palette();
    if window.viewport_size().height < px(SHORT) {
        return div();
    }
    let mac = cfg!(target_os = "macos");
    let keys = |other: &'static str, on_mac: &'static str| if mac { on_mac } else { other };
    let shortcuts = [
        (keys("Ctrl+Shift+T", "Cmd+T"), Text::NewTab),
        (keys("Alt+Shift+D", "Cmd+D"), Text::SplitRight),
        (keys("Ctrl+Shift+P", "Cmd+Shift+P"), Text::CommandBar),
        (keys("Ctrl+F", "Cmd+F"), Text::FindOutput),
        (keys("Ctrl+,", "Cmd+,"), Text::Settings),
    ];
    div()
        .mt(px(32.))
        .flex()
        .flex_col()
        .items_center()
        .text_size(px(p.font_size))
        .line_height(px(16.))
        .child(
            div()
                .text_size(px(11.))
                .text_color(p.muted())
                .child(app.tr(Text::SetupShortcuts)),
        )
        .child(
            div()
                .mt(px(10.))
                .max_w(px(500.))
                .flex()
                .flex_wrap()
                .justify_center()
                .gap_x(px(18.))
                .gap_y(px(8.))
                .children(shortcuts.map(|(keys, label)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .px(px(6.))
                                .rounded(px(p.radius.min(4.)))
                                .border_1()
                                .border_color(p.border())
                                .text_size(px(11.))
                                .text_color(p.fg())
                                .child(keys),
                        )
                        .child(div().text_color(p.muted()).child(app.tr(label)))
                })),
        )
}
