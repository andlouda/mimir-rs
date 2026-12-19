//! The arrangement of panes: a tree of splits. Pure data without a window,
//! so that every change can be tested.

use serde::{Deserialize, Serialize};

/// The direction in which a split lays out its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    /// Side by side, from left to right.
    Row,
    /// One above the other, from top to bottom.
    Column,
}

/// A side of a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

/// A rectangle in whatever unit the caller uses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// A border between two neighbours of a split, as the pointer finds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border<P> {
    /// A pane that ends at the border, and the side of that pane the border
    /// is on: the name `SplitTree::move_divider` knows the border by.
    pub pane: P,
    pub edge: Edge,
    /// The gap between the two neighbours.
    pub rect: Rect,
    /// The room the children of the split share in its direction, the gaps
    /// between them left out. A share of one is this long.
    pub extent: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Node<P> {
    Pane(P),
    /// At least two children. `shares` says which part of the room each
    /// child gets; they add up to one.
    Split {
        axis: Axis,
        children: Vec<Node<P>>,
        shares: Vec<f32>,
    },
}

/// The panes of a window and how they share its room.
#[derive(Debug, Clone, PartialEq)]
pub struct SplitTree<P> {
    root: Option<Node<P>>,
}

impl<P> Default for SplitTree<P> {
    fn default() -> Self {
        Self { root: None }
    }
}

/// The smallest part of a split a divider leaves to a pane.
const MIN_SHARE: f32 = 0.05;

impl Edge {
    /// The direction of a split that has panes on this side of each other.
    pub fn axis(self) -> Axis {
        match self {
            Edge::Left | Edge::Right => Axis::Row,
            Edge::Top | Edge::Bottom => Axis::Column,
        }
    }

    /// Whether this side comes after the pane in reading order.
    fn is_after(self) -> bool {
        matches!(self, Edge::Right | Edge::Bottom)
    }
}

impl Rect {
    /// Whether a point lies in the rectangle. The left and the top border
    /// belong to it, the right and the bottom one do not, so that rectangles
    /// side by side never share a point.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }

    /// The side of the rectangle that a point in it belongs to. The diagonals
    /// cut the rectangle into four triangles, one along each side, so every
    /// side gets a quarter of the room whatever the shape. On a diagonal,
    /// left and right come before top and bottom. `None` outside.
    pub fn side_at(&self, x: f32, y: f32) -> Option<Edge> {
        if !self.contains(x, y) {
            return None;
        }
        // How far the point is from each side, in parts of the width or the
        // height: measured like that, the diagonals are where two sides are
        // equally far.
        let across = (x - self.x) / self.width;
        let down = (y - self.y) / self.height;
        [
            (Edge::Left, across),
            (Edge::Right, 1. - across),
            (Edge::Top, down),
            (Edge::Bottom, 1. - down),
        ]
        .into_iter()
        .min_by(|(_, one), (_, other)| one.total_cmp(other))
        .map(|(edge, _)| edge)
    }

    /// The half of the rectangle on the given side.
    pub fn half(&self, edge: Edge) -> Rect {
        match edge {
            Edge::Left => Rect {
                width: self.width / 2.,
                ..*self
            },
            Edge::Right => Rect {
                x: self.x + self.width / 2.,
                width: self.width / 2.,
                ..*self
            },
            Edge::Top => Rect {
                height: self.height / 2.,
                ..*self
            },
            Edge::Bottom => Rect {
                y: self.y + self.height / 2.,
                height: self.height / 2.,
                ..*self
            },
        }
    }
}

impl<P> Border<P> {
    /// Where the border is along the direction of its split: the start of
    /// its gap, from the left or from the top.
    pub fn position(&self) -> f32 {
        match self.edge.axis() {
            Axis::Row => self.rect.x,
            Axis::Column => self.rect.y,
        }
    }

