//! Split panes. Every pane is a tab, so a pane can be selected, renamed, pinned or dragged like
//! any other tab. Tabs shown together form a group, laid out as a binary tree of splits.
//!
//! A tab that was never split belongs to no group. Geometry is in the caller's pixels, so gaps
//! and minimum sizes stay exact however large the window is.

use crate::TabId;

/// Which way a split divides its space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum Dir {
    /// Side by side, with a vertical divider.
    Row,
    /// Stacked, with a horizontal divider.
    Column,
}

/// A direction from a pane: where a new pane goes, or where focus moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Toward the left edge.
    Left,
    /// Toward the right edge.
    Right,
    /// Toward the top edge.
    Up,
    /// Toward the bottom edge.
    Down,
}

impl Side {
    /// The split that places something on this side.
    pub fn dir(self) -> Dir {
        match self {
            Self::Left | Self::Right => Dir::Row,
            Self::Up | Self::Down => Dir::Column,
        }
    }

    /// Whether this side comes after the pane along its direction.
    fn after(self) -> bool {
        matches!(self, Self::Right | Self::Down)
    }

    /// Where a split of a pane this size goes: beside a wide pane, below a tall one.
    pub fn auto(width: f32, height: f32) -> Self {
        if width >= height * 1.2 {
            Self::Right
        } else {
            Self::Down
        }
    }
}

/// A rectangle in the caller's coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl Rect {
    /// A rectangle from its left, top, width and height.
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// Whether a point lies inside.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    fn start(&self, dir: Dir) -> f32 {
        match dir {
            Dir::Row => self.x,
            Dir::Column => self.y,
        }
    }

    fn len(&self, dir: Dir) -> f32 {
        match dir {
            Dir::Row => self.w,
            Dir::Column => self.h,
        }
    }

    /// The two halves of a split, `first` long, with `gap` between them, and the gap itself.
    fn cut(self, dir: Dir, first: f32, gap: f32) -> (Self, Self, Self) {
        let rest = (self.len(dir) - first - gap).max(0.);
        match dir {
            Dir::Row => (
                Self { w: first, ..self },
                Self {
                    x: self.x + first + gap,
                    w: rest,
                    ..self
                },
                Self {
                    x: self.x + first,
                    w: gap,
                    ..self
                },
            ),
            Dir::Column => (
                Self { h: first, ..self },
                Self {
                    y: self.y + first + gap,
                    h: rest,
                    ..self
                },
                Self {
                    y: self.y + first,
                    h: gap,
                    ..self
                },
            ),
        }
    }

    /// The half of this rectangle on `side`, where a pane dropped there would go.
    pub fn half(self, side: Side) -> Self {
        let (w, h) = (self.w / 2., self.h / 2.);
        match side {
            Side::Left => Self { w, ..self },
            Side::Right => Self {
                x: self.x + w,
                w,
                ..self
            },
            Side::Up => Self { h, ..self },
            Side::Down => Self {
                y: self.y + h,
                h,
                ..self
            },
        }
    }

    /// The edge nearest a point inside, by distance relative to the size, so every edge
    /// owns a triangle of the rectangle.
    pub fn nearest_side(&self, x: f32, y: f32) -> Side {
        let fx = ((x - self.x) / self.w.max(1.)).clamp(0., 1.);
        let fy = ((y - self.y) / self.h.max(1.)).clamp(0., 1.);
        [
            (fx, Side::Left),
            (1. - fx, Side::Right),
            (fy, Side::Up),
            (1. - fy, Side::Down),
        ]
        .into_iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(Side::Right, |(_, side)| side)
    }
}

/// Which child to take at each split from the root: `false` for the first, `true` for the
/// second.
pub type Path = Vec<bool>;

/// A group's layout: a pane, or two layouts divided along a direction.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// A single pane.
    Leaf(TabId),
    /// Two layouts sharing the space.
    Split {
        /// Which way the space is divided.
        dir: Dir,
        /// The first child's share of the space without the gap, from 0 to 1.
        ratio: f32,
        /// Left or top.
        first: Box<Node>,
        /// Right or bottom.
        second: Box<Node>,
    },
}

