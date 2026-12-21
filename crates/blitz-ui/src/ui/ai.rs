//! Ask AI: the mark beside a selection, the panel at the cursor, and the light around it.
//!
//! Neither Element nor Affect UI has a counterpart. The panel takes Element's menu surface and
//! entrance. The mark, Frost, is drawn for Blitz: a small star in a hexagon of pinpoints that
//! blink in alternating triangles while a model works. See `docs/design-system.md`.

use std::{
    cell::Cell,
    hash::{BuildHasher, Hasher, RandomState},
    rc::Rc,
    time::Instant,
};

use blitz_core::TabId;
use gpui::{
    Anchor, AnyElement, Bounds, BoxShadow, Context, Div, HighlightStyle, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, ParentElement, Pixels, SharedString, Stateful,
    StatefulInteractiveElement, Styled, StyledText, Transformation, Window, anchored, canvas,
    deferred, div, hsla, linear_color_stop, linear_gradient, point, prelude::FluentBuilder, px,
    relative, size,
};

use super::{
    icons::{self, icon},
    tabs,
    theme::{self, Palette, Tween},
};
use crate::{
    Action, Blitz, Text,
    ai::{Ask, State},
};

const WIDTH: f32 = 440.;
/// Room the panel needs below the line before it opens above it instead.
const ROOM: f32 = 210.;
const EDGE: f32 = 8.;
/// One round of the thinking shimmer, in milliseconds.
const ROUND: f32 = 1620.;
/// Seconds a highlight takes to cross the panel while a model works.
const SHEEN: f32 = 3.4;
/// Seconds the shimmer takes to cross the thinking label, with the pause after it.
const SWEEP: f32 = 1.9;
/// How strong the light is, and how fast it moves, while nothing is being worked on.
const CALM: f32 = 0.36;
const CALM_SPEED: f32 = 0.22;
const FOOTER: f32 = 30.;
/// The bubble around Frost that the panel grows from: as wide and high as the question row.
const BUBBLE: f32 = 38.;
/// Until the springs of an opening are at rest, in seconds.
const SETTLE: f32 = 1.2;
/// Fading in, closing and changing height, in milliseconds.
const OPEN: u64 = 180;
const CLOSE: u64 = 220;
const RESIZE: u64 = 360;

/// Frost's layers: two triangles of pinpoints and the star, with the delay and scale of each.
const LAYERS: [(&[u8], f32, f32); 3] = [
    (icons::FROST_A, 0., 0.88),
    (icons::FROST_B, 610., 1.09),
    (icons::FROST_STAR, 290., 1.26),
];

#[derive(Default)]
pub struct AskState {
    /// How far the mark beside a selection has opened.
    pill: Option<Tween>,
    hovered: bool,
    panel: Panel,
}

/// The motion of one opening of the panel.
#[derive(Default)]
struct Panel {
    /// When the panel it belongs to opened.
    opened: Option<Instant>,
    /// From 0, gone, to 1, open.
    open: Option<Tween>,
    /// The height above the footer, following what was measured last.
    height: Option<Tween>,
    measured: Rc<Cell<f32>>,
    light: Option<Tween>,
    /// Where the light is in its drift. It advances by frame, so its speed can change smoothly.
    drift: f32,
    drawn: Option<Instant>,
}

impl Panel {
    fn new(opened: Instant) -> Self {
        Self {
            opened: Some(opened),
            open: Some(Tween::at(0.)),
            // Somewhere else in the pattern each time.
            drift: (RandomState::new().build_hasher().finish() % 10_000) as f32 / 10.,
            ..Self::default()
        }
    }

    fn advance(&mut self, strength: f32, now: Instant) {
        // After a pause the light goes on from where it stopped.
        let passed = self
            .drawn
            .replace(now)
            .map_or(0., |drawn| {
                now.saturating_duration_since(drawn).as_secs_f32()
            })
            .min(0.1);
        let lively = (strength - CALM) / (1. - CALM);
        self.drift += passed * (CALM_SPEED + (1. - CALM_SPEED) * lively);
    }
}

/// How Frost looks: awake from 0 to 1, or shimmering since an instant.
enum Frost {
    Awake(f32),
    Thinking(Instant),
    /// Settling since an answer arrived.
    Settling(Instant),
}