    /// Where the pointer takes hold of the border: the gap, widened evenly
    /// to `width` across the border if it is narrower than that.
    pub fn grip(&self, width: f32) -> Rect {
        match self.edge.axis() {
            Axis::Row => {
                let more = (width - self.rect.width).max(0.);
                Rect {
                    x: self.rect.x - more / 2.,
                    width: self.rect.width + more,
                    ..self.rect
                }
            }
            Axis::Column => {
                let more = (width - self.rect.height).max(0.);
                Rect {
                    y: self.rect.y - more / 2.,
                    height: self.rect.height + more,
                    ..self.rect
                }
            }
        }
    }

    /// The amount for `SplitTree::move_divider` that moves the border by
    /// `distance`. Nothing in a split without room: there is nowhere to go.
    pub fn amount(&self, distance: f32) -> f32 {
        if self.extent > 0. {
            distance / self.extent
        } else {
            0.
        }
    }
}

/// The room the children of a split share in its direction: what is left of
/// `room` without the gaps between `count` children.
fn shared_room(axis: Axis, room: Rect, count: usize, gap: f32) -> f32 {
    let length = match axis {
        Axis::Row => room.width,
        Axis::Column => room.height,
    };
    (length - gap * count.saturating_sub(1) as f32).max(0.)
}

/// Where the children of a split with these shares go inside `room`, with
/// `gap` between neighbours.
fn parts(axis: Axis, shares: &[f32], room: Rect, gap: f32) -> Vec<Rect> {
    let shared = shared_room(axis, room, shares.len(), gap);
    let mut offset = 0.;
    shares
        .iter()
        .map(|share| {
            let length = shared * share;
            let part = match axis {
                Axis::Row => Rect {
                    x: room.x + offset,
                    width: length,
                    ..room
                },
                Axis::Column => Rect {
                    y: room.y + offset,
                    height: length,
                    ..room
                },
            };
            offset += length + gap;
            part
        })
        .collect()
}

impl<P: Copy + PartialEq> Node<P> {
    fn contains(&self, pane: P) -> bool {
        match self {
            Node::Pane(own) => *own == pane,
            Node::Split { children, .. } => children.iter().any(|child| child.contains(pane)),
        }
    }

    fn collect(&self, panes: &mut Vec<P>) {
        match self {
            Node::Pane(pane) => panes.push(*pane),
            Node::Split { children, .. } => {
                for child in children {
                    child.collect(panes);
                }
            }
        }
    }

    /// Puts `pane` next to `neighbour` somewhere below this node.
    fn insert(&mut self, pane: P, neighbour: P, edge: Edge) -> bool {
        match self {
            Node::Pane(own) if *own == neighbour => {
                let mut children = vec![Node::Pane(neighbour), Node::Pane(pane)];
                if !edge.is_after() {
                    children.reverse();
                }
                *self = Node::Split {
                    axis: edge.axis(),
                    children,
                    shares: vec![0.5, 0.5],
                };
                true
            }
            Node::Pane(_) => false,
            Node::Split {
                axis,
                children,
                shares,
            } => {
                let sibling = children
                    .iter()
                    .position(|child| matches!(child, Node::Pane(own) if *own == neighbour));
                match sibling {
                    // Same direction: a further child that takes half the
                    // room of its neighbour. Across it, the neighbour itself
                    // becomes a split, which the search below does.
                    Some(index) if *axis == edge.axis() => {
                        let half = shares[index] / 2.;
                        shares[index] = half;
                        let at = if edge.is_after() { index + 1 } else { index };
                        children.insert(at, Node::Pane(pane));
                        shares.insert(at, half);
                        true
                    }
                    _ => children
                        .iter_mut()
                        .any(|child| child.insert(pane, neighbour, edge)),
                }
            }
        }
    }

    /// Takes `pane` out from below this node. A split may be left with a
    /// single child; `tidy` in the parent puts that right.
    fn remove(&mut self, pane: P) -> bool {
        let Node::Split {
            axis,
            children,
            shares,
        } = self
        else {
            return false;
        };
        let direct = children
            .iter()
            .position(|child| matches!(child, Node::Pane(own) if *own == pane));
        if let Some(index) = direct {
            children.remove(index);
            shares.remove(index);
            let rest: f32 = shares.iter().sum();
            for share in shares.iter_mut() {
                *share /= rest;
            }
            return true;
        }
        for index in 0..children.len() {
            if children[index].remove(pane) {
                tidy(*axis, children, shares, index);
                return true;
            }
        }
        false
    }

