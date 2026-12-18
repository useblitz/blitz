//! The one download indicator: whatever `blitz-fetch` is fetching, as pills in the ribbon,
//! filled with slanted stripes that move like a construction barrier.
//!
//! Element has no download status. The pill takes the place and type of Element's
//! `SettingsWarning` but stays muted and inert, since nothing needs doing. The stripes follow
//! the familiar striped progress bar (Bootstrap's `progress-bar-striped`, macOS's indeterminate
//! bar): without a known size they fill the pill, with one they fill only the done part. Reduced
//! motion keeps them still.
//!
//! Each pill has a fixed width, so the ribbon does not shift while a label changes, and its label
//! is short and centered: "Downloading Nanbeige4.3 3B", with the bar itself showing how far it
//! got. The filled part and its stripes are painted as paths clipped to the pill's rounded
//! outline, because content masks in GPUI are rectangles and would leave square corners.

use super::theme::Palette;
use crate::Blitz;
use gpui::{
    AnyElement, Bounds, IntoElement, ParentElement, PathBuilder, Pixels, Point, SharedString,
    Styled, Window, canvas, div, point, px,
};
use std::time::{Duration, Instant};

/// Wide enough for "Downloading" and a model's name; longer labels end in an ellipsis.
const WIDTH: f32 = 200.;
const HEIGHT: f32 = 20.;
/// The distance between two stripes, and the width of one.
const PERIOD: f32 = 8.;
const STRIPE: f32 = 4.;
/// How fast the stripes travel, in pixels per second.
const SPEED: f32 = 16.;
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

/// Everything being fetched for this window: fonts, managed shells, the built-in model and an
/// update of Blitz itself.
fn current(app: &Blitz, cx: &gpui::App) -> Vec<Download> {
    let mut downloads = Vec::new();
    let mut names: Vec<String> = app
        .fonts
        .downloading()
        .into_iter()
        .map(|name| name.to_string())
        .collect();
    names.extend(app.installing.iter().map(|(_, name)| name.clone()));
    if !names.is_empty() {
        downloads.push(Download {
            label: label(app, &names.join(", ")),
            progress: None,
        });
    }
    if let Some((name, done, total)) = app.builtin_download(cx) {
        downloads.push(Download {
            label: label(app, &name),
            progress: share(done, total),
        });
    }
    if let Some((version, done, total)) = cx.global::<crate::update::Updater>().downloading() {
        downloads.push(Download {
            label: label(app, &format!("Blitz {version}")),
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

/// The pills, or nothing while nothing has been downloading for long.
pub(super) fn view(app: &mut Blitz, window: &mut Window, cx: &gpui::App) -> Option<AnyElement> {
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
    let p = app.palette();
    let shift = if reduced {
        0.
    } else {
        (now.duration_since(since).as_secs_f32() * SPEED) % PERIOD
    };
    Some(
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .mr(px(4.))
            .children(downloads.into_iter().map(|d| pill(p, d, shift)))
            .into_any_element(),
    )
}

fn pill(p: Palette, download: Download, shift: f32) -> AnyElement {
    let radius = p.nested_radius().min(HEIGHT / 2.);
    let fill = download.progress.unwrap_or(1.);
    let tint = p.accent().opacity(0.10);
    let stripes = p.accent().opacity(0.22);
    div()
        .relative()
        .flex_none()
        .w(px(WIDTH))
        .h(px(HEIGHT))
        .px(px(8.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(radius))
        .bg(p.hover())
        .text_size(px(11.))
        .text_color(p.muted())
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, (), window, _| {
                    let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
                    let shapes = Fill::new(size, radius, fill, shift);
                    paint(window, bounds, std::slice::from_ref(&shapes.done), tint);
                    paint(window, bounds, &shapes.stripes(), stripes);
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
        .child(
            div()
                .relative()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(download.label),
        )
        .into_any_element()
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
    fn new((width, height): (f32, f32), radius: f32, share: f32, shift: f32) -> Self {
        let pill = rounded(width, height, radius);
        let done_width = width * share.clamp(0., 1.);
        let done = if done_width <= 0. {
            Vec::new()
        } else {
            clip(&rounded(done_width, height, radius), &pill)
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
                let fill = Fill::new((WIDTH, HEIGHT), 7., share, shift);
                assert!(within(&fill.done, &pill));
                for band in fill.stripes() {
                    assert!(within(&band, &pill), "share {share}, shift {shift}");
                }
            }
        }
    }

    #[test]
    fn the_corners_are_rounded_and_the_stripes_reach_both_ends() {
        let fill = Fill::new((WIDTH, HEIGHT), 7., 1., 0.);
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
    fn nothing_done_paints_nothing() {
        let fill = Fill::new((WIDTH, HEIGHT), 7., 0., 0.);
        assert!(fill.done.is_empty() && fill.stripes().is_empty());
    }
}
