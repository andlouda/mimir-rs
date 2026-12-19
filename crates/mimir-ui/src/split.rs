//! The arrangement of panes: a tree of splits. Pure data without a window,
//! so that every change can be tested.

/// The direction in which a split lays out its children.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

#[derive(Debug, Clone, PartialEq)]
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
    fn axis(self) -> Axis {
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
                let gaps = gap * (children.len() - 1) as f32;
                let mut offset = 0.;
                for (child, share) in children.iter().zip(shares) {
                    let part = match axis {
                        Axis::Row => {
                            let width = (room.width - gaps).max(0.) * share;
                            let part = Rect {
                                x: room.x + offset,
                                width,
                                ..room
                            };
                            offset += width + gap;
                            part
                        }
                        Axis::Column => {
                            let height = (room.height - gaps).max(0.) * share;
                            let part = Rect {
                                y: room.y + offset,
                                height,
                                ..room
                            };
                            offset += height + gap;
                            part
                        }
                    };
                    child.layout(part, gap, placed);
                }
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

impl<P: Copy + PartialEq> SplitTree<P> {
    pub fn new() -> Self {
        Self::default()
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
}
