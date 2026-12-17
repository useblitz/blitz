//! Ask the window compositor to blur the desktop. Only the root fill is translucent.
use super::theme::Palette;
use gpui::{Hsla, Rgba, Window, WindowBackgroundAppearance as Appearance};

const GLASS_OPACITY: f32 = 0.85;

#[derive(Default)]
pub(super) struct State {
    mode: Option<Appearance>,
    contrast: Option<([Hsla; 4], f32)>,
}

pub(super) fn apply(app: &mut crate::Blitz, window: &Window, p: Palette) -> Hsla {
    let ui = &app.config.settings.ui;
    let mode = if ui.glass {
        Appearance::Blurred
    } else {
        Appearance::Opaque
    };
    if app.ui.backdrop.mode.replace(mode) != Some(mode) {
        window.set_background_appearance(mode);
    }
    let mut bg = p.background();
    if ui.glass {
        let colors = [bg, p.fg(), p.term_fg(), p.muted()];
        let cache = &mut app.ui.backdrop.contrast;
        let floor = match *cache {
            Some((key, value)) if key == colors => value,
            _ => {
                let value = opacity(bg, [p.fg(), p.term_fg(), p.muted()]);
                *cache = Some((colors, value));
                value
            }
        };
        bg.a = GLASS_OPACITY.max(floor);
    }
    bg
}

pub(super) fn luminance(rgb: Rgba) -> f32 {
    let linear = |x: f32| {
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgb.r) + 0.7152 * linear(rgb.g) + 0.0722 * linear(rgb.b)
}

// Test the worst desktop behind each text color. Preserve the theme's own contrast
// when it already falls below the target, without replacing any foreground colors.
fn opacity(bg: Hsla, text: [Hsla; 3]) -> f32 {
    let rgb = Rgba::from(bg);
    let base = luminance(rgb) + 0.05;
    let mut low = 0.;
    for (fg, target) in text.into_iter().zip([4.5_f32, 4.5, 3.]) {
        let ink = luminance(fg.into()) + 0.05;
        let light = ink > base;
        let ratio = target.min(if light { ink / base } else { base / ink });
        let readable = |a: f32| {
            let desktop = if light { 1. - a } else { 0. };
            let value = luminance(Rgba {
                r: rgb.r * a + desktop,
                g: rgb.g * a + desktop,
                b: rgb.b * a + desktop,
                a: 1.,
            }) + 0.05;
            if light {
                ink >= ratio * value
            } else {
                value >= ratio * ink
            }
        };
        if !readable(low) {
            let mut high = 1.;
            for _ in 0..10 {
                let mid = (low + high) * 0.5;
                if readable(mid) { high = mid } else { low = mid }
            }
            low = high;
        }
    }
    low
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_theme_retains_translucency_and_text_contrast() {
        for (name, t) in blitz_plugins::Catalog::bundled().themes {
            let color = |c: blitz_plugins::theme::Color| Hsla::from(gpui::rgb(c.0));
            let bg = color(t.ui.background);
            let fg = color(t.terminal.foreground);
            let a = GLASS_OPACITY.max(opacity(bg, [color(t.ui.foreground), fg, color(t.ui.muted)]));
            assert!((0. ..1.).contains(&a), "{name}: {a}");
            let ink = luminance(fg.into()) + 0.05;
            let rgb = Rgba::from(bg);
            for desktop in [0., 1.] {
                let blend = |c: f32| c * a + desktop * (1. - a);
                let paper = luminance(Rgba {
                    r: blend(rgb.r),
                    g: blend(rgb.g),
                    b: blend(rgb.b),
                    a: 1.,
                }) + 0.05;
                assert!(ink.max(paper) / ink.min(paper) >= 4.49, "{name}");
            }
        }
    }
}
