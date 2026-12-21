//! Theme tokens and motion: Element's flat black design language, with Affect UI motion refinements.
//!
//! See `docs/design-system.md` for the references and every adaptation.

use std::time::{Duration, Instant};

use gpui::{BoxShadow, Hsla, hsla, point, px, rgb};

/// The chrome font. The terminal's comes from the settings, Geist Mono by default.
pub const UI_FONT: &str = "Geist";

fn color(value: u32) -> Hsla {
    rgb(value).into()
}

/// Split targets stay blue even in themes with a different accent.
pub fn drop_blue() -> Hsla {
    color(0x548fff)
}

#[derive(Clone, Copy)]
pub(super) struct Palette {
    theme: blitz_plugins::Theme,
    pub radius: f32,
    pub font_size: f32,
}

impl crate::Blitz {
    pub(in crate::ui) fn palette(&self) -> Palette {
        let themes = &self.shells;
        Palette {
            theme: *themes
                .theme(&self.config.settings.ui.theme)
                .or_else(|| themes.theme(blitz_settings::DEFAULT_THEME))
                .expect("Blitz Dark is bundled"),
            radius: self.config.settings.ui.border_radius,
            font_size: self.config.settings.ui.font_size,
        }
    }
}

impl Palette {
    #[cfg(test)]
    pub(super) fn from_theme(theme: blitz_plugins::Theme) -> Self {
        Self {
            theme,
            radius: 0.,
            font_size: 12.,
        }
    }

    /// The corners of menus and other floating panels, a little rounder than the controls in
    /// them. Square controls keep square panels.
    pub fn panel_radius(&self) -> f32 {
        if self.radius == 0. {
            0.
        } else {
            self.radius + 2.
        }
    }

    /// The corners of a control inside another rounded surface.
    pub fn nested_radius(&self) -> f32 {
        // Nesting correction, off because equal corners look better:
        // (self.radius - 1.).max(0.)
        self.radius
    }

    pub fn background(&self) -> Hsla {
        color(self.theme.ui.background.0)
    }

    pub fn ansi(&self) -> [blitz_plugins::theme::Color; 16] {
        self.theme.ansi()
    }

    /// Persist the ANSI index or the appended UI and terminal role, never its RGB value.
    pub fn tint(&self, slot: u8) -> Hsla {
        let ui = self.theme.ui;
        let extra = [
            ui.background,
            ui.foreground,
            ui.active_text,
            ui.muted,
            ui.border,
            ui.hover,
            ui.active,
            ui.accent,
            ui.danger,
            ui.warning,
            self.theme.terminal.foreground,
            self.theme.terminal.cursor,
        ];
        color(
            self.ansi()
                .into_iter()
                .chain(extra)
                .nth(usize::from(slot))
                .unwrap_or(ui.border)
                .0,
        )
    }

    /// Chrome text.
    pub fn fg(&self) -> Hsla {
        color(self.theme.ui.foreground.0)
    }
    /// The selected tab's text.
    pub fn active_fg(&self) -> Hsla {
        color(self.theme.ui.active_text.0)
    }
    /// Inactive tabs, icons and hints.
    pub fn muted(&self) -> Hsla {
        color(self.theme.ui.muted.0)
    }
    /// Hairlines, menu borders and rules.
    pub fn border(&self) -> Hsla {
        color(self.theme.ui.border.0)
    }
    /// Between panes: half a hairline, so splits read as one surface.
    pub fn divider(&self) -> Hsla {
        mix(self.border(), self.background(), 0.5)
    }
    /// Hover fill for inactive tabs and menu rows.
    pub fn hover(&self) -> Hsla {
        color(self.theme.ui.hover.0)
    }
    /// Selected tab fill, also the icon button hover.
    pub fn active_bg(&self) -> Hsla {
        color(self.theme.ui.active.0)
    }
    /// A barely visible edge around the selected tab.
    pub fn active_border(&self) -> Hsla {
        mix(self.fg(), self.border(), 0.054)
    }
    pub fn accent(&self) -> Hsla {
        color(self.theme.ui.accent.0)
    }
    pub fn danger(&self) -> Hsla {
        color(self.theme.ui.danger.0)
    }
    /// Danger text, softened towards the text color so thin red text stays legible.
    pub fn danger_text(&self) -> Hsla {
        mix(self.danger(), self.fg(), 0.6)
    }
    /// Element's warning, for settings that could not be applied.
    pub fn warning(&self) -> Hsla {
        color(self.theme.ui.warning.0)
    }
    /// The warning button's hover fill, as in Element: the warning at 14%.
    pub fn warning_hover(&self) -> Hsla {
        Hsla {
            a: 0.14,
            ..self.warning()
        }
    }
    pub fn danger_hover(&self) -> Hsla {
        Hsla {
            a: 0.16,
            ..self.danger()
        }
    }
    /// Rename selection: the accent at 34%, as in Element's glass theme.
    pub fn selection(&self) -> Hsla {
        Hsla {
            a: 0.34,
            ..self.accent()
        }
    }
    pub fn term_fg(&self) -> Hsla {
        color(self.theme.terminal.foreground.0)
    }
    pub fn cursor(&self) -> Hsla {
        color(self.theme.terminal.cursor.0)
    }