/// A divider between the two sides of a split.
#[derive(Clone, Debug, PartialEq)]
pub struct Divider {
    /// The split this divider belongs to.
    pub path: Path,
    /// The split's direction.
    pub dir: Dir,
    /// The gap between the two sides.
    pub bar: Rect,
}

/// The first child's length for a split of `len` pixels. Whole pixels keep edges crisp.
fn first_len(len: f32, ratio: f32, gap: f32) -> f32 {
    ((len - gap).max(0.) * ratio).round()
}

impl Node {
    fn split(dir: Dir, first: Node, second: Node) -> Self {
        Self::Split {
            dir,
            ratio: 0.5,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    fn contains(&self, id: TabId) -> bool {
        match self {
            Self::Leaf(leaf) => *leaf == id,
            Self::Split { first, second, .. } => first.contains(id) || second.contains(id),
        }
    }

    fn ids(&self, out: &mut Vec<TabId>) {
        match self {
            Self::Leaf(id) => out.push(*id),
            Self::Split { first, second, .. } => {
                first.ids(out);
                second.ids(out);
            }
        }
    }

    /// Puts `new` on `side` of whatever `node` is.
    fn beside(node: Node, new: TabId, side: Side) -> Node {
        if side.after() {
            Self::split(side.dir(), node, Self::Leaf(new))
        } else {
            Self::split(side.dir(), Self::Leaf(new), node)
        }
    }

    /// Splits the pane `target` to put `new` on its `side`.
    fn insert(&mut self, target: TabId, new: TabId, side: Side) -> bool {
        match self {
            Self::Leaf(id) if *id == target => {
                let old = std::mem::replace(self, Self::Leaf(new));
                *self = Self::beside(old, new, side);
                true
            }
            Self::Leaf(_) => false,
            Self::Split { first, second, .. } => {
                first.insert(target, new, side) || second.insert(target, new, side)
            }
        }
    }

    /// The layout without `id`, or `None` when nothing is left.
    fn remove(self, id: TabId) -> Option<Node> {
        match self {
            Self::Leaf(leaf) if leaf == id => None,
            Self::Leaf(_) => Some(self),
            Self::Split {
                dir,
                ratio,
                first,
                second,
            } => match (first.remove(id), second.remove(id)) {
                (Some(first), Some(second)) => Some(Self::Split {
                    dir,
                    ratio,
                    first: Box::new(first),
                    second: Box::new(second),
                }),
                (one, other) => one.or(other),
            },
        }
    }

    fn rects(&self, area: Rect, gap: f32, out: &mut Vec<(TabId, Rect)>) {
        match self {
            Self::Leaf(id) => out.push((*id, area)),
            Self::Split {
                dir,
                ratio,
                first,
                second,
            } => {
                let (a, b, _) = area.cut(*dir, first_len(area.len(*dir), *ratio, gap), gap);
                first.rects(a, gap, out);
                second.rects(b, gap, out);
            }
        }
    }

    fn dividers(&self, area: Rect, gap: f32, path: &mut Path, out: &mut Vec<Divider>) {
        if let Self::Split {
            dir,
            ratio,
            first,
            second,
        } = self
        {
            let (a, b, bar) = area.cut(*dir, first_len(area.len(*dir), *ratio, gap), gap);
            out.push(Divider {
                path: path.clone(),
                dir: *dir,
                bar,
            });
            path.push(false);
            first.dividers(a, gap, path, out);
            path.pop();
            path.push(true);
            second.dividers(b, gap, path, out);
            path.pop();
        }
    }

    /// The node at `path` and the space it takes in `area`.
    fn at(&mut self, path: &[bool], area: Rect, gap: f32) -> Option<(&mut Node, Rect)> {
        let Some((&step, rest)) = path.split_first() else {
            return Some((self, area));
        };
        let Self::Split {
            dir,
            ratio,
            first,
            second,
        } = self
        else {
            return None;
        };
        let (a, b, _) = area.cut(*dir, first_len(area.len(*dir), *ratio, gap), gap);
        if step {
            second.at(rest, b, gap)
        } else {
            first.at(rest, a, gap)
        }
    }

    /// The path to the pane `id`.
    fn path_to(&self, id: TabId, path: &mut Path) -> bool {
        match self {
            Self::Leaf(leaf) => *leaf == id,
            Self::Split { first, second, .. } => {
                path.push(false);
                if first.path_to(id, path) {
                    return true;
                }
                path.pop();
                path.push(true);
                if second.path_to(id, path) {
                    return true;
                }
                path.pop();
                false
            }
        }
    }

    /// How many panes line up along `dir`, so balancing gives each pane an equal share.
    fn count(&self, along: Dir) -> usize {
        match self {
            Self::Leaf(_) => 1,
            Self::Split {
                dir, first, second, ..
            } if *dir == along => first.count(along) + second.count(along),
            Self::Split { first, second, .. } => first.count(along).max(second.count(along)),
        }
    }

    /// The least space this layout needs along `dir` with panes at least `min` long.
    fn min_len(&self, along: Dir, min: f32, gap: f32) -> f32 {
        let n = self.count(along) as f32;
        n * min + (n - 1.) * gap
    }
}

/// One group: its layout, and the pane temporarily filling it.
#[derive(Clone, Debug, PartialEq)]
struct Group {
    root: Node,
    zoom: Option<TabId>,
}

/// The window's split panes, by group. Tabs outside every group are shown alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Panes {
    groups: Vec<Group>,
}

impl Panes {
    fn find(&self, id: TabId) -> Option<usize> {
        self.groups.iter().position(|g| g.root.contains(id))
    }