    fn layout(&self, room: Rect, gap: f32, placed: &mut Vec<(P, Rect)>) {
        match self {
            Node::Pane(pane) => placed.push((*pane, room)),
            Node::Split {
                axis,
                children,
                shares,
            } => {
                for (child, part) in children.iter().zip(parts(*axis, shares, room, gap)) {
                    child.layout(part, gap, placed);
                }
            }
        }
    }

    /// The borders between the children of every split below this node, a
    /// split's own before those inside its children.
    fn borders(&self, room: Rect, gap: f32, found: &mut Vec<Border<P>>) {
        let Node::Split {
            axis,
            children,
            shares,
        } = self
        else {
            return;
        };
        let edge = match axis {
            Axis::Row => Edge::Right,
            Axis::Column => Edge::Bottom,
        };
        let extent = shared_room(*axis, room, children.len(), gap);
        let rooms = parts(*axis, shares, room, gap);
        for (index, (child, part)) in children.iter().zip(rooms).enumerate() {
            // The gap after every child but the last one.
            if index + 1 < children.len() {
                if let Some(pane) = child.pane_on(edge) {
                    let rect = match axis {
                        Axis::Row => Rect {
                            x: part.x + part.width,
                            width: gap,
                            ..room
                        },
                        Axis::Column => Rect {
                            y: part.y + part.height,
                            height: gap,
                            ..room
                        },
                    };
                    found.push(Border {
                        pane,
                        edge,
                        rect,
                        extent,
                    });
                }
            }
            child.borders(part, gap, found);
        }
    }

    /// A pane below this node that reaches the given side of the node's room.
    fn pane_on(&self, edge: Edge) -> Option<P> {
        match self {
            Node::Pane(pane) => Some(*pane),
            Node::Split { axis, children, .. } => {
                // Across the direction of a split every child reaches the
                // side; along it only the outermost one does.
                let child = if *axis == edge.axis() && edge.is_after() {
                    children.last()
                } else {
                    children.first()
                };
                child?.pane_on(edge)
            }
        }
    }

    fn move_divider(&mut self, pane: P, edge: Edge, amount: f32) -> Divider {
        let (axis, children, shares) = match self {
            Node::Pane(own) if *own == pane => return Divider::Further,
            Node::Pane(_) => return Divider::NotHere,
            Node::Split {
                axis,
                children,
                shares,
            } => (*axis, children, shares),
        };
        for index in 0..children.len() {
            match children[index].move_divider(pane, edge, amount) {
                Divider::NotHere => continue,
                Divider::Moved => return Divider::Moved,
                Divider::Further => {}
            }
            // The pane touches that side of child `index`. The border is in
            // this split if it has the direction and a child on that side.
            if axis != edge.axis() {
                return Divider::Further;
            }
            let (before, after) = if edge.is_after() {
                (index, index + 1)
            } else if index > 0 {
                (index - 1, index)
            } else {
                return Divider::Further;
            };
            if after >= children.len() {
                return Divider::Further;
            }
            let both = shares[before] + shares[after];
            let least = MIN_SHARE.min(both / 2.);
            shares[before] = (shares[before] + amount).clamp(least, both - least);
            shares[after] = both - shares[before];
            return Divider::Moved;
        }
        Divider::NotHere
    }
}

/// Result of looking for a border in a part of the tree.
enum Divider {
    /// The pane is not in this part.
    NotHere,
    Moved,
    /// The pane is here, but the border is further out.
    Further,
}

/// Puts child `index` of a split right after a pane was taken out below
/// it: a split with one child left becomes that child, and a split of the
/// parent's own direction dissolves into the parent.
fn tidy<P>(axis: Axis, children: &mut Vec<Node<P>>, shares: &mut Vec<f32>, index: usize) {
    if let Node::Split {
        children: inner, ..
    } = &mut children[index]
    {
        if inner.len() == 1 {
            if let Some(only) = inner.pop() {
                children[index] = only;
            }
        }
    }
    if matches!(&children[index], Node::Split { axis: inner, .. } if *inner == axis) {
        let share = shares.remove(index);
        if let Node::Split {
            children: inner,
            shares: inner_shares,
            ..
        } = children.remove(index)
        {
            for (offset, (child, inner_share)) in inner.into_iter().zip(inner_shares).enumerate() {
                children.insert(index + offset, child);
                shares.insert(index + offset, share * inner_share);
            }
        }
    }
}