/// How far a layer is from rest during the shimmer, from 0 to 1 and back, then a pause.
fn shimmer(elapsed_ms: f32, delay: f32) -> f32 {
    if elapsed_ms < delay {
        return 0.;
    }
    let t = ((elapsed_ms - delay) % ROUND) / ROUND;
    let ease = |t| theme::bezier((0.45, 0., 0.55, 1.), t);
    if t < 0.26 {
        ease(t / 0.26)
    } else if t < 0.54 {
        1. - ease((t - 0.26) / 0.28)
    } else {
        0.
    }
}

fn frost(p: Palette, look: Frost, now: Instant, reduced: bool) -> Div {
    let mut mark = div().relative().flex_none().size(px(icons::SIZE));
    for (index, (data, delay, pose)) in LAYERS.into_iter().enumerate() {
        let (amount, color) = match look {
            Frost::Awake(amount) => (amount, theme::mix(p.accent(), p.muted(), amount)),
            // Still, the layers keep three strengths so the state does not look like rest.
            Frost::Thinking(_) if reduced => (1., p.accent().opacity([0.4, 0.7, 1.][index])),
            Frost::Thinking(since) => {
                let elapsed = now.saturating_duration_since(since).as_secs_f32() * 1000.;
                let amount = shimmer(elapsed, delay);
                (amount, p.accent().opacity(1. - 0.82 * amount))
            }
            Frost::Settling(since) => {
                let t = theme::progress(since, theme::SLOW, now, reduced);
                let eased = theme::bezier(theme::EASE_MOVE, t);
                let color = if index == 2 { p.fg() } else { p.accent() };
                (1. - eased, color.opacity(0.45 + 0.55 * eased))
            }
        };
        let scale = 1. + (pose - 1.) * amount;
        mark = mark.child(
            icon(data, icons::SIZE, color)
                .absolute()
                .inset_0()
                .with_transformation(Transformation::scale(size(scale, scale))),
        );
    }
    mark
}

/// The light's two colors. They stay the same in every theme, as the mark of a model at work.
fn blue() -> Hsla {
    hsla(0.611, 0.95, 0.66, 1.)
}

fn violet() -> Hsla {
    hsla(0.742, 0.9, 0.7, 1.)
}

/// Retarget from the current brightness even for a fast response or a retry.
fn strength(light: &mut Option<Tween>, thinking: bool, now: Instant, reduced: bool) -> f32 {
    let target = if thinking { 1. } else { CALM };
    let tween = light.get_or_insert_with(|| Tween::at(CALM));
    if reduced {
        *tween = Tween::at(target);
    }
    tween.retarget(target, 3 * theme::SLOW, theme::EASE_MOVE, now, reduced);
    tween.value(now)
}

/// Blue and violet on opposite sides of an element, turned by an angle.
fn halo(angle: f32, reach: f32, alpha: f32) -> Vec<BoxShadow> {
    [(blue(), 1.), (violet(), -1.)]
        .into_iter()
        .map(|(color, side)| BoxShadow {
            color: color.opacity(alpha),
            offset: point(
                px(side * angle.cos() * reach * 0.4),
                px(side * angle.sin() * reach * 0.25),
            ),
            blur_radius: px(reach),
            spread_radius: px(0.),
            inset: false,
        })
        .collect()
}

/// A damped spring from 0 to 1, released at 0 seconds. Below a damping of 1 it overshoots.
fn spring(seconds: f32, speed: f32, damping: f32) -> f32 {
    let t = seconds.max(0.);
    let swing = speed * (1. - damping * damping).sqrt();
    1. - (-damping * speed * t).exp()
        * ((swing * t).cos() + damping * speed / swing * (swing * t).sin())
}

/// The parts of an opening, each from 0 to 1 and a beat behind the one before.
struct Entrance {
    width: f32,
    /// How far the footer and everything below the question have come out.
    drop: f32,
    text: f32,
    footer: f32,
    /// Extra light that flares up and dies down.
    bloom: f32,
}

fn entrance(seconds: f32) -> Entrance {
    let follow = |delay: f32| theme::bezier(theme::EASE, (seconds - delay) / 0.32);
    let flare = seconds.max(0.) / 0.2;
    Entrance {
        width: spring(seconds, 17., 0.76),
        drop: spring(seconds - 0.07, 16., 0.66),
        text: follow(0.07),
        footer: follow(0.16),
        bloom: flare * (1. - flare).exp(),
    }
}