    /// Whether `id` is split with other tabs.
    pub fn grouped(&self, id: TabId) -> bool {
        self.find(id).is_some()
    }

    /// The tabs shown with `id`, itself included, in layout order.
    pub fn members(&self, id: TabId) -> Vec<TabId> {
        let mut out = Vec::new();
        match self.find(id) {
            Some(g) => self.groups[g].root.ids(&mut out),
            None => out.push(id),
        }
        out
    }

    /// The layout of the group `id` is in, or `None` for a tab shown alone.
    pub fn tree(&self, id: TabId) -> Option<&Node> {
        self.find(id).map(|g| &self.groups[g].root)
    }

    /// Every group's layout, oldest group first.
    pub fn trees(&self) -> impl Iterator<Item = &Node> {
        self.groups.iter().map(|group| &group.root)
    }

    /// Adds a group with a saved layout. Refused unless it splits two or more panes that
    /// appear once and belong to no other group, and its ratios lie within 0 to 1.
    pub fn insert(&mut self, root: Node) -> bool {
        fn valid(node: &Node) -> bool {
            match node {
                Node::Leaf(_) => true,
                Node::Split {
                    ratio,
                    first,
                    second,
                    ..
                } => (0.0..=1.0).contains(ratio) && valid(first) && valid(second),
            }
        }
        let mut ids = Vec::new();
        root.ids(&mut ids);
        let mut unique = ids.clone();
        unique.sort_by_key(|id| id.0);
        unique.dedup();
        let fits = ids.len() > 1
            && unique.len() == ids.len()
            && valid(&root)
            && !ids.iter().any(|&id| self.grouped(id));
        if fits {
            self.groups.push(Group { root, zoom: None });
        }
        fits
    }

    /// Splits the pane `target` to put `new` on its `side`. A `new` that was in a group leaves
    /// it first, so this also moves panes. Returns false when `new` is `target`.
    pub fn split(&mut self, target: TabId, new: TabId, side: Side) -> bool {
        if target == new {
            return false;
        }
        self.remove(new);
        match self.find(target) {
            Some(g) => {
                let group = &mut self.groups[g];
                group.zoom = None;
                group.root.insert(target, new, side)
            }
            None => {
                self.groups.push(Group {
                    root: Node::beside(Node::Leaf(target), new, side),
                    zoom: None,
                });
                true
            }
        }
    }