impl<P> Node<P> {
    /// The same arrangement with other names for its panes. A pane that
    /// gets no name is left out: its room goes to the others of its split,
    /// and a split that keeps one child is replaced by that child.
    pub fn filter_map<Q>(&self, name: &mut impl FnMut(&P) -> Option<Q>) -> Option<Node<Q>> {
        match self {
            Node::Pane(pane) => name(pane).map(Node::Pane),
            Node::Split {
                axis,
                children,
                shares,
            } => {
                let mut kept = Vec::new();
                let mut kept_shares = Vec::new();
                for (child, share) in children.iter().zip(shares) {
                    match child.filter_map(name) {
                        // A child that became a split in the same direction
                        // dissolves into this one, as everywhere in a tree.
                        Some(Node::Split {
                            axis: inner,
                            children: inner_children,
                            shares: inner_shares,
                        }) if inner == *axis => {
                            kept_shares.extend(inner_shares.iter().map(|inner| inner * share));
                            kept.extend(inner_children);
                        }
                        Some(child) => {
                            kept.push(child);
                            kept_shares.push(*share);
                        }
                        None => {}
                    }
                }
                match kept.len() {
                    0 => None,
                    1 => kept.pop(),
                    _ => {
                        let total: f32 = kept_shares.iter().sum();
                        for share in &mut kept_shares {
                            *share /= total;
                        }
                        Some(Node::Split {
                            axis: *axis,
                            children: kept,
                            shares: kept_shares,
                        })
                    }
                }
            }
        }
    }
}

impl<P: PartialEq> Node<P> {
    /// Whether this is an arrangement a tree could have come to by itself:
    /// every pane once, every split with two children or more that are not
    /// splits in its own direction, and shares that are positive and add up
    /// to one.
    fn is_sound<'a>(&'a self, seen: &mut Vec<&'a P>) -> bool {
        match self {
            Node::Pane(pane) => {
                let new = !seen.contains(&pane);
                seen.push(pane);
                new
            }
            Node::Split {
                axis,
                children,
                shares,
            } => {
                let total: f32 = shares.iter().sum();
                children.len() >= 2
                    && shares.len() == children.len()
                    && shares.iter().all(|share| share.is_finite() && *share > 0.)
                    && (total - 1.).abs() < 0.01
                    && children.iter().all(|child| {
                        !matches!(child, Node::Split { axis: inner, .. } if inner == axis)
                            && child.is_sound(seen)
                    })
            }
        }
    }
}

impl<P: Copy + PartialEq> SplitTree<P> {
    pub fn new() -> Self {
        Self::default()
    }

    /// A tree with the given arrangement, as one that was written down
    /// earlier. `None` if the arrangement is none a tree could have: what
    /// was written down may be damaged or made by hand.
    pub fn from_root(root: Option<Node<P>>) -> Option<Self> {
        match &root {
            Some(node) if !node.is_sound(&mut Vec::new()) => None,
            _ => Some(Self { root }),
        }
    }

    pub fn root(&self) -> Option<&Node<P>> {
        self.root.as_ref()
    }

    /// The panes from left to right and top to bottom.
    pub fn panes(&self) -> Vec<P> {
        let mut panes = Vec::new();
        if let Some(root) = &self.root {
            root.collect(&mut panes);
        }
        panes
    }

    pub fn contains(&self, pane: P) -> bool {
        self.root.as_ref().is_some_and(|root| root.contains(pane))
    }

    /// Puts `pane` on the given side of `neighbour`; into an empty tree it
    /// goes without a neighbour. Returns whether the tree changed.
    pub fn insert(&mut self, pane: P, neighbour: Option<P>, edge: Edge) -> bool {
        if self.contains(pane) {
            return false;
        }
        match (&mut self.root, neighbour) {
            (None, None) => {
                self.root = Some(Node::Pane(pane));
                true
            }
            (Some(root), Some(neighbour)) => root.insert(pane, neighbour, edge),
            _ => false,
        }
    }