/// A smooth organic path between -1 and 1 using mutually irrational frequencies with slow
/// phase modulation so blob trajectories curve continuously instead of repeating linearly.
fn wander(drift: f32, track: f32) -> f32 {
    let t = drift * 0.58;
    let warp = 0.42 * (t * 0.271 + track * 3.1).sin();
    let p = t + warp;
    0.46 * (p * 0.731 + track * 1.7).sin()
        + 0.34 * (p * 1.387 + track * 2.9 + 0.35 * (t * 0.517 + track).cos()).cos()
        + 0.20 * (p * 2.113 + track * 4.3).sin()
}

/// A fixed random number from 0 to 1 for one highlight.
fn chance(pass: f32, track: f32) -> f32 {
    ((pass * 12.9898 + track * 78.233).sin() * 43_758.547).rem_euclid(1.)
}

/// A highlight's curved position across the panel, width and strength. Every pass picks a
/// different ease curve, arc and direction, fading in and out so transitions stay seamless.
fn sheen(drift: f32, track: f32) -> (f32, f32, f32, f32) {
    let passes = drift / (SHEEN * (1. + 0.29 * track)) + 0.47 * track;
    let (pass, t) = (passes.floor(), passes.fract());
    let eased = t * t * (3. - 2. * t);
    let fade = (t.min(1. - t) * 2.8).min(1.);
    let x = 1.44 * eased - 0.22;
    let base_y = -0.1 + 1.2 * chance(pass, track + 1.);
    let arc = (chance(pass, track + 4.) - 0.5) * 0.7;
    let y = base_y + arc * (std::f32::consts::PI * t).sin();
    (
        if chance(pass, track) < 0.35 {
            1. - x
        } else {
            x
        },
        y,
        84. + 108. * chance(pass, track + 2.),
        fade * fade * (3. - 2. * fade) * (0.4 + 0.55 * chance(pass, track + 3.)),
    )
}

/// The light inside the panel: three breathing clouds on curved paths, plus drifting sheens.
fn clouds(drift: f32, strength: f32) -> Div {
    let cloud = |color: Hsla, x: f32, y: f32, width: f32, height: f32, blur: f32| {
        div()
            .absolute()
            .left(relative(x))
            .ml(px(-width / 2.))
            .top(relative(y))
            .mt(px(-height / 2.))
            .w(px(width))
            .h(px(height))
            .rounded_full()
            .shadow(vec![BoxShadow {
                color,
                offset: point(px(0.), px(0.)),
                blur_radius: px(blur),
                spread_radius: px(0.),
                inset: false,
            }])
    };
    let highlight = |hue: f32, track: f32| {
        let (x, y, width, fade) = sheen(drift, track);
        let alpha = 0.28 * fade * strength * strength;
        cloud(
            hsla(hue, 0.95, 0.78, alpha),
            x,
            y,
            width,
            48. + 22. * wander(drift, track + 8.),
            46. + 14. * wander(drift, track + 9.),
        )
    };
    let blue_w = 185. + 55. * wander(drift, 11.);
    let blue_h = 54. + 26. * wander(drift, 12.);
    let violet_w = 190. + 58. * wander(drift, 13.);
    let violet_h = 56. + 28. * wander(drift, 14.);
    let mist_w = 150. + 45. * wander(drift, 15.);
    let mist_h = 46. + 22. * wander(drift, 16.);
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .child(cloud(
            blue().opacity((0.34 + 0.12 * wander(drift, 5.)) * strength),
            0.26 + 0.38 * wander(drift, 1.),
            0.42 + 0.56 * wander(drift, 2.),
            blue_w,
            blue_h,
            64. + 16. * wander(drift, 17.),
        ))
        .child(cloud(
            violet().opacity((0.36 + 0.12 * wander(drift, 6.)) * strength),
            0.74 + 0.38 * wander(drift, 3.),
            0.58 + 0.56 * wander(drift, 4.),
            violet_w,
            violet_h,
            66. + 18. * wander(drift, 18.),
        ))
        .child(cloud(
            hsla(
                0.66,
                0.92,
                0.68,
                (0.20 + 0.10 * wander(drift, 19.)) * strength,
            ),
            0.50 + 0.44 * wander(drift, 20.),
            0.50 + 0.52 * wander(drift, 21.),
            mist_w,
            mist_h,
            58. + 16. * wander(drift, 22.),
        ))
        .child(highlight(0.57, 0.))
        .child(highlight(0.74, 1.))
}