    /// Element's inset accent ring, used here for the tab being renamed.
    pub fn accent_ring(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: self.accent(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(1.),
            inset: true,
        }]
    }
}

/// Linear sRGB-ish mix, enough for two near-neutral tokens.
pub(super) fn mix(a: Hsla, b: Hsla, amount: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    gpui::Rgba {
        r: a.r * amount + b.r * (1. - amount),
        g: a.g * amount + b.g * (1. - amount),
        b: a.b * amount + b.b * (1. - amount),
        a: 1.,
    }
    .into()
}

/// Tailwind's `shadow`, which Element puts under its menus.
pub fn menu_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., 0.1),
            offset: point(px(0.), px(1.)),
            blur_radius: px(3.),
            spread_radius: px(0.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., 0.1),
            offset: point(px(0.), px(1.)),
            blur_radius: px(2.),
            spread_radius: px(-1.),
            inset: false,
        },
    ]
}

/// A soft lift under floating panels, Tailwind's `shadow-lg` at half strength, so a panel over
/// busy terminal output reads as a layer above it.
pub fn panel_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: hsla(0., 0., 0., 0.08),
            offset: point(px(0.), px(10.)),
            blur_radius: px(15.),
            spread_radius: px(-3.),
            inset: false,
        },
        BoxShadow {
            color: hsla(0., 0., 0., 0.06),
            offset: point(px(0.), px(4.)),
            blur_radius: px(6.),
            spread_radius: px(-4.),
            inset: false,
        },
    ]
}

/// One soft pixel under small floating controls, such as the Ask AI mark.
pub fn subtle_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0., 0., 0., 0.12),
        offset: point(px(0.), px(1.)),
        blur_radius: px(3.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// Motion durations in milliseconds (Element's base and slow).
pub const BASE: u64 = 160;
pub const SLOW: u64 = 240;
/// Affect's segmented control: the indicator's leading and trailing edges.
pub const LEAD: u64 = 160;
pub const TRAIL: u64 = 220;
/// Affect's context menu highlight glide.
pub const GLOW: u64 = 180;

pub type Curve = (f32, f32, f32, f32);
/// Arrivals decelerate.
pub const EASE_OUT: Curve = (0.05, 0.7, 0.1, 1.);
/// Geometry: tabs sliding, growing and settling.
pub const EASE_MOVE: Curve = (0.2, 0., 0., 1.);
/// Affect's movement curve, for the menu highlight.
pub const EASE: Curve = (0.22, 1., 0.36, 1.);
/// Affect's segmented control indicator curve.
pub const GLIDE: Curve = (0.25, 0.9, 0.3, 1.);

/// Evaluates a CSS cubic Bézier timing function at progress `t`.
pub fn bezier((x1, y1, x2, y2): Curve, t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    let curve = |a: f32, b: f32, s: f32| {
        let u = 1. - s;
        3. * u * u * s * a + 3. * u * s * s * b + s * s * s
    };
    let slope = |a: f32, b: f32, s: f32| {
        let u = 1. - s;
        3. * u * u * a + 6. * u * s * (b - a) + 3. * s * s * (1. - b)
    };
    // Newton steps, then bisection if the slope is too flat to trust.
    let mut s = t;
    for _ in 0..8 {
        let error = curve(x1, x2, s) - t;
        let d = slope(x1, x2, s);
        if error.abs() < 1e-5 {
            return curve(y1, y2, s);
        }
        if d.abs() < 1e-6 {
            break;
        }
        s = (s - error / d).clamp(0., 1.);
    }
    let (mut lo, mut hi) = (0., 1.);
    s = t;
    for _ in 0..24 {
        let x = curve(x1, x2, s);
        if (x - t).abs() < 1e-5 {
            break;
        }
        if x < t {
            lo = s;
        } else {
            hi = s;
        }
        s = (lo + hi) / 2.;
    }
    curve(y1, y2, s)
}

/// Progress of a timed effect that started at `start`, from 0 to 1.
pub fn progress(start: Instant, ms: u64, now: Instant, reduced: bool) -> f32 {
    if reduced || ms == 0 {
        return 1.;
    }
    (now.saturating_duration_since(start).as_secs_f32() / (ms as f32 / 1000.)).min(1.)
}

/// The leading edge of a tab selection moves ahead of the trailing edge.
pub fn glide(edges: &mut (Tween, Tween), lo: f32, hi: f32, now: Instant, reduced: bool) {
    glide_with(edges, lo, hi, now, reduced, GLIDE);
}

pub fn glide_with(
    edges: &mut (Tween, Tween),
    lo: f32,
    hi: f32,
    now: Instant,
    reduced: bool,
    curve: Curve,
) {
    let (left, right) = edges;
    let (lm, rm) = if lo > left.target() {
        (TRAIL, LEAD)
    } else {
        (LEAD, TRAIL)
    };
    left.retarget(lo, lm, curve, now, reduced);
    right.retarget(hi, rm, curve, now, reduced);
}

/// One short fade starting when the restored surface has something to show.
#[derive(Default)]
pub(super) enum Arrival {
    #[default]
    Done,
    Pending,
    Fading {
        last: Instant,
        elapsed: Duration,
    },
}

impl Arrival {
    pub(super) fn opacity(&mut self, now: Instant, reduced: bool) -> f32 {
        if reduced {
            *self = Self::Done;
        }
        let elapsed = match *self {
            Self::Done => return 1.,
            Self::Pending => Duration::ZERO,
            // A cold font cache or a busy startup frame shouldn't skip the reveal.
            Self::Fading { last, elapsed } => {
                elapsed
                    + now
                        .saturating_duration_since(last)
                        .min(Duration::from_millis(24))
            }
        };
        let t = elapsed.as_secs_f32() / 0.26;
        if t >= 1. {
            *self = Self::Done;
            return 1.;
        }
        *self = Self::Fading { last: now, elapsed };
        // Smoothstep starts and finishes with zero velocity.
        t * t * (3. - 2. * t)
    }
}

/// A scalar that glides to its target and retargets from its current value.
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    duration: Duration,
    curve: Curve,
}

