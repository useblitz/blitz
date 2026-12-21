//! Smooth scrolling: the picture trails the view's jump by whole lines and catches up.
//!
//! Only movement through the history glides. New output at the bottom appears in place, so it
//! is never late, and full-screen programs scroll themselves. Closest references: Element's
//! scroll areas and Affect UI's Scroll Area leave this to the platform's own smooth scrolling,
//! which a grid that moves by lines does not get.

use std::{sync::Arc, time::Instant};

use blitz_core::Frame;
use blitz_settings::Level;

use super::theme;

/// The most earlier frames a glide keeps for the rows still leaving the pane.
const TRAIL: usize = 16;

/// One pane's scrolling. Earlier frames are dropped as soon as it settles.
#[derive(Default)]
pub struct Glide {
    last: Option<Arc<Frame>>,
    /// Rows the picture is below the view, easing to zero. Negative is above.
    lag: Option<theme::Tween>,
    trail: Vec<Arc<Frame>>,
}

impl Glide {
    /// Rows the picture is below the view at `now`, or zero at rest.
    pub fn advance(&mut self, frame: &Arc<Frame>, level: Level, now: Instant) -> f32 {
        let last = self.last.replace(frame.clone());
        let ms = match level {
            Level::Off => return self.settle(),
            Level::Subtle => 140,
            Level::Strong => 320,
        };
        if let Some(last) = last.filter(|last| !Arc::ptr_eq(last, frame)) {
            let (Some(old), Some(new)) = (last.view, frame.view) else {
                return self.settle();
            };
            let rows = frame.rows.len();
            let moved = new.top as f32 - old.top as f32;
            if last.rows.len() != rows || new.total < old.total || moved.abs() > rows as f32 {
                return self.settle();
            }
            let follows = last.at_bottom() && frame.at_bottom();
            if moved != 0. {
                if !follows {
                    let lag = self.lag.map_or(0., |lag| lag.value(now)) - moved;
                    let mut tween = theme::Tween::at(lag.clamp(-(rows as f32), rows as f32));
                    tween.retarget(0., ms, theme::EASE, now, false);
                    self.lag = Some(tween);
                }
                if self.lag.is_some() {
                    if self.trail.len() == TRAIL {
                        self.trail.remove(0);
                    }
                    self.trail.push(last);
                }
            }
        }
        match self.lag.filter(|lag| lag.running(now)) {
            Some(lag) => lag.value(now),
            None => self.settle(),
        }
    }

    fn settle(&mut self) -> f32 {
        self.lag = None;
        self.trail.clear();
        0.
    }

    /// The rows beyond `frame` that a picture `lag` rows off still shows: each one's offset from
    /// the view's first row, and the frame and row to draw it from.
    pub fn beyond(&self, frame: &Frame, lag: f32) -> Vec<(isize, Arc<Frame>, usize)> {
        let rows = frame.rows.len() as isize;
        let offsets = if lag < 0. {
            lag.floor() as isize..0
        } else {
            rows..rows + lag.ceil() as isize
        };
        offsets
            .filter_map(|offset| {
                let row = frame.top().checked_add_signed(offset)?;
                let source = self.trail.iter().rev().find(|earlier| {
                    (earlier.top()..earlier.top() + earlier.rows.len()).contains(&row)
                })?;
                Some((offset, source.clone(), row - source.top()))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blitz_core::View;
    use std::time::Duration;

    fn frame(top: usize, total: usize) -> Arc<Frame> {
        Arc::new(Frame {
            rows: vec![Default::default(); 10],
            view: Some(View { top, total }),
            ..Frame::default()
        })
    }

    #[test]
    fn scrolling_starts_where_the_picture_was_and_settles() {
        let now = Instant::now();
        let mut glide = Glide::default();
        assert_eq!(glide.advance(&frame(50, 60), Level::Subtle, now), 0.);
        let up = frame(47, 60);
        assert_eq!(glide.advance(&up, Level::Subtle, now), 3.);
        let below: Vec<_> = glide
            .beyond(&up, 3.)
            .into_iter()
            .map(|(offset, source, row)| (offset, source.top(), row))
            .collect();
        assert_eq!(below, [(10, 50, 7), (11, 50, 8), (12, 50, 9)]);

        // A second step continues from the current picture.
        let later = now + Duration::from_millis(20);
        let lag = glide.advance(&up, Level::Subtle, later);
        assert!(lag > 0. && lag < 3.);
        let further = frame(44, 60);
        assert_eq!(glide.advance(&further, Level::Subtle, later), lag + 3.);
        let done = later + Duration::from_millis(140);
        assert_eq!(glide.advance(&further, Level::Subtle, done), 0.);
        assert!(glide.trail.is_empty());

        // Back down, rows leave at the top.
        let down = frame(46, 60);
        assert_eq!(glide.advance(&down, Level::Strong, done), -2.);
        let above = glide.beyond(&down, -1.5);
        assert_eq!(above.len(), 2);
        assert_eq!((above[0].0, above[0].2), (-2, 0));
        let halfway = done + Duration::from_millis(140);
        assert!(glide.advance(&down, Level::Strong, halfway) < 0.);
    }

    #[test]
    fn output_jumps_and_full_screen_programs_snap() {
        let now = Instant::now();
        let full_screen = Arc::new(Frame {
            rows: vec![Default::default(); 10],
            ..Frame::default()
        });
        for (from, to) in [
            (frame(50, 60), frame(55, 65)),
            (frame(20, 60), frame(20, 65)),
            (frame(50, 60), frame(10, 60)),
            (frame(50, 60), frame(5, 15)),
            (frame(50, 60), full_screen),
        ] {
            let mut glide = Glide::default();
            glide.advance(&from, Level::Strong, now);
            assert_eq!(glide.advance(&to, Level::Strong, now), 0.);
        }
        let mut glide = Glide::default();
        glide.advance(&frame(50, 60), Level::Off, now);
        assert_eq!(glide.advance(&frame(47, 60), Level::Off, now), 0.);
    }
}
