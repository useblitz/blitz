//! A single line of changing text in a fixed slot.
use super::theme;
use gpui::{Div, HighlightStyle, ParentElement, SharedString, Styled, StyledText, Window, div, px};
use std::time::Instant;
use unicode_segmentation::UnicodeSegmentation;

const DURATION: u64 = 200;

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// The first and last letters start 60 ms apart. Bound the number of style runs
// for long shell titles and fade the remaining text with the last visible run.
fn sweep(label: &str, t: f32, incoming: bool) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let mut starts: Vec<_> = label
        .grapheme_indices(true)
        .take(24)
        .map(|(i, _)| i)
        .collect();
    let span = starts.len().saturating_sub(1).max(1) as f32;
    starts.push(label.len());
    starts
        .windows(2)
        .enumerate()
        .map(|(i, pair)| {
            let local = (t - 0.3 * i as f32 / span) / 0.7;
            // Let the old ink recede slightly ahead of the new ink.
            let fade = if incoming {
                1. - smooth((local - 0.1) / 0.9)
            } else {
                smooth(local / 0.9)
            };
            (
                pair[0]..pair[1],
                HighlightStyle {
                    fade_out: Some(fade),
                    ..Default::default()
                },
            )
        })
        .collect()
}

#[derive(Default)]
pub(super) struct TextSwap {
    current: Option<SharedString>,
    outgoing: Option<(SharedString, Instant)>,
}

impl TextSwap {
    fn update(&mut self, text: SharedString, now: Instant, immediate: bool) -> f32 {
        let progress = self.outgoing.as_ref().map_or(1., |(_, start)| {
            theme::progress(*start, DURATION, now, immediate)
        });
        if progress >= 1. {
            self.outgoing = None;
        }
        if immediate || self.outgoing.as_ref().is_some_and(|(old, _)| old == &text) {
            self.outgoing = None;
            self.current = Some(text);
            return 1.;
        }
        if self.current.as_ref() == Some(&text) {
            return progress;
        }
        let Some(old) = self.current.replace(text) else {
            return 1.;
        };
        // A shell may publish several titles in one burst. Replace the incoming label
        // without restarting the clock while the outgoing label still dominates.
        if progress < 0.5 {
            return progress;
        }
        self.outgoing = Some((old, now));
        0.
    }

    pub fn render(
        &mut self,
        text: SharedString,
        now: Instant,
        immediate: bool,
        window: &mut Window,
    ) -> Div {
        let t = self.update(text.clone(), now, immediate);
        let Some((old, _)) = &self.outgoing else {
            return div()
                .h(px(16.))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(text);
        };
        let layer = |label: SharedString, incoming: bool| {
            let highlights = sweep(&label, t, incoming);
            let sample = |dx, opacity| {
                div()
                    .absolute()
                    .top_0()
                    .left(px(dx))
                    .w_full()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .opacity(opacity)
                    .child(
                        StyledText::new(label.clone()).with_highlights(highlights.iter().cloned()),
                    )
            };
            // Symmetric samples soften the fade without shifting the baseline or center.
            let softness = 0.18 * 4. * t * (1. - t);
            div()
                .absolute()
                .inset_0()
                .child(sample(-1., softness / 2.))
                .child(sample(1., softness / 2.))
                .child(sample(0., 1. - softness))
        };
        window.request_animation_frame();
        div()
            .relative()
            .h(px(16.))
            .overflow_hidden()
            .child(layer(old.clone(), false))
            .child(layer(text, true))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn fade_moves_left_to_right_without_splitting_accents() {
        let label = "e\u{301}cho";
        let incoming = sweep(label, 0.5, true);
        let outgoing = sweep(label, 0.5, false);
        assert_eq!(incoming[0].0, 0..3);
        assert!(incoming[0].1.fade_out < incoming[3].1.fade_out);
        assert!(outgoing[0].1.fade_out > outgoing[3].1.fade_out);
        let long = sweep(&"a".repeat(500), 0.5, true);
        assert_eq!(long.len(), 24);
        assert_eq!(long[23].0.end, 500);
    }

    #[test]
    fn switching_back_does_not_overlay_two_copies_of_the_same_label() {
        let mut swap = TextSwap::default();
        let now = Instant::now();
        swap.update("Commands".into(), now, false);
        swap.update("Command history".into(), now, false);
        assert_eq!(swap.update("Commands".into(), now, false), 1.);
        assert!(swap.outgoing.is_none());
    }

    #[test]
    fn bursts_keep_moving_and_release_the_old_label() {
        let mut swap = TextSwap::default();
        let now = Instant::now();
        assert_eq!(swap.update("one".into(), now, false), 1.);
        assert_eq!(swap.update("two".into(), now, false), 0.);
        let during = now + Duration::from_millis(DURATION / 4);
        assert!(swap.update("three".into(), during, false) > 0.);
        let end = now + Duration::from_millis(DURATION);
        assert_eq!(swap.update("three".into(), end, false), 1.);
        assert!(swap.outgoing.is_none());
    }

    #[test]
    fn immediate_changes_cancel_motion_even_mid_transition() {
        let mut swap = TextSwap::default();
        let now = Instant::now();
        swap.update("Commands".into(), now, false);
        swap.update("Command history".into(), now, false);
        assert_eq!(swap.update("Command history".into(), now, true), 1.);
        assert!(swap.outgoing.is_none());
        assert_eq!(swap.update("Commands".into(), now, true), 1.);
    }
}