    /// Puts `new` along a whole edge of the group shown with `member`.
    pub fn split_edge(&mut self, member: TabId, new: TabId, side: Side) -> bool {
        if member == new {
            return false;
        }
        self.remove(new);
        match self.find(member) {
            Some(g) => {
                let group = &mut self.groups[g];
                group.zoom = None;
                let root = std::mem::replace(&mut group.root, Node::Leaf(new));
                group.root = Node::beside(root, new, side);
                true
            }
            None => self.split(member, new, side),
        }
    }

    /// Takes `id` out of its group, which dissolves once one pane is left. Returns false when
    /// `id` was in no group.
    pub fn remove(&mut self, id: TabId) -> bool {
        let Some(g) = self.find(id) else {
            return false;
        };
        let group = self.groups.remove(g);
        let zoom = group.zoom.filter(|&zoom| zoom != id);
        if let Some(root @ Node::Split { .. }) = group.root.remove(id) {
            self.groups.insert(g, Group { root, zoom });
        }
        true
    }

    /// The pane filling the group shown with `id`, if one is maximized.
    pub fn zoomed(&self, id: TabId) -> Option<TabId> {
        self.find(id).and_then(|g| self.groups[g].zoom)
    }

    /// Maximizes `id` within its group, or restores the group when it already is. Returns
    /// false for a pane in no group, which has nothing to fill.
    pub fn toggle_zoom(&mut self, id: TabId) -> bool {
        let Some(g) = self.find(id) else {
            return false;
        };
        let zoom = &mut self.groups[g].zoom;
        *zoom = if *zoom == Some(id) { None } else { Some(id) };
        true
    }

    /// Focus moved to `id`: another pane of its group stops filling it.
    pub fn focus(&mut self, id: TabId) {
        if let Some(g) = self.find(id) {
            let zoom = &mut self.groups[g].zoom;
            if zoom.is_some_and(|zoom| zoom != id) {
                *zoom = None;
            }
        }
    }

    /// Where each pane of the group shown with `id` sits in `area`. A maximized pane takes all
    /// of it and hides the others.
    pub fn rects(&self, id: TabId, area: Rect, gap: f32) -> Vec<(TabId, Rect)> {
        let Some(g) = self.find(id) else {
            return vec![(id, area)];
        };
        let group = &self.groups[g];
        if let Some(zoom) = group.zoom {
            return vec![(zoom, area)];
        }
        let mut out = Vec::new();
        group.root.rects(area, gap, &mut out);
        out
    }

    /// The dividers of the group shown with `id`, none while a pane is maximized.
    pub fn dividers(&self, id: TabId, area: Rect, gap: f32) -> Vec<Divider> {
        let mut out = Vec::new();
        if let Some(g) = self.find(id)
            && self.groups[g].zoom.is_none()
        {
            self.groups[g]
                .root
                .dividers(area, gap, &mut Path::new(), &mut out);
        }
        out
    }

    /// Moves the divider at `path` so it centers on `at`, along its direction in `area`'s
    /// coordinates. Panes on both sides keep at least `min` (width, height).
    pub fn drag(
        &mut self,
        id: TabId,
        path: &[bool],
        at: f32,
        area: Rect,
        gap: f32,
        min: (f32, f32),
    ) -> bool {
        let Some(g) = self.find(id) else {
            return false;
        };
        let Some((
            Node::Split {
                dir,
                ratio,
                first,
                second,
            },
            region,
        )) = self.groups[g].root.at(path, area, gap)
        else {
            return false;
        };
        let min = match dir {
            Dir::Row => min.0,
            Dir::Column => min.1,
        };
        let room = (region.len(*dir) - gap).max(1.);
        let lo = first.min_len(*dir, min, gap) / room;
        let hi = 1. - second.min_len(*dir, min, gap) / room;
        let wanted = (at - region.start(*dir) - gap / 2.) / room;
        *ratio = if lo > hi { 0.5 } else { wanted.clamp(lo, hi) };
        true
    }

