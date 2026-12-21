//! Where each tab sits along the ribbon or down the column.

use super::{
    BUTTON, GUTTER, PINNED_WIDTH, ROW_GAP, SPLIT_GAP, TAB_GAP, TAB_HEIGHT, TAB_MIN,
    drag::{Incoming, Press},
};
use blitz_core::TabId;
use gpui::{Pixels, ShapedLine, px};

/// Which way the tabs run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Axis {
    /// Across the ribbon.
    #[default]
    Across,
    /// Down the column.
    Down,
}

impl Axis {
    /// The coordinate along this axis.
    pub(super) fn of(self, point: gpui::Point<Pixels>) -> f32 {
        f32::from(match self {
            Self::Across => point.x,
            Self::Down => point.y,
        })
    }
}

/// Tab geometry along the axis in strip coordinates, from the last render.
#[derive(Clone, Default)]
pub(super) struct Layout {
    pub(super) tab_height: f32,
    pub(super) axis: Axis,
    pub(super) ids: Vec<TabId>,
    pub(super) starts: Vec<f32>,
    pub(super) lens: Vec<f32>,
    pub(super) content: f32,
    pub(super) view: f32,
    /// Where the strip begins in the window.
    pub(super) origin: f32,
    /// Space before the first tab, and between tabs.
    pub(super) lead: f32,
    pub(super) gap: f32,
}

/// The rename field's shaped text, kept for pointer hit testing.
pub(super) struct FieldLayout {
    pub(super) line: ShapedLine,
    pub(super) origin_x: f32,
}

impl FieldLayout {
    pub(super) fn index_for(&self, x: f32) -> usize {
        self.line.closest_index_for_x(px(x - self.origin_x))
    }
}

impl Layout {
    pub(super) fn max_scroll(&self) -> f32 {
        (self.content - self.view).max(0.)
    }

    pub(super) fn has_trailing_tabs(&self, scroll: f32) -> bool {
        // The last gap separates the strip from the plus button. It needs no fade.
        scroll + self.view < self.content - self.gap - 0.5
    }

    /// The final index of a dragged tab, past any neighbor whose midpoint it crossed, and every
    /// tab's resting position around it.
    pub(super) fn arrange(&self, press: Option<&Press>) -> (usize, Vec<f32>) {
        let Some(press) = press.filter(|press| press.moved) else {
            return (0, self.starts.clone());
        };
        self.arrange_drag(press.id, press.drag, press.len)
    }

    /// Like [`Layout::arrange`], for a tab with this ID, drag position and length. An ID absent
    /// from the strip reserves a gap without drawing a lifted tab there.
    pub(super) fn arrange_drag(&self, id: TabId, drag: f32, len: f32) -> (usize, Vec<f32>) {
        let center = drag + len / 2.;
        let mut target = 0;
        let mut at = self.lead;
        for (i, tab) in self.ids.iter().enumerate() {
            if *tab == id {
                continue;
            }
            if center > at + self.lens[i] / 2. {
                target += 1;
            }
            at += self.lens[i] + self.gap;
        }
        let mut starts = vec![0.; self.ids.len()];
        let mut at = self.lead;
        let mut placed = 0;
        for (i, tab) in self.ids.iter().enumerate() {
            if *tab == id {
                starts[i] = drag;
                continue;
            }
            if placed == target {
                at += len + self.gap;
            }
            starts[i] = at;
            at += self.lens[i] + self.gap;
            placed += 1;
        }
        (target, starts)
    }

    /// Tabs across the ribbon, sharing `avail` pixels. Pinned tabs hold a fixed narrow width
    /// and never outgrow the others when space is tight.
    pub(super) fn across(
        max_width: f32,
        tabs: &[crate::Tab],
        avail: f32,
        origin: f32,
        incoming: Option<&mut Incoming>,
    ) -> Self {
        let count = tabs.len() + usize::from(incoming.is_some());
        let room = avail - GUTTER - TAB_GAP * count as f32;
        let min_width = TAB_MIN.min(max_width);
        let pinned_width = PINNED_WIDTH.min(max_width);
        let pinned = tabs.iter().filter(|t| t.pinned).count()
            + usize::from(incoming.as_ref().is_some_and(|tab| tab.pinned));
        let wide = (count - pinned).max(1) as f32;
        let tab_width = ((room - pinned_width * pinned as f32) / wide).clamp(min_width, max_width);
        let width = |pinned| if pinned { pinned_width } else { tab_width };
        let lens = tabs.iter().map(|tab| width(tab.pinned)).collect();
        let mut layout = Self::stack(Axis::Across, tabs, lens, avail, origin, GUTTER, TAB_GAP);
        if let Some(tab) = incoming {
            tab.len = width(tab.pinned);
            layout.reserve(tab.len, avail);
        }
        layout
    }

    // Include the gap in the viewport as well as the positions. Otherwise overflow_hidden
    // clips the last neighbor as soon as it slides into the extra slot.
    pub(super) fn reserve(&mut self, len: f32, avail: f32) {
        self.content += len + self.gap;
        self.view = self.content.min(avail);
    }

    /// Reserve just the top inset, split button and bottom gutter in the full-height column.
    pub(super) fn down(
        tab_height: f32,
        tabs: &[crate::Tab],
        height: f32,
        traffic_lights: bool,
        incoming: bool,
    ) -> Self {
        let origin = BUTTON + SPLIT_GAP + if traffic_lights { tab_height + 10. } else { 5. };
        let avail = (height - origin - SPLIT_GAP - BUTTON - GUTTER).max(tab_height);
        let lens = vec![tab_height; tabs.len()];
        let mut layout = Self::stack(Axis::Down, tabs, lens, avail, origin, 0., ROW_GAP);
        layout.tab_height = tab_height;
        if incoming {
            layout.reserve(tab_height, avail);
        }
        layout
    }

    pub(super) fn stack(
        axis: Axis,
        tabs: &[crate::Tab],
        lens: Vec<f32>,
        avail: f32,
        origin: f32,
        lead: f32,
        gap: f32,
    ) -> Self {
        let mut starts = Vec::with_capacity(lens.len());
        let mut at = lead;
        for len in &lens {
            starts.push(at);
            at += len + gap;
        }
        Self {
            tab_height: TAB_HEIGHT,
            axis,
            ids: tabs.iter().map(|t| t.id).collect(),
            starts,
            lens,
            content: at,
            view: at.min(avail),
            origin,
            lead,
            gap,
        }
    }
}