/// How bright a letter is while the shimmer crosses the label, by its place from 0 to 1.
fn sweep(elapsed: f32, place: f32) -> f32 {
    let center = (elapsed / SWEEP).fract() * 2. - 0.4;
    let near = (1. - (place - center).abs() / 0.4).max(0.);
    near * near * (3. - 2. * near)
}

/// The thinking label, with a shimmer moving along its letters.
fn thinking_label(p: Palette, label: SharedString, elapsed: f32, reduced: bool) -> Div {
    let label_color = div().text_color(p.muted());
    if reduced {
        return label_color.child(label);
    }
    let length = label.len().max(1) as f32;
    let letters: Vec<_> = label
        .char_indices()
        .map(|(at, c)| {
            let bright = sweep(elapsed, at as f32 / length);
            let style = HighlightStyle {
                color: Some(theme::mix(p.fg(), p.muted(), bright)),
                ..HighlightStyle::default()
            };
            (at..at + c.len_utf8(), style)
        })
        .collect();
    label_color.child(StyledText::new(label).with_highlights(letters))
}

/// The line the panel belongs to: the selection's last row, or the cursor's.
pub fn anchor(app: &Blitz, id: TabId) -> Option<Bounds<Pixels>> {
    let painted = app.ui.cells.borrow().get(&id).copied()?;
    let frame = app.frame();
    let end = app.selection().and_then(|s| s.range()).map(|(_, end)| {
        let last = frame.rows.len().saturating_sub(1);
        (0, end.row.saturating_sub(frame.top()).min(last))
    });
    let (col, row) = end.or(frame.cursor).unwrap_or_default();
    Some(painted.cell_bounds(col, row))
}

fn stop(_: &mut Blitz, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Blitz>) {
    cx.stop_propagation();
}

/// The mark beside a finished selection. It opens into a labeled button under the pointer.
fn pill(app: &mut Blitz, window: &mut Window, cx: &mut Context<Blitz>) -> Option<AnyElement> {
    let visible = app.can_ask()
        && app.ask().is_none()
        && app.menu.is_none()
        && !app.ui.selecting
        && app.selection().is_some_and(|s| s.range().is_some());
    let place = visible
        .then(|| {
            let id = app.strip.active()?;
            let painted = app.ui.cells.borrow().get(&id).copied()?;
            let frame = app.frame();
            let (_, end) = app.selection()?.range()?;
            // Out of view, the selection has no place for it.
            let row = end.row.checked_sub(frame.top())?;
            let width = frame.rows.get(row)?.last().map_or(0, |r| r.col + r.width);
            let col = end.col.min(width.saturating_sub(1));
            Some((painted.cell_bounds(col, row), painted.bounds))
        })
        .flatten();
    let Some((cell, pane)) = place else {
        app.ui.ask = AskState::default();
        return None;
    };
    let p = app.palette();
    let now = Instant::now();
    let reduced = app.ui.reduced.unwrap_or(false);
    let label = app.tr(Text::AskAi);
    let text = window.text_system().shape_line(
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
    let open = f32::from(text.width).ceil() + 14.;
    let state = &mut app.ui.ask;
    let target = if state.hovered { 1. } else { 0. };
    let tween = state.pill.get_or_insert(Tween::at(0.));
    tween.retarget(target, theme::SLOW, theme::EASE_MOVE, now, reduced);
    if tween.running(now) {
        window.request_animation_frame();
    }
    let amount = tween.value(now);
    // A square as tall as a tab while closed, dressed like the selected tab.
    let chip = app.config.settings.ui.tab_height;
    let width = chip + open * amount;
    let left = (f32::from(cell.right()) + 6.).min(f32::from(pane.right()) - 4. - width);
    let top = f32::from(cell.center().y) - chip / 2.;
    Some(
        div()
            .id("ask-selection")
            .absolute()
            .occlude()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(chip))
            .flex()
            .items_center()
            .overflow_hidden()
            .border_1()
            .border_color(p.active_border())
            .pl(px((chip - 2. - icons::SIZE) / 2.))
            .gap(px(6.))
            .rounded(px(p.radius))
            .bg(theme::mix(p.hover(), p.active_bg(), amount))
            .shadow(
                theme::subtle_shadow()
                    .into_iter()
                    .chain(halo(0.6, 12., 0.26 * amount))
                    .collect(),
            )
            .cursor_pointer()
            .text_size(px(p.font_size))
            .line_height(px(16.))
            .whitespace_nowrap()
            .on_hover(cx.listener(|app, inside: &bool, _, cx| {
                app.ui.ask.hovered = *inside;
                cx.notify();
            }))
            // The terminal beneath would drop the selection.
            .on_mouse_down(MouseButton::Left, cx.listener(stop))
            .on_click(cx.listener(|app, _, window, cx| {
                app.dispatch(Action::Ask(None), window, cx);
            }))
            .child(frost(p, Frost::Awake(amount), now, reduced))
            .when(amount > 0., |d| {
                d.child(div().opacity(amount).text_color(p.fg()).child(label))
            })
            .into_any_element(),
    )
}