    /// Shares the split at `path` so every pane along its direction gets the same space.
    pub fn balance(&mut self, id: TabId, path: &[bool]) -> bool {
        let Some(g) = self.find(id) else {
            return false;
        };
        let Some((
            Node::Split {
                dir,
                ratio,
                first,
                second,
            },
            _,
        )) = self.groups[g].root.at(path, Rect::default(), 0.)
        else {
            return false;
        };
        let (a, b) = (first.count(*dir) as f32, second.count(*dir) as f32);
        *ratio = a / (a + b);
        true
    }

    /// Moves the nearest divider of `id` that runs across `side` by `step` pixels toward it.
    pub fn nudge(
        &mut self,
        id: TabId,
        side: Side,
        step: f32,
        area: Rect,
        gap: f32,
        min: (f32, f32),
    ) -> bool {
        let Some(g) = self.find(id) else {
            return false;
        };
        let mut path = Path::new();
        if !self.groups[g].root.path_to(id, &mut path) {
            return false;
        }
        let root = &mut self.groups[g].root;
        // The deepest ancestor dividing along the side's direction.
        let found = (0..path.len()).rev().find_map(|depth| {
            let (node, region) = root.at(&path[..depth], area, gap)?;
            match node {
                Node::Split { dir, ratio, .. } if *dir == side.dir() => {
                    let first = first_len(region.len(*dir), *ratio, gap);
                    Some((depth, region.start(*dir) + first + gap / 2.))
                }
                _ => None,
            }
        });
        let Some((depth, center)) = found else {
            return false;
        };
        let step = if side.after() { step } else { -step };
        self.drag(id, &path[..depth], center + step, area, gap, min)
    }

    /// The pane next to `id` toward `side`, or `None` at the edge. Among panes equally near,
    /// the one used most recently wins, then the one most in line with `id`.
    pub fn neighbour(
        &self,
        id: TabId,
        side: Side,
        area: Rect,
        gap: f32,
        recent: &[TabId],
    ) -> Option<TabId> {
        let g = self.find(id)?;
        let mut rects = Vec::new();
        self.groups[g].root.rects(area, gap, &mut rects);
        let (_, from) = *rects.iter().find(|(pane, _)| *pane == id)?;
        let center = (from.x + from.w / 2., from.y + from.h / 2.);
        let rank = |pane: &TabId| recent.iter().position(|r| r == pane).unwrap_or(usize::MAX);
        rects
            .iter()
            .filter(|(pane, _)| *pane != id)
            .filter_map(|(pane, r)| {
                let (distance, overlaps, offset) = match side {
                    Side::Left => (from.x - (r.x + r.w), overlap_y(&from, r), center.1),
                    Side::Right => (r.x - (from.x + from.w), overlap_y(&from, r), center.1),
                    Side::Up => (from.y - (r.y + r.h), overlap_x(&from, r), center.0),
                    Side::Down => (r.y - (from.y + from.h), overlap_x(&from, r), center.0),
                };
                let cross = match side.dir() {
                    Dir::Row => (r.y + r.h / 2. - offset).abs(),
                    Dir::Column => (r.x + r.w / 2. - offset).abs(),
                };
                (distance >= -0.5 && overlaps).then_some((
                    distance.round(),
                    rank(pane),
                    cross,
                    *pane,
                ))
            })
            .min_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then(a.1.cmp(&b.1))
                    .then(a.2.total_cmp(&b.2))
            })
            .map(|(.., pane)| pane)
    }

    /// `order` with each group's tabs side by side, where its first tab was.
    pub fn arrange(&self, order: &[TabId]) -> Vec<TabId> {
        let mut out: Vec<TabId> = Vec::with_capacity(order.len());
        for &id in order {
            if out.contains(&id) {
                continue;
            }
            match self.find(id) {
                Some(g) => out.extend(
                    order
                        .iter()
                        .filter(|&&member| self.groups[g].root.contains(member)),
                ),
                None => out.push(id),
            }
        }
        out
    }
}

fn overlap_x(a: &Rect, b: &Rect) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w
}

