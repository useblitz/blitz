//! One striped progress hairline along the bottom edge of the ribbon, paired with a compact
//! trailing label. When sizes are known, the hairline fills left-to-right; when mixed with
//! indeterminate transfers, a softer full-width stripe runs behind the known progress.
use super::{
    icons::{self, icon},
    tabs::{TAB_LINE_HEIGHT, TabMetrics},
    theme::Palette,
};
use crate::{
    Blitz, Text,
    builtin::{Builtin, Phase},
};
use blitz_settings::AiMode;
use gpui::{
    AnyElement, Bounds, IntoElement, ParentElement, PathBuilder, Pixels, Point, SharedString,
    Styled, Window, canvas, div, point, prelude::FluentBuilder, px,
};
use std::time::{Duration, Instant};

/// The onboarding track has its label outside the fill.
const GATE_HEIGHT: f32 = 6.;
/// Half the ribbon and a little more, so the gate reads as centered in the window.
const GATE_LIFT: f32 = 40.;
/// The distance between two stripes, and the width of one.
const PERIOD: f32 = 8.;
const STRIPE: f32 = 4.;
/// How fast the stripes travel, in pixels per second.
const SPEED: f32 = 16.;
/// The room between the ribbon's compact status label and what follows it.
pub(super) const RIBBON_GAP: f32 = 4.;
/// Height of the compact hairline label, matching `settings_warning` and `update_ready`.
const CONTROL_HEIGHT: f32 = 26.;
/// Height of the full-width hairline track along the bottom edge of the ribbon.
const HAIRLINE_HEIGHT: f32 = 2.;
/// Checking a cached file takes a moment too; only longer work shows.
const DELAY: Duration = Duration::from_millis(400);
/// Straight pieces per rounded corner, enough for a smooth edge at the largest radius.
const ARC_STEPS: usize = 6;

/// One thing being fetched.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Download {
    pub label: SharedString,
    /// The share done, when the size is known.
    pub progress: Option<f32>,
}

/// Everything being fetched for this window: fonts, managed shells, plugin tools, the built-in
/// model and an update of Blitz itself.
fn current(app: &Blitz, cx: &gpui::App) -> Vec<Download> {
    let mut downloads = Vec::new();
    let mut names: Vec<String> = app
        .fonts
        .downloading()
        .into_iter()
        .map(|name| name.to_string())
        .collect();
    names.extend(app.installing.iter().map(|(_, name)| name.clone()));
    names.extend(app.tool_downloads.iter().cloned());
    downloads.extend(names.into_iter().map(|name| Download {
        label: name.into(),
        progress: None,
    }));
    if let Some((name, done, total)) = app.builtin_download(cx) {
        downloads.push(Download {
            label: name.into(),
            progress: share(done, total),
        });
    }
    if let Some((version, done, total)) = cx.global::<crate::update::Updater>().downloading() {
        downloads.push(Download {
            label: format!("Blitz {version}").into(),
            progress: share(done, total),
        });
    }
    downloads
}

fn label(app: &Blitz, names: &str) -> SharedString {
    app.format(crate::Text::Downloading, &[("names", names)])
        .into()
}

fn share(done: u64, total: u64) -> Option<f32> {
    (total > 0).then(|| (done as f32 / total as f32).clamp(0., 1.))
}

/// Advances the animation clock and returns the active transfers and stripe shift once the
/// delay has passed.
fn active_state(
    app: &mut Blitz,
    window: &mut Window,
    cx: &gpui::App,
) -> Option<(Vec<Download>, f32)> {
    let downloads = current(app, cx);
    let now = Instant::now();
    if downloads.is_empty() {
        app.ui.downloads = None;
        return None;
    }
    let since = *app.ui.downloads.get_or_insert(now);
    let reduced = app.ui.reduced.unwrap_or(false);
    // Keeps the stripes moving, and wakes up when the delay is over.
    if !reduced || now < since + DELAY {
        window.request_animation_frame();
    }
    if now < since + DELAY {
        return None;
    }
    let shift = if reduced {
        0.
    } else {
        (now.duration_since(since).as_secs_f32() * SPEED) % PERIOD
    };
    Some((downloads, shift))
}