impl Tween {
    pub fn at(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: Instant::now(),
            duration: Duration::ZERO,
            curve: EASE_MOVE,
        }
    }

    pub fn target(&self) -> f32 {
        self.to
    }

    pub fn value(&self, now: Instant) -> f32 {
        if self.duration.is_zero() {
            return self.to;
        }
        let t =
            now.saturating_duration_since(self.start).as_secs_f32() / self.duration.as_secs_f32();
        if t >= 1. {
            self.to
        } else {
            self.from + (self.to - self.from) * bezier(self.curve, t)
        }
    }

    pub fn running(&self, now: Instant) -> bool {
        !self.duration.is_zero() && now.saturating_duration_since(self.start) < self.duration
    }

    /// Glides from `from` to the current target, as a newly opened tab grows from nothing.
    pub fn from(mut self, from: f32, ms: u64, curve: Curve, now: Instant, reduced: bool) -> Self {
        if !reduced {
            self.from = from;
            self.start = now;
            self.duration = Duration::from_millis(ms);
            self.curve = curve;
        }
        self
    }

    /// Sets a new target, starting from the current visual value. Reduced motion jumps.
    pub fn retarget(&mut self, to: f32, ms: u64, curve: Curve, now: Instant, reduced: bool) {
        if (self.to - to).abs() < 0.01 {
            return;
        }
        let from = self.value(now);
        *self = Self {
            from,
            to,
            start: now,
            duration: if reduced {
                Duration::ZERO
            } else {
                Duration::from_millis(ms)
            },
            curve,
        };
    }
}

/// Reports whether `BLITZ_REDUCED_MOTION` forces motion off. The `ui.reduced_motion` setting
/// can turn it off too. The platform layer can add the system preference.
pub fn reduced_motion() -> bool {
    match std::env::var("BLITZ_REDUCED_MOTION") {
        Ok(value) => !matches!(value.as_str(), "" | "0" | "false"),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_content_fades_once_and_reduced_motion_finishes_immediately() {
        let now = Instant::now();
        let mut fade = Arrival::Pending;
        assert_eq!(fade.opacity(now, false), 0.);
        let stalled = now + Duration::from_millis(350);
        let mut previous = fade.opacity(stalled, false);
        assert!(previous > 0. && previous < 0.05);
        for i in 1..=15 {
            let next = fade.opacity(stalled + Duration::from_millis(i * 16), false);
            assert!(next >= previous && next - previous < 0.1);
            previous = next;
        }
        assert_eq!(previous, 1.);
        assert!(matches!(fade, Arrival::Done));
        let mut reduced = Arrival::Pending;
        assert_eq!(reduced.opacity(now, true), 1.);
        assert_eq!(reduced.opacity(now, false), 1.);
    }

    #[test]
    fn curves_hit_their_endpoints() {
        for curve in [EASE_OUT, EASE_MOVE, EASE, GLIDE] {
            assert!(bezier(curve, 0.).abs() < 1e-3);
            assert!((bezier(curve, 1.) - 1.).abs() < 1e-3);
        }
        assert!(bezier(EASE_OUT, 0.5) > 0.8);
    }

    #[test]
    fn reduced_tween_jumps() {
        let now = Instant::now();
        let mut tween = Tween::at(0.);
        tween.retarget(10., SLOW, EASE_MOVE, now, true);
        assert_eq!(tween.value(now), 10.);
    }
}