fn button(p: Palette, id: &'static str, label: SharedString, enter: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(22.))
        .px(px(7.))
        .rounded(px(p.nested_radius()))
        .cursor_pointer()
        .text_color(p.fg())
        .hover(move |d| d.bg(p.active_bg()))
        .child(label)
        .when(enter, |d| d.child(icon(icons::RETURN, 12., p.fg())))
}

/// What goes along with the question.
fn chip(p: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .min_w_0()
        .h(px(20.))
        .px(px(6.))
        .gap(px(4.))
        .rounded(px(p.nested_radius()))
        .bg(p.hover())
        .text_size(px(11.))
        .text_color(p.muted())
}

/// The mark beside the selection or the open panel, above the panes.
pub fn view(app: &mut Blitz, window: &mut Window, cx: &mut Context<Blitz>) -> Option<AnyElement> {
    if app.ask().is_none() {
        // Another pane took focus while the panel was open.
        app.ai.ask = None;
    }
    let p = app.palette();
    let now = Instant::now();
    let reduced = app.ui.reduced.unwrap_or(false);
    let active = app.strip.active();
    let closing = app.ask().is_none();
    let shown = |ask: &&Ask| active == Some(ask.id);
    let Some((opened, thinking)) = app
        .ask()
        .or(app.ai.closing.as_ref().filter(shown))
        .map(|ask| (ask.opened, matches!(ask.state, State::Thinking(_))))
    else {
        app.ai.closing = None;
        app.ui.ask.panel = Panel::default();
        return pill(app, window, cx);
    };
    app.ui.ask.pill = None;
    app.ui.ask.hovered = false;
    let motion = &mut app.ui.ask.panel;
    if motion.opened != Some(opened) {
        *motion = Panel::new(opened);
    }
    let open = motion.open.get_or_insert_with(|| Tween::at(0.));
    // Closing starts from wherever opening got to.
    if closing {
        open.retarget(0., CLOSE, theme::EASE_MOVE, now, reduced);
    } else {
        open.retarget(1., OPEN, theme::EASE, now, reduced);
    }
    let (eased, moving) = (open.value(now), open.running(now));
    if closing && !moving {
        app.ai.closing = None;
        *motion = Panel::default();
        return pill(app, window, cx);
    }
    let measured = motion.measured.clone();
    if measured.get() > 0. {
        motion
            .height
            .get_or_insert_with(|| Tween::at(measured.get()))
            .retarget(measured.get(), RESIZE, theme::EASE, now, reduced);
    }
    let resizing = motion.height.as_ref().is_some_and(|h| h.running(now));
    let height = motion.height.as_ref().map(|h| h.value(now));
    let strength = strength(&mut motion.light, thinking, now, reduced);
    if !reduced {
        motion.advance(strength, now);
    }
    let drift = motion.drift;
    let since = if reduced {
        f32::INFINITY
    } else {
        now.saturating_duration_since(opened).as_secs_f32()
    };
    let enter = if since < SETTLE {
        entrance(since)
    } else {
        Entrance {
            width: 1.,
            drop: 1.,
            text: 1.,
            footer: 1.,
            bloom: 0.,
        }
    };
    let strength = (strength + 0.4 * enter.bloom).min(1.);
    let mono = app.fonts.terminal(&app.config.settings)[0].clone();
    let source = app.ai_source();
    let field = tabs::ask_field(app, cx);
    let ask = app.ask().or(app.ai.closing.as_ref())?;

    let look = match ask.state {
        State::Idle | State::Failed(_) => Frost::Awake(1.),
        State::Thinking(_) => Frost::Thinking(ask.changed),
        State::Answered(..) => Frost::Settling(ask.changed),
    };
    let settling = theme::progress(ask.changed, 3 * theme::SLOW, now, reduced) < 1.;
    // The light moves as long as the panel is in use, but not behind another window.
    if moving || resizing || settling || since < SETTLE || (!reduced && window.is_window_active()) {
        window.request_animation_frame();
    }

    let viewport = window.viewport_size();
    let below = ask.anchor.bottom() + px(ROOM) <= viewport.height
        || ask.anchor.top() < viewport.height / 2.;
    let width = (f32::from(viewport.width) - 2. * EDGE).min(WIDTH);

    let placeholder = app.tr(if ask.output.is_some() {
        Text::AiAskSelection
    } else {
        Text::AiAskPrompt
    });
    let question = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(38.))
        .px(px(10.))
        .child(frost(p, look, now, reduced))
        .child(
            div()
                .relative()
                .left(px(-8. * (1. - enter.text)))
                .opacity(enter.text)
                .flex_1()
                .min_w_0()
                .h(px(16.))
                .overflow_hidden()
                .when(ask.query.text.is_empty(), |d| {
                    d.child(div().pl(px(2.)).text_color(p.muted()).child(placeholder))
                })
                // On the way out, the question is a picture of the field.
                .when(closing, |d| {
                    d.child(
                        div()
                            .whitespace_nowrap()
                            .text_color(p.fg())
                            .child(ask.query.text.clone()),
                    )
                })
                .children(field),
        );

    let lines = ask.output.as_ref().map(|output| output.lines().count());
    let typed = ask.line.as_ref().filter(|line| !line.trim().is_empty());
    let context = (lines.is_some() || typed.is_some()).then(|| {
        div()
            .flex()
            .gap(px(6.))
            .px(px(10.))
            .pb(px(8.))
            .children(lines.map(|count| {
                let count = count.to_string();
                chip(p)
                    .flex_none()
                    .child(app.format(Text::AiSelectionLines, &[("count", &count)]))
                    .child(
                        div()
                            .id("drop-output")
                            .cursor_pointer()
                            .child(icon(icons::CLOSE, 11., p.muted()))
                            .on_click(cx.listener(|app, _, _, cx| {
                                if let Some(ask) = &mut app.ai.ask {
                                    ask.output = None;
                                    cx.notify();
                                }
                            })),
                    )
            }))
            .children(typed.map(|line| {
                chip(p).font_family(mono.clone()).child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(line.trim().to_owned()),
                )
            }))
    });

    let divider = theme::mix(blue(), violet(), 0.5).opacity(0.18);
    let failed = matches!(ask.state, State::Failed(_));
    let body = match &ask.state {
        State::Idle => None,
        State::Thinking(_) => Some(
            thinking_label(
                p,
                app.ai_progress(cx),
                now.saturating_duration_since(ask.changed).as_secs_f32(),
                reduced,
            )
            .into_any_element(),
        ),
        State::Failed(message) => Some(
            div()
                .text_color(p.danger_text())
                .child(message.clone())
                .into_any_element(),
        ),
        State::Answered(answer, _) => {
            let setting_rows: Vec<(String, Option<String>, String)> = answer
                .settings
                .iter()
                .map(|c| (c.key.clone(), app.setting_value(&c.key), c.value.clone()))
                .collect();
            Some(
                div()
                    .id("answer")
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .when(!answer.command.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_none()
                                .font_family(mono.clone())
                                .text_color(p.term_fg())
                                .child(answer.command.clone()),
                        )
                    })
                    .when(!setting_rows.is_empty(), |d| {
                        d.child(div().flex_none().flex().flex_col().gap(px(4.)).children(
                            setting_rows.into_iter().map(|(key, current, next)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .px(px(6.))
                                    .py(px(4.))
                                    .rounded(px(p.nested_radius()))
                                    .bg(p.hover())
                                    .text_size(px(11.))
                                    .child(
                                        div()
                                            .flex_none()
                                            .font_family(mono.clone())
                                            .text_color(p.fg())
                                            .child(key),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .font_family(mono.clone())
                                            .when_some(current, |d, cur| {
                                                d.child(
                                                    div()
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .text_color(p.muted())
                                                        .child(cur),
                                                )
                                                .child(div().text_color(p.muted()).child("->"))
                                            })
                                            .child(
                                                div()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_ellipsis()
                                                    .text_color(p.accent())
                                                    .child(next),
                                            ),
                                    )
                            }),
                        ))
                    })
                    .when(!answer.explanation.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_none()
                                .text_color(p.muted())
                                .child(answer.explanation.clone()),
                        )
                    })
                    .into_any_element(),
            )
        }
    };
    let body = body.map(|body| {
        div()
            .px(px(10.))
            .pt(px(1.))
            .pb(px(11.))
            .opacity(theme::bezier(
                theme::EASE_MOVE,
                theme::progress(ask.changed, RESIZE, now, reduced),
            ))
            .child(body)
            .children(ask.notice.map(|notice| {
                div()
                    .pt(px(6.))
                    .text_color(p.warning())
                    .child(app.tr(notice))
            }))
    });

    let ready = ask.ready();
    let has_command = matches!(&ask.state, State::Answered(a, _) if !a.command.is_empty());
    let has_settings = matches!(&ask.state, State::Answered(a, _) if !a.settings.is_empty());
    let inserts = matches!(&ask.state, State::Answered(_, Some(_)));
    let copy = button(
        p,
        "copy-answer",
        app.tr(Text::Copy),
        ready && !inserts && !has_settings,
    )
    .on_click(cx.listener(|app, _, _, cx| app.copy_answer(cx)));
    let apply = button(
        p,
        "apply-settings",
        app.tr(Text::AiApply),
        ready && !inserts,
    )
    .on_click(cx.listener(|app, _, _, cx| app.apply_ai_settings(cx)));
    let insert = button(p, "insert-answer", app.tr(Text::AiInsert), ready)
        .on_click(cx.listener(|app, _, _, cx| app.take_answer(cx)));
    let submit = button(p, "submit-question", app.tr(Text::AiAsk), true)
        .on_click(cx.listener(|app, _, _, cx| app.accept_ask(cx)));
    let settings = button(p, "ask-settings", app.tr(Text::Settings), false)
        .on_click(cx.listener(|app, _, window, cx| app.open_ai_settings(window, cx)));

    let footer = div()
        .flex()
        .items_center()
        .gap(px(2.))
        .absolute()
        .bottom(px(FOOTER * (enter.drop - 1.)))
        .left_0()
        .w(px(width - 2.))
        .opacity(enter.footer)
        .h(px(FOOTER))
        .pl(px(10.))
        .pr(px(4.))
        .border_t_1()
        .border_color(divider)
        .text_size(px(11.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(p.muted())
                .child(source),
        )
        .when(failed, |d| d.child(settings))
        .when(has_command, |d| d.child(copy))
        .when(has_settings, |d| d.child(apply))
        .when(inserts, |d| d.child(insert))
        .when(!ready && !thinking, |d| d.child(submit));

    let angle = std::f32::consts::PI * wander(drift, 7.);
    // Opacity applies to each layer, so a fading panel would show the edge through its middle.
    let glow = eased * eased * eased;
    let edge = |color| theme::mix(color, p.border(), 0.66 * strength).opacity(glow);

    let measure = canvas(
        move |bounds, window, _| {
            let height = f32::from(bounds.size.height);
            if (measured.replace(height) - height).abs() > 0.01 {
                window.request_animation_frame();
            }
        },
        |_, (), _, _| (),
    )
    .absolute()
    .size_full();

    let x = ask.anchor.left();
    let (corner, y, shift) = if below {
        (Anchor::TopLeft, ask.anchor.bottom() + px(4.), -8.)
    } else {
        (Anchor::BottomLeft, ask.anchor.top() - px(4.), 8.)
    };
    // The edge is the gradient behind the content, showing one pixel around it.
    let panel = div()
        .id("ask")
        .relative()
        .top(px((1. - eased * enter.drop) * shift))
        // The first frame only measures.
        .opacity(if height.is_some() { eased } else { 0. })
        .w(px(BUBBLE + (width - BUBBLE) * enter.width))
        .p(px(1.))
        .rounded(px(p.panel_radius()))
        .bg(linear_gradient(
            90. + 70. * wander(drift, 8.),
            linear_color_stop(edge(blue()), 0.),
            linear_color_stop(edge(violet()), 1.),
        ))
        .shadow(
            theme::menu_shadow()
                .into_iter()
                .chain(theme::panel_shadow())
                .map(|shadow| BoxShadow {
                    color: shadow.color.opacity(glow),
                    ..shadow
                })
                .chain(halo(angle, 15., 0.08 * strength * glow))
                .collect(),
        )
        .font_family(theme::UI_FONT)
        .text_size(px(p.font_size))
        .line_height(px(16.))
        .when(!closing, |d| {
            d.occlude()
                .on_mouse_down_out(cx.listener(|app, _: &MouseDownEvent, window, cx| {
                    app.close_ask(window, cx);
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(stop))
                .on_mouse_down(MouseButton::Right, cx.listener(stop))
                .on_mouse_down(MouseButton::Middle, cx.listener(stop))
        })
        .child(
            div()
                .relative()
                // The footer rides on the lower edge.
                .h(px((BUBBLE
                    + (height.unwrap_or(BUBBLE) - BUBBLE + FOOTER)
                        * enter.drop)
                    * (0.8 + 0.2 * eased)))
                .overflow_hidden()
                .rounded(px((p.panel_radius() - 1.).max(0.)))
                .bg(p.background())
                .child(clouds(drift, strength))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .bottom(px(FOOTER * enter.drop))
                        .overflow_hidden()
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                // Laid out at full width, so nothing reflows while the panel grows.
                                .w(px(width - 2.))
                                .child(question)
                                .children(context)
                                .children(body)
                                .child(measure),
                        ),
                )
                .child(footer),
        );
    Some(
        deferred(
            anchored()
                .anchor(corner)
                .position(point(x, y))
                .snap_to_window_with_margin(px(EDGE))
                .child(panel),
        )
        .with_priority(1)
        .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shimmer_returns_to_rest_and_staggers_its_layers() {
        assert_eq!(shimmer(100., 290.), 0.);
        assert!((shimmer(0.26 * ROUND, 0.) - 1.).abs() < 0.01);
        assert_eq!(shimmer(0.6 * ROUND, 0.), 0.);
        assert!((shimmer(ROUND * 1.26, 0.) - 1.).abs() < 0.01);
        assert!(shimmer(400., 0.) > 0.9 && shimmer(400., 610.) == 0.);
    }

    #[test]
    fn the_panel_springs_open_a_little_too_far_and_settles() {
        let start = entrance(0.);
        assert_eq!((start.width, start.drop, start.bloom), (0., 0., 0.));
        let frames: Vec<_> = (0..1200).map(|ms| entrance(ms as f32 / 1000.)).collect();
        for part in [|e: &Entrance| e.width, |e: &Entrance| e.drop] {
            let most = frames.iter().map(part).fold(0., f32::max);
            assert!(most > 1.01 && most < 1.08, "{most}");
        }
        // The hand-over to the resting state does not show.
        let end = entrance(SETTLE);
        assert!((end.width - 1.).abs() < 1e-3 && (end.drop - 1.).abs() < 1e-3);
        assert!(end.text == 1. && end.footer == 1. && end.bloom < 0.05);
    }

    #[test]
    fn highlights_change_route_only_while_invisible() {
        for track in [0., 1.] {
            let mut last = sheen(0., track);
            for step in 1..20_000 {
                let next = sheen(step as f32 * 0.004, track);
                if (next.0 - last.0).abs() > 0.05 || (next.2 - last.2).abs() > 0.01 {
                    assert!(last.3 < 0.01 && next.3 < 0.01, "{last:?} {next:?}");
                }
                last = next;
            }
        }
    }

    #[test]
    fn the_light_wanders_in_bounds_and_slows_down_when_calm() {
        assert!((0..5000).all(|i| wander(i as f32 * 0.1, 3.).abs() <= 1.));
        let now = Instant::now();
        let later = now + std::time::Duration::from_millis(50);
        let moved = |strength| {
            let mut panel = Panel::default();
            panel.advance(strength, now);
            panel.advance(strength, later);
            panel.drift
        };
        assert!((moved(1.) - 0.05).abs() < 1e-4);
        assert!((moved(CALM) - 0.05 * CALM_SPEED).abs() < 1e-4);
    }

    #[test]
    fn the_label_shimmer_starts_and_ends_off_the_label() {
        assert_eq!(sweep(0., 0.), 0.);
        assert!(sweep(0.45 * SWEEP, 0.5) > 0.99);
        assert_eq!(sweep(0.999 * SWEEP, 1.), 0.);
    }

    #[test]
    fn fast_answers_retarget_the_light_without_a_flash() {
        let now = Instant::now();
        let mut light = None;
        assert_eq!(strength(&mut light, true, now, false), CALM);
        let reply = now + std::time::Duration::from_millis(100);
        let level = strength(&mut light, true, reply, false);
        assert!(level > CALM && level < 1.);
        assert_eq!(strength(&mut light, false, reply, false), level);
        assert_eq!(strength(&mut light, false, reply, true), CALM);
    }
}