/// How to paint the ribbon hairline: an optional determinate share from known transfers, and
/// whether any transfer has an unknown size (which draws a softer full-width striped track
/// behind the determinate fill).
#[derive(Clone, Copy, Debug, PartialEq)]
struct HairlineProgress {
    known: Option<f32>,
    indeterminate: bool,
}

fn hairline_progress(downloads: &[Download]) -> HairlineProgress {
    let mut sum = 0.;
    let mut count = 0usize;
    let mut indeterminate = false;
    for download in downloads {
        match download.progress {
            Some(p) => {
                sum += p.clamp(0., 1.);
                count += 1;
            }
            None => indeterminate = true,
        }
    }
    let known = (count > 0).then(|| sum / count as f32);
    HairlineProgress {
        known,
        indeterminate,
    }
}

fn summary(app: &Blitz, downloads: &[Download]) -> SharedString {
    let text = label(app, &names(downloads));
    if downloads.len() > 1 {
        format!("{} · {text}", downloads.len()).into()
    } else {
        text
    }
}

fn percent_label(progress: HairlineProgress) -> Option<SharedString> {
    progress
        .known
        .map(|p| format!("{}%", (p * 100.).round() as u32).into())
}

/// Compact trailing ribbon label paired with [`ribbon_hairline`].
pub(super) fn ribbon_trailing(
    app: &mut Blitz,
    compact: bool,
    window: &mut Window,
    cx: &gpui::App,
) -> Option<AnyElement> {
    let (downloads, _) = active_state(app, window, cx)?;
    let p = app.palette();
    let title = summary(app, &downloads);
    let pct = percent_label(hairline_progress(&downloads));
    Some(
        div()
            .flex_none()
            .h(px(CONTROL_HEIGHT))
            .mr(px(RIBBON_GAP))
            .px(px(if compact { 4. } else { 8. }))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.))
            .text_color(p.muted())
            .when(!compact, |d| {
                d.child(
                    div()
                        .max_w(px(220.))
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(title),
                )
            })
            .when_some(pct, |d, pct| {
                d.child(
                    div()
                        .flex_none()
                        .w(px(30.))
                        .flex()
                        .justify_end()
                        .text_color(p.accent())
                        .child(pct),
                )
            })
            .into_any_element(),
    )
}

/// Full-width 2 px slanted-stripe hairline along the bottom edge of the ribbon.
pub(super) fn ribbon_hairline(
    app: &mut Blitz,
    window: &mut Window,
    cx: &gpui::App,
) -> Option<AnyElement> {
    let (downloads, shift) = active_state(app, window, cx)?;
    let p = app.palette();
    let progress = hairline_progress(&downloads);
    let bg_tint = p.accent().opacity(0.12);
    let bg_stripes = p.accent().opacity(0.24);
    let fg_tint = p.accent().opacity(0.35);
    let fg_stripes = p.accent().opacity(0.85);
    Some(
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(HAIRLINE_HEIGHT))
            .bg(p.border())
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                        if progress.indeterminate {
                            let bg = Fill::band(size, 0., 1., shift, 0., size.1);
                            paint(window, bounds, std::slice::from_ref(&bg.done), bg_tint);
                            paint(window, bounds, &bg.stripes(), bg_stripes);
                        }
                        if let Some(share) = progress.known {
                            let fg = Fill::band(size, 0., share, shift, 0., size.1);
                            paint(window, bounds, std::slice::from_ref(&fg.done), fg_tint);
                            paint(window, bounds, &fg.stripes(), fg_stripes);
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .into_any_element(),
    )
}

fn names(downloads: &[Download]) -> String {
    downloads
        .iter()
        .map(|d| d.label.as_ref())
        .collect::<Vec<&str>>()
        .join(", ")
}

