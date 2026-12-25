//! The arrangement of panes: a tree of splits. Pure data, no window.

use mimir_ui::split::{Axis, Border, Edge, Node, Rect, SplitTree};

#[path = "split_tree/borders.rs"]
mod borders;
#[path = "split_tree/changes.rs"]
mod changes;
#[path = "split_tree/measures.rs"]
mod measures;
#[path = "split_tree/pointing.rs"]
mod pointing;
#[path = "split_tree/written_down.rs"]
mod written_down;

fn tree_of(first: u32) -> SplitTree<u32> {
    let mut tree = SplitTree::new();
    assert!(tree.insert(first, None, Edge::Right));
    tree
}

fn pane(id: u32) -> Node<u32> {
    Node::Pane(id)
}

/// The tree without the shares, for comparing shapes.
fn shape(node: &Node<u32>) -> String {
    match node {
        Node::Pane(id) => id.to_string(),
        Node::Split { axis, children, .. } => {
            let open = if *axis == Axis::Row { '[' } else { '{' };
            let close = if *axis == Axis::Row { ']' } else { '}' };
            let inner: Vec<String> = children.iter().map(shape).collect();
            format!("{open}{}{close}", inner.join(" "))
        }
    }
}

fn shape_of(tree: &SplitTree<u32>) -> String {
    tree.root().map(shape).unwrap_or_default()
}

/// Every split has at least two children, none has a child split of its own
/// direction, and its shares are positive and add up to one.
fn assert_well_formed(tree: &SplitTree<u32>) {
    fn check(node: &Node<u32>) {
        if let Node::Split {
            axis,
            children,
            shares,
        } = node
        {
            assert!(children.len() >= 2, "a split with one child: {node:?}");
            assert_eq!(children.len(), shares.len());
            assert!(shares.iter().all(|share| *share > 0.), "{shares:?}");
            let sum: f32 = shares.iter().sum();
            assert!((sum - 1.).abs() < 1e-4, "shares add up to {sum}");
            for child in children {
                if let Node::Split { axis: inner, .. } = child {
                    assert_ne!(inner, axis, "nested split of the same direction");
                }
                check(child);
            }
        }
    }
    if let Some(root) = tree.root() {
        check(root);
    }
}

const ROOM: Rect = Rect {
    x: 0.,
    y: 0.,
    width: 1001.,
    height: 601.,
};

/// `[1 {2 3}]`: pane 1 on the left, panes 2 and 3 above each other on the
/// right.
fn one_beside_two() -> SplitTree<u32> {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Bottom);
    tree
}

fn split(axis: Axis, children: Vec<Node<u32>>) -> Node<u32> {
    let shares = vec![1. / children.len() as f32; children.len()];
    Node::Split {
        axis,
        children,
        shares,
    }
}
