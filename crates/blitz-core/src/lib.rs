//! UI-independent state and session types for Blitz.
//!
//! A window owns its tab order. The application owns the corresponding pane trees,
//! so moving a tab never recreates the sessions referenced by its panes.

mod frame;
pub mod panes;

pub use frame::{
    Background, Cell, CellRect, ColorSource, Frame, ImageData, ImagePlacement, Key, Mods,
    MouseAction, MouseButton, Row, Run, UnderlineStyle, View,
};
pub use panes::Panes;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// How to start a shell: the resolved executable, its arguments and extra environment.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Launch {
    /// The executable to run.
    pub program: PathBuf,
    /// Arguments after the program name.
    pub args: Vec<String>,
    /// Variables set for the shell on top of the inherited environment.
    pub env: Vec<(String, String)>,
    /// The starting directory, when it still exists. None inherits the server's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
}

impl Launch {
    /// A launch of `program` with no arguments or extra environment.
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            ..Self::default()
        }
    }
}

/// A terminal session's identity on the session server. It outlives the frontend that
/// started the session, so a new frontend can attach to it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct SessionId(pub u64);

/// A stable identifier assigned by the application, independent of tab position.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TabId(pub u64);

/// Ordered tabs in a single window, shared by horizontal and vertical layouts.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TabStrip {
    order: Vec<TabId>,
    active: Option<TabId>,
}

impl TabStrip {
    /// Returns tab IDs in display order.
    pub fn order(&self) -> &[TabId] {
        &self.order
    }

    /// Returns the selected tab, or `None` if this window has no tabs.
    pub fn active(&self) -> Option<TabId> {
        self.active
    }

    /// Appends a new tab or focuses an existing one without changing its position.
    pub fn open(&mut self, tab: TabId) {
        if !self.order.contains(&tab) {
            self.order.push(tab);
        }
        self.active = Some(tab);
    }

    /// Moves a tab to its final zero-based index, preserving the current selection.
    /// Returns false without making changes if either target is stale.
    pub fn reorder(&mut self, tab: TabId, index: usize) -> bool {
        let Some(old) = self.position(tab) else {
            return false;
        };
        if index >= self.order.len() {
            return false;
        }
        self.order.remove(old);
        self.order.insert(index, tab);
        true
    }

    /// Replaces the order with a permutation of the same tabs, such as one from
    /// [`Panes::arrange`]. Returns false without making changes for any other list.
    pub fn rearrange(&mut self, order: Vec<TabId>) -> bool {
        let same =
            order.len() == self.order.len() && order.iter().all(|id| self.order.contains(id));
        if same {
            self.order = order;
        }
        same
    }

    /// Moves a tab into another window and selects it there.
    ///
    /// The insertion index may equal the destination length. A rejected drop leaves
    /// both windows untouched. An empty source is valid during window teardown.
    pub fn transfer(&mut self, tab: TabId, destination: &mut Self, index: usize) -> bool {
        if index > destination.order.len() || destination.order.contains(&tab) {
            return false;
        }
        if !self.remove(tab) {
            return false;
        }
        destination.order.insert(index, tab);
        destination.active = Some(tab);
        true
    }

    /// Removes a tab from this window. Selection favors the next tab, then the previous one.
    /// Returns false if the tab was already absent.
    pub fn remove(&mut self, tab: TabId) -> bool {
        let Some(index) = self.position(tab) else {
            return false;
        };
        self.order.remove(index);
        if self.active == Some(tab) {
            self.active = self.order.get(index).or_else(|| self.order.last()).copied();
        }
        true
    }

    fn position(&self, tab: TabId) -> Option<usize> {
        self.order.iter().position(|id| *id == tab)
    }
}

#[cfg(test)]
mod tests {
    use super::{TabId, TabStrip};

    const A: TabId = TabId(1);
    const B: TabId = TabId(2);
    const C: TabId = TabId(3);

    fn strip(tabs: &[TabId]) -> TabStrip {
        let mut strip = TabStrip::default();
        for &tab in tabs {
            strip.open(tab);
        }
        strip
    }

    #[test]
    fn reordering_uses_final_indices_and_preserves_focus() {
        let mut tabs = strip(&[A, B, C]);
        assert!(tabs.reorder(A, 2));
        assert_eq!(tabs.order(), &[B, C, A]);
        assert!(tabs.reorder(C, 0));
        assert_eq!(tabs.order(), &[C, B, A]);
        assert_eq!(tabs.active(), Some(C));
        assert!(!tabs.reorder(A, 3));
        assert!(!tabs.reorder(TabId(99), 0));
        assert_eq!(tabs.order(), &[C, B, A]);
    }

    #[test]
    fn tearing_out_and_reattaching_preserves_identity() {
        let mut source = strip(&[A, B, C]);
        source.open(B);
        let mut detached = TabStrip::default();
        assert!(source.transfer(B, &mut detached, 0));
        assert_eq!(source.active(), Some(C));
        assert_eq!(detached.active(), Some(B));
        assert!(detached.transfer(B, &mut source, 1));
        assert_eq!(source.order(), &[A, B, C]);
        assert_eq!(source.active(), Some(B));
        assert_eq!(detached, TabStrip::default());
    }

    #[test]
    fn invalid_drops_are_atomic() {
        let mut source = strip(&[A, B]);
        let mut target = strip(&[C]);
        assert!(!source.transfer(A, &mut target, 2));
        assert!(!source.transfer(TabId(99), &mut target, 0));
        assert_eq!(source, strip(&[A, B]));
        assert_eq!(target, strip(&[C]));
        assert!(source.transfer(A, &mut target, 1));
        assert_eq!(target, strip(&[C, A]));
        assert_eq!(source.active(), Some(B));
    }

    #[test]
    fn removing_the_last_selected_tab_falls_back_to_its_left_neighbor() {
        let mut tabs = strip(&[A, B]);
        assert!(tabs.remove(B));
        assert_eq!(tabs.active(), Some(A));
        assert!(!tabs.remove(B));
        assert!(tabs.remove(A));
        assert_eq!(tabs, TabStrip::default());
    }
}