/// The first-run gate: the Blitz mark, one thin track and a centered status line under it.
/// The track is always there, striped across while the remaining work has no known size, so
/// nothing shifts as downloads start and finish. With every size known, it fills by the
/// average share done.
pub(super) fn preparation(app: &mut Blitz, window: &mut Window, cx: &gpui::App) -> AnyElement {
    let p = app.palette();
    let metrics = TabMetrics::from_app(app);
    let downloads = current(app, cx);
    let now = Instant::now();
    let since = *app.ui.downloads.get_or_insert(now);
    let reduced = app.ui.reduced.unwrap_or(false);
    if !reduced {
        window.request_animation_frame();
    }
    let shift = if reduced {
        0.
    } else {
        (now.duration_since(since).as_secs_f32() * SPEED) % PERIOD
    };
    let progress = overall(&downloads);
    let builtin = cx.global::<Builtin>();
    let status: SharedString = if !downloads.is_empty() {
        label(app, &names(&downloads))
    } else if app.ai_mode() == AiMode::Builtin && builtin.phase() == Phase::Starting {
        let name = builtin.name().unwrap_or_default();
        app.format(Text::StartingModel, &[("name", &name)]).into()
    } else {
        SharedString::default()
    };
    let bar = Download {
        label: SharedString::default(),
        progress,
    };
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .px(px(16.))
        // Sit a little above the middle, which reads as centered under the ribbon.
        .pb(px(GATE_LIFT))
        .child(icon(icons::LOGO, 32., p.fg()))
        .child(
            div()
                .mt(px(24.))
                .w_full()
                .max_w(px(metrics.width))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.))
                .text_size(px(metrics.font_size))
                .line_height(px(TAB_LINE_HEIGHT))
                .text_color(p.muted())
                .child(track(
                    p,
                    vec![bar],
                    SharedString::default(),
                    shift,
                    GATE_HEIGHT,
                    metrics,
                ))
                // Wraps rather than cutting off a long list of names; one line stays reserved.
                .child(
                    div()
                        .w_full()
                        .min_h(px(TAB_LINE_HEIGHT))
                        .text_center()
                        .child(status),
                ),
        )
        .child(super::onboarding::shortcuts(app, window))
        .into_any_element()
}

/// The average share done, when every transfer knows its size.
fn overall(downloads: &[Download]) -> Option<f32> {
    let shares = downloads
        .iter()
        .map(|d| d.progress)
        .collect::<Option<Vec<f32>>>()?;
    (!shares.is_empty()).then(|| shares.iter().sum::<f32>() / shares.len() as f32)
}

fn track(
    p: Palette,
    downloads: Vec<Download>,
    title: SharedString,
    shift: f32,
    height: f32,
    metrics: TabMetrics,
) -> gpui::Div {
    // The tab radius, capped only by this track's own height: at tab height the corners
    // match a tab's, and the thin gate track keeps pill ends (square at a zero radius).
    let radius = metrics.radius_at(height);
    let tint = p.accent().opacity(0.10);
    let stripes = p.accent().opacity(0.22);
    div()
        .relative()
        .flex_none()
        .w(px(metrics.width))
        .max_w_full()
        .h(px(height))
        .px(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius))
        .bg(p.hover())
        .text_size(px(metrics.font_size))
        .line_height(px(TAB_LINE_HEIGHT))
        .text_color(p.active_fg())
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                    let band = size.1 / downloads.len() as f32;
                    for (i, download) in downloads.iter().enumerate() {
                        let shapes = Fill::band(
                            size,
                            radius,
                            download.progress.unwrap_or(1.),
                            shift,
                            i as f32 * band,
                            (i + 1) as f32 * band,
                        );
                        paint(window, bounds, std::slice::from_ref(&shapes.done), tint);
                        paint(window, bounds, &shapes.stripes(), stripes);
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .when(!title.is_empty(), |d| {
            d.child(
                div()
                    .relative()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(title),
            )
        })
}