fn overlap_y(a: &Rect, b: &Rect) -> bool {
    a.y < b.y + b.h && b.y < a.y + a.h
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: TabId = TabId(1);
    const B: TabId = TabId(2);
    const C: TabId = TabId(3);
    const D: TabId = TabId(4);
    const AREA: Rect = Rect {
        x: 0.,
        y: 0.,
        w: 1001.,
        h: 601.,
    };

    /// A beside B, C below B.
    fn three() -> Panes {
        let mut panes = Panes::default();
        assert!(panes.split(A, B, Side::Right));
        assert!(panes.split(B, C, Side::Down));
        panes
    }

    #[test]
    fn splits_nest_and_place_panes_on_the_chosen_side() {
        let panes = three();
        assert_eq!(panes.members(C), [A, B, C]);
        assert_eq!(
            panes.rects(A, AREA, 1.),
            [
                (A, Rect::new(0., 0., 500., 601.)),
                (B, Rect::new(501., 0., 500., 300.)),
                (C, Rect::new(501., 301., 500., 300.)),
            ]
        );
        let mut left = Panes::default();
        left.split(A, B, Side::Left);
        assert_eq!(left.members(A), [B, A]);
        assert_eq!(panes.members(D), [D]);
        assert!(!panes.grouped(D));
    }

    #[test]
    fn dividers_sit_in_the_gaps_with_paths_to_their_splits() {
        let dividers = three().dividers(A, AREA, 1.);
        assert_eq!(dividers.len(), 2);
        assert_eq!(dividers[0].path, Path::new());
        assert_eq!(dividers[0].bar, Rect::new(500., 0., 1., 601.));
        assert_eq!(dividers[1].path, vec![true]);
        assert_eq!(dividers[1].dir, Dir::Column);
    }

    #[test]
    fn removing_panes_collapses_splits_and_dissolves_the_last_one() {
        let mut panes = three();
        assert!(panes.remove(B));
        assert_eq!(panes.members(A), [A, C]);
        assert!(panes.remove(C));
        assert!(!panes.grouped(A));
        assert!(!panes.remove(A));
        assert_eq!(panes, Panes::default());
    }

    #[test]
    fn moving_a_pane_takes_it_out_of_its_old_place() {
        let mut panes = three();
        assert!(panes.split(A, C, Side::Up));
        assert_eq!(panes.members(A), [C, A, B]);
        assert!(!panes.split(A, A, Side::Left));
        let mut two = Panes::default();
        two.split(A, B, Side::Right);
        two.split(C, D, Side::Right);
        // B joins C and D; A is left alone.
        assert!(two.split_edge(C, B, Side::Down));
        assert!(!two.grouped(A));
        assert_eq!(two.members(D), [C, D, B]);
        assert_eq!(two.rects(B, AREA, 1.)[2].1.w, AREA.w);
    }

    #[test]
    fn dragging_keeps_every_pane_above_the_minimum() {
        let mut panes = three();
        assert!(panes.drag(A, &[], 300.5, AREA, 1., (100., 50.)));
        assert_eq!(panes.rects(A, AREA, 1.)[0].1.w, 300.);
        panes.drag(A, &[], 5000., AREA, 1., (100., 50.));
        assert_eq!(panes.rects(A, AREA, 1.)[1].1.w, 100.);
        panes.drag(B, &[true], 0., AREA, 1., (100., 50.));
        assert_eq!(panes.rects(A, AREA, 1.)[1].1.h, 50.);
        assert!(!panes.drag(A, &[false], 0., AREA, 1., (100., 50.)));
    }

    #[test]
    fn balancing_gives_each_pane_in_a_line_the_same_share() {
        let mut panes = Panes::default();
        panes.split(A, B, Side::Right);
        panes.split(B, C, Side::Right);
        panes.drag(A, &[], 900., AREA, 1., (10., 10.));
        assert!(panes.balance(A, &[]));
        let widths: Vec<f32> = panes.rects(A, AREA, 1.).iter().map(|r| r.1.w).collect();
        assert_eq!(widths, [333., 333., 333.]);
    }

    #[test]
    fn nudging_moves_the_nearest_divider_toward_the_arrow() {
        let mut panes = three();
        assert!(panes.nudge(C, Side::Left, 50., AREA, 1., (10., 10.)));
        assert_eq!(panes.rects(A, AREA, 1.)[0].1.w, 450.);
        assert!(panes.nudge(C, Side::Up, 100., AREA, 1., (10., 10.)));
        assert_eq!(panes.rects(A, AREA, 1.)[1].1.h, 200.);
        // A has no divider above or below it.
        assert!(!panes.nudge(A, Side::Down, 10., AREA, 1., (10., 10.)));
    }

    #[test]
    fn focus_moves_to_the_nearest_pane_preferring_the_last_used() {
        let panes = three();
        assert_eq!(panes.neighbour(B, Side::Down, AREA, 1., &[]), Some(C));
        assert_eq!(panes.neighbour(C, Side::Left, AREA, 1., &[]), Some(A));
        // A touches both B and C; with no history, the upper one is as near and earlier.
        assert_eq!(panes.neighbour(A, Side::Right, AREA, 1., &[]), Some(B));
        assert_eq!(
            panes.neighbour(A, Side::Right, AREA, 1., &[A, C, B]),
            Some(C)
        );
        assert_eq!(panes.neighbour(A, Side::Left, AREA, 1., &[]), None);
        assert_eq!(panes.neighbour(D, Side::Left, AREA, 1., &[]), None);
    }

    #[test]
    fn a_maximized_pane_fills_the_group_until_focus_leaves_it() {
        let mut panes = three();
        assert!(panes.toggle_zoom(B));
        assert_eq!(panes.zoomed(A), Some(B));
        assert_eq!(panes.rects(A, AREA, 1.), [(B, AREA)]);
        assert!(panes.dividers(A, AREA, 1.).is_empty());
        panes.focus(B);
        assert_eq!(panes.zoomed(A), Some(B));
        panes.focus(C);
        assert_eq!(panes.zoomed(A), None);
        panes.toggle_zoom(C);
        panes.split(C, D, Side::Right);
        assert_eq!(panes.zoomed(A), None);
        assert!(!panes.toggle_zoom(TabId(9)));
    }

    #[test]
    fn saved_layouts_come_back_only_when_they_fit() {
        let panes = three();
        let mut copy = Panes::default();
        for tree in panes.trees() {
            assert!(copy.insert(tree.clone()));
        }
        assert_eq!(copy, panes);
        // Panes already grouped, repeated panes, lone panes and bad ratios are refused.
        let pair = |a, b, ratio| Node::Split {
            dir: Dir::Row,
            ratio,
            first: Box::new(Node::Leaf(a)),
            second: Box::new(Node::Leaf(b)),
        };
        assert!(!copy.insert(pair(A, D, 0.5)));
        assert!(!copy.insert(pair(D, D, 0.5)));
        assert!(!copy.insert(Node::Leaf(D)));
        assert!(!copy.insert(pair(D, TabId(5), 1.5)));
        assert!(copy.insert(pair(D, TabId(5), 0.3)));
    }

    #[test]
    fn groups_stay_together_in_the_strip() {
        let panes = three();
        let order = [D, A, TabId(5), C, B];
        assert_eq!(panes.arrange(&order), [D, A, C, B, TabId(5)]);
    }

    #[test]
    fn drops_pick_the_nearest_edge() {
        let r = Rect::new(0., 0., 200., 100.);
        assert_eq!(r.nearest_side(10., 50.), Side::Left);
        assert_eq!(r.nearest_side(190., 40.), Side::Right);
        assert_eq!(r.nearest_side(100., 10.), Side::Up);
        assert_eq!(r.nearest_side(100., 95.), Side::Down);
        assert_eq!(r.half(Side::Right), Rect::new(100., 0., 100., 100.));
        assert_eq!(Side::auto(800., 400.), Side::Right);
        assert_eq!(Side::auto(400., 400.), Side::Down);
    }
}