    /// Takes `pane` out; its room goes to the panes around it.
    pub fn remove(&mut self, pane: P) -> bool {
        match &mut self.root {
            Some(Node::Pane(own)) if *own == pane => {
                self.root = None;
                true
            }
            Some(root) => {
                let removed = root.remove(pane);
                if let Node::Split { children, .. } = root {
                    if children.len() == 1 {
                        self.root = children.pop();
                    }
                }
                removed
            }
            None => false,
        }
    }

    /// Moves `pane` to the given side of `target`.
    pub fn move_to(&mut self, pane: P, target: P, edge: Edge) -> bool {
        if pane == target || !self.contains(pane) || !self.contains(target) {
            return false;
        }
        self.remove(pane) && self.insert(pane, Some(target), edge)
    }

    /// Moves the border on the given side of `pane` by `amount`, a part of
    /// the room of the split the border belongs to; positive is right or
    /// down. Every pane keeps a minimum of room.
    pub fn move_divider(&mut self, pane: P, edge: Edge, amount: f32) -> bool {
        match &mut self.root {
            Some(root) => matches!(root.move_divider(pane, edge, amount), Divider::Moved),
            None => false,
        }
    }

    /// The pane on the given side of `pane`: the one that shares the most
    /// of that border.
    pub fn neighbour(&self, pane: P, edge: Edge) -> Option<P> {
        const UNIT: Rect = Rect {
            x: 0.,
            y: 0.,
            width: 1.,
            height: 1.,
        };
        const NEAR: f32 = 1e-4;
        let layout = self.layout(UNIT, 0.);
        let own = layout.iter().find(|(other, _)| *other == pane)?.1;
        // How much of a border two ranges share.
        let shared = |a: f32, a_length: f32, b: f32, b_length: f32| {
            (a + a_length).min(b + b_length) - a.max(b)
        };
        let mut best: Option<(P, f32)> = None;
        for (other, rect) in layout {
            let (touches, overlap) = match edge {
                Edge::Left => (
                    (rect.x + rect.width - own.x).abs() < NEAR,
                    shared(own.y, own.height, rect.y, rect.height),
                ),
                Edge::Right => (
                    (own.x + own.width - rect.x).abs() < NEAR,
                    shared(own.y, own.height, rect.y, rect.height),
                ),
                Edge::Top => (
                    (rect.y + rect.height - own.y).abs() < NEAR,
                    shared(own.x, own.width, rect.x, rect.width),
                ),
                Edge::Bottom => (
                    (own.y + own.height - rect.y).abs() < NEAR,
                    shared(own.x, own.width, rect.x, rect.width),
                ),
            };
            if other != pane
                && touches
                && overlap > NEAR
                && best.is_none_or(|(_, most)| overlap > most + NEAR)
            {
                best = Some((other, overlap));
            }
        }
        best.map(|(pane, _)| pane)
    }

    /// Where each pane goes inside `room`, with `gap` between neighbours.
    pub fn layout(&self, room: Rect, gap: f32) -> Vec<(P, Rect)> {
        let mut placed = Vec::new();
        if let Some(root) = &self.root {
            root.layout(room, gap, &mut placed);
        }
        placed
    }

    /// The pane at a point of `room` and where `layout` puts it; nothing in
    /// a gap and outside the room.
    pub fn pane_at(&self, room: Rect, gap: f32, x: f32, y: f32) -> Option<(P, Rect)> {
        self.layout(room, gap)
            .into_iter()
            .find(|(_, rect)| rect.contains(x, y))
    }

    /// The borders between neighbours, each where `layout` leaves the gap
    /// for it. There is one less than there are panes.
    pub fn borders(&self, room: Rect, gap: f32) -> Vec<Border<P>> {
        let mut found = Vec::new();
        if let Some(root) = &self.root {
            root.borders(room, gap, &mut found);
        }
        found
    }
}