/// Paints polygons, in coordinates relative to `bounds`, in one color.
fn paint(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    polygons: &[Vec<(f32, f32)>],
    color: gpui::Hsla,
) {
    let mut path = PathBuilder::fill();
    let mut any = false;
    for polygon in polygons.iter().filter(|polygon| polygon.len() >= 3) {
        let points: Vec<Point<Pixels>> = polygon
            .iter()
            .map(|&(x, y)| bounds.origin + point(px(x), px(y)))
            .collect();
        path.add_polygon(&points, true);
        any = true;
    }
    if any && let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// The filled part of a pill: its outline, and the stripes inside it.
struct Fill {
    /// The done part, rounded like the pill and never outside it.
    done: Vec<(f32, f32)>,
    width: f32,
    height: f32,
    shift: f32,
}

impl Fill {
    fn band(
        (width, height): (f32, f32),
        radius: f32,
        share: f32,
        shift: f32,
        top: f32,
        bottom: f32,
    ) -> Self {
        let pill = rounded(width, height, radius);
        let done_width = width * share.clamp(0., 1.);
        let done = if done_width <= 0. {
            Vec::new()
        } else {
            clip(
                &[
                    (0., top),
                    (done_width, top),
                    (done_width, bottom),
                    (0., bottom),
                ],
                &pill,
            )
        };
        Self {
            done,
            width: done_width,
            height,
            shift,
        }
    }

    /// One slanted band per period, rising to the right like the barrier tape, cut to the
    /// done part.
    fn stripes(&self) -> Vec<Vec<(f32, f32)>> {
        if self.done.is_empty() {
            return Vec::new();
        }
        let h = self.height;
        let first = -((h + STRIPE) / PERIOD).ceil() - 1.;
        let count = ((self.width - first * PERIOD) / PERIOD).ceil() as usize + 1;
        (0..count)
            .map(|i| (first + i as f32) * PERIOD + self.shift)
            .map(|x| vec![(x, h), (x + STRIPE, h), (x + STRIPE + h, 0.), (x + h, 0.)])
            .map(|band| clip(&band, &self.done))
            .filter(|band| band.len() >= 3)
            .collect()
    }
}

/// A rectangle from the origin with rounded corners, clockwise on screen. The radius shrinks
/// to fit a narrow rectangle.
fn rounded(width: f32, height: f32, radius: f32) -> Vec<(f32, f32)> {
    let r = radius.min(width / 2.).min(height / 2.).max(0.);
    if r <= 0. {
        return vec![(0., 0.), (width, 0.), (width, height), (0., height)];
    }
    let corners = [
        (width - r, r, -90.),
        (width - r, height - r, 0.),
        (r, height - r, 90.),
        (r, r, 180.),
    ];
    let mut points = Vec::with_capacity(4 * (ARC_STEPS + 1));
    for (cx, cy, start) in corners {
        for step in 0..=ARC_STEPS {
            let angle = f32::to_radians(start + 90. * step as f32 / ARC_STEPS as f32);
            points.push((cx + r * angle.cos(), cy + r * angle.sin()));
        }
    }
    points
}

/// The part of `subject` inside `window`, which must be convex and clockwise on screen
/// (Sutherland–Hodgman).
fn clip(subject: &[(f32, f32)], window: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut output = subject.to_vec();
    for (i, &a) in window.iter().enumerate() {
        let b = window[(i + 1) % window.len()];
        // With y pointing down, a clockwise outline keeps its inside on the right.
        let inside = |p: (f32, f32)| (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0) >= 0.;
        let cross = |p: (f32, f32), q: (f32, f32)| {
            let (dx, dy) = (q.0 - p.0, q.1 - p.1);
            let (ex, ey) = (b.0 - a.0, b.1 - a.1);
            let denominator = dx * ey - dy * ex;
            let t = ((a.0 - p.0) * ey - (a.1 - p.1) * ex) / denominator;
            (p.0 + t * dx, p.1 + t * dy)
        };
        let input = std::mem::take(&mut output);
        for (j, &current) in input.iter().enumerate() {
            let previous = input[(j + input.len() - 1) % input.len()];
            match (inside(previous), inside(current)) {
                (true, true) => output.push(current),
                (true, false) => output.push(cross(previous, current)),
                (false, true) => {
                    output.push(cross(previous, current));
                    output.push(current);
                }
                (false, false) => {}
            }
        }
        if output.is_empty() {
            break;
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default maximum tab width, which the ribbon's track takes.
    const WIDTH: f32 = 180.;
    const HEIGHT: f32 = 26.;

    /// Whether every point lies inside the clockwise convex outline, give or take rounding.
    fn within(points: &[(f32, f32)], outline: &[(f32, f32)]) -> bool {
        points.iter().all(|&p| {
            outline.iter().enumerate().all(|(i, &a)| {
                let b = outline[(i + 1) % outline.len()];
                let length = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt().max(1e-6);
                let side = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
                side / length >= -1e-3
            })
        })
    }

    #[test]
    fn stripes_stay_inside_the_rounded_pill() {
        let pill = rounded(WIDTH, HEIGHT, 7.);
        for share in [0.01, 0.3, 1.] {
            for shift in [0., 3., 7.9] {
                let fill = Fill::band((WIDTH, HEIGHT), 7., share, shift, 0., HEIGHT);
                assert!(within(&fill.done, &pill));
                for band in fill.stripes() {
                    assert!(within(&band, &pill), "share {share}, shift {shift}");
                }
            }
        }
    }

    #[test]
    fn the_corners_are_rounded_and_the_stripes_reach_both_ends() {
        let fill = Fill::band((WIDTH, HEIGHT), 7., 1., 0., 0., HEIGHT);
        // The top-left corner of the box is outside a rounded outline.
        assert!(!within(&[(0.2, 0.2)], &fill.done));
        let stripes = fill.stripes();
        let left = stripes
            .iter()
            .flatten()
            .map(|p| p.0)
            .fold(f32::MAX, f32::min);
        let right = stripes
            .iter()
            .flatten()
            .map(|p| p.0)
            .fold(f32::MIN, f32::max);
        assert!(left < 1. && right > WIDTH - 1.);
    }

    #[test]
    fn simultaneous_fills_keep_square_inner_edges_and_separate_bands() {
        // At the tab radius: the outer corners round like a tab, the inner edges stay square.
        let upper = Fill::band((WIDTH, HEIGHT), 7., 0.5, 0., 0., 10.);
        let lower = Fill::band((WIDTH, HEIGHT), 7., 0.3, 0., 10., HEIGHT);
        assert!(upper.done.contains(&(WIDTH / 2., 0.)));
        assert!(upper.done.contains(&(WIDTH / 2., 10.)));
        assert!(upper.done.iter().all(|p| p.1 <= 10.));
        assert!(lower.done.iter().all(|p| p.1 >= 10.));
    }

    #[test]
    fn the_gate_shows_a_share_only_when_every_size_is_known() {
        let d = |progress| Download {
            label: SharedString::default(),
            progress,
        };
        assert_eq!(overall(&[]), None);
        assert_eq!(overall(&[d(Some(0.2)), d(None)]), None);
        assert_eq!(overall(&[d(Some(0.2)), d(Some(0.6))]), Some(0.4));
    }

    #[test]
    fn the_track_takes_the_tab_metrics_in_every_state() {
        let metrics = TabMetrics {
            width: WIDTH,
            height: HEIGHT,
            radius: 7.,
            font_size: 12.,
        };
        // The ribbon track is a tab: its width, height, radius and font size.
        assert_eq!(
            (
                metrics.width,
                metrics.height,
                metrics.radius_at(metrics.height),
                metrics.font_size,
            ),
            (WIDTH, HEIGHT, 7., 12.)
        );
        // Square stays square, a large radius stays a pill at tab height, and the thin
        // gate track caps the same radius at half its height.
        assert_eq!(
            TabMetrics {
                radius: 0.,
                ..metrics
            }
            .radius_at(HEIGHT),
            0.
        );
        assert_eq!(
            TabMetrics {
                radius: 13.,
                ..metrics
            }
            .radius_at(HEIGHT),
            HEIGHT / 2.
        );
        assert_eq!(metrics.radius_at(GATE_HEIGHT), GATE_HEIGHT / 2.);
    }

    #[test]
    fn nothing_done_paints_nothing() {
        let fill = Fill::band((WIDTH, HEIGHT), 7., 0., 0., 0., HEIGHT);
        assert!(fill.done.is_empty() && fill.stripes().is_empty());
    }

    #[test]
    fn hairline_shows_known_progress_alongside_indeterminate_transfers() {
        let d = |progress| Download {
            label: SharedString::default(),
            progress,
        };
        assert_eq!(
            hairline_progress(&[d(None)]),
            HairlineProgress {
                known: None,
                indeterminate: true,
            }
        );
        assert_eq!(
            hairline_progress(&[d(Some(0.25)), d(Some(0.75))]),
            HairlineProgress {
                known: Some(0.5),
                indeterminate: false,
            }
        );
        assert_eq!(
            hairline_progress(&[d(None), d(Some(0.62))]),
            HairlineProgress {
                known: Some(0.62),
                indeterminate: true,
            }
        );
    }
}
