//! Affect's switch: state shows by thumb position and color.
//!
//! The regular size belongs to settings rows. The compact size fits the 26 px rows of the
//! new-tab menu while keeping the same thumb travel and state colors. The thumb glides
//! horizontally between its off and on positions and the track blends between the state colors.

use std::time::Instant;

use gpui::{Div, ParentElement, Styled, div, px};

use super::theme::{self, Palette, Tween};

#[derive(Clone, Copy)]
pub enum Size {
    Regular,
    Compact,
}

impl Size {
    fn metrics(self) -> (f32, f32, f32, f32, f32, f32) {
        match self {
            Size::Regular => (30., 17., 5., 2., 13., 3.),
            Size::Compact => (24., 14., 4., 2., 10., 2.),
        }
    }
}

pub fn switch(p: Palette, progress: f32, size: Size) -> Div {
    let (width, height, radius, pad, thumb, thumb_radius) = size.metrics();
    let progress = progress.clamp(0., 1.);
    let travel = width - 2. * pad - thumb;
    /* K2 grip lines are temporarily disabled.
    use gpui::{linear_color_stop, linear_gradient};
    // Keep the bright edge on the right, even when the thumb is lighter than the text.
    let groove = linear_gradient(
        if p.background().l < p.fg().l {
            90.
        } else {
            270.
        },
        linear_color_stop(theme::mix(p.fg(), p.background(), 0.083), 0.4),
        linear_color_stop(theme::mix(p.fg(), p.background(), 0.426), 1.),
    );
    */
    div()
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(height))
        .rounded(px(radius.min(p.radius)))
        .bg(theme::mix(p.accent(), p.muted(), progress))
        .child(
            div()
                .absolute()
                .left(px(pad + travel * progress))
                .top(px(pad))
                .size(px(thumb))
                .rounded(px(thumb_radius.min((p.radius - pad).max(0.))))
                .bg(p.background()), /*
                                     .flex()
                                     .items_center()
                                     .justify_center()
                                     .gap(px(match size {
                                         Size::Regular => 3.,
                                         Size::Compact => 2.,
                                     }))
                                     .children((0..2).map(|_| {
                                         div()
                                             .w(px(1.))
                                             .h(px(thumb - 6.))
                                             .rounded(px(0.5))
                                             .bg(groove)
                                     }))
                                     */
        )
}

/// Advances a switch's tween toward `on` and returns its current thumb progress.
pub fn progress(tween: &mut Option<Tween>, on: bool, now: Instant, reduced: bool) -> (f32, bool) {
    let target = if on { 1. } else { 0. };
    let tween = tween.get_or_insert_with(|| Tween::at(target));
    tween.retarget(target, theme::BASE, theme::EASE_OUT, now, reduced);
    (tween.value(now), tween.running(now))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_switch_keeps_the_thumb_inside_the_track() {
        for size in [Size::Regular, Size::Compact] {
            let (width, height, radius, pad, thumb, thumb_radius) = size.metrics();
            assert!(radius * 2. < height && thumb_radius * 2. < thumb);
            assert_eq!(height, thumb + 2. * pad);
            assert!(width > thumb + 2. * pad);
            let travel = width - 2. * pad - thumb;
            assert_eq!(pad + travel, width - pad - thumb);
        }
    }

    #[test]
    fn switch_tween_glides_and_respects_reduced_motion() {
        let now = Instant::now();
        let mut tween = None;
        let (value, running) = progress(&mut tween, true, now, true);
        assert_eq!(value, 1.);
        assert!(!running);
        let (value, running) = progress(&mut tween, false, now, true);
        assert_eq!(value, 0.);
        assert!(!running);
    }
}
