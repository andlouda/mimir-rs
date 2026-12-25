//! An arrangement that was written down.

use super::*;

#[test]
fn an_arrangement_that_was_written_down_becomes_a_tree_again() {
    let mut tree = SplitTree::new();
    tree.insert(1, None, Edge::Right);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Bottom);
    tree.move_divider(1, Edge::Right, 0.1);
    let written = serde_json::to_string(&tree.root()).unwrap();

    let read: Option<Node<u32>> = serde_json::from_str(&written).unwrap();
    let again = SplitTree::from_root(read).expect("a sound arrangement");

    assert_eq!(again, tree);
    assert_eq!(SplitTree::<u32>::from_root(None), Some(SplitTree::new()));
}

#[test]
fn a_damaged_arrangement_becomes_no_tree() {
    let pane = Node::Pane;
    // A pane twice.
    assert_eq!(
        SplitTree::from_root(Some(split(Axis::Row, vec![pane(1), pane(1)]))),
        None
    );
    // A split with one child.
    assert_eq!(
        SplitTree::from_root(Some(split(Axis::Row, vec![pane(1)]))),
        None
    );
    // Shares that do not belong to the children, are not positive, or do
    // not add up to the whole.
    for shares in [
        vec![1.],
        vec![0.5, 0.5, 0.5],
        vec![1.5, -0.5],
        vec![0.2, 0.2],
        vec![f32::NAN, 0.5],
    ] {
        let node = Node::Split {
            axis: Axis::Row,
            children: vec![pane(1), pane(2)],
            shares: shares.clone(),
        };
        assert_eq!(SplitTree::from_root(Some(node)), None, "{shares:?}");
    }
    // A split inside a split of the same direction.
    let nested = split(
        Axis::Row,
        vec![pane(1), split(Axis::Row, vec![pane(2), pane(3)])],
    );
    assert_eq!(SplitTree::from_root(Some(nested)), None);
}

#[test]
fn panes_that_are_gone_leave_their_room_to_the_others_of_their_split() {
    // 1 beside (2 above (3 beside 4)).
    let tree = split(
        Axis::Row,
        vec![
            Node::Pane(1),
            split(
                Axis::Column,
                vec![
                    Node::Pane(2),
                    split(Axis::Row, vec![Node::Pane(3), Node::Pane(4)]),
                ],
            ),
        ],
    );
    // The panes get other names on the way: ten more than before.
    let without = |gone: &[u32]| {
        let root = tree.filter_map(&mut |pane| (!gone.contains(pane)).then_some(pane + 10));
        let sound = SplitTree::from_root(root).expect("an arrangement a tree could have");
        shape_of(&sound)
    };

    assert_eq!(without(&[]), "[11 {12 [13 14]}]");
    assert_eq!(without(&[4]), "[11 {12 13}]");
    // What is left of the inner splits dissolves into the outer row.
    assert_eq!(without(&[2]), "[11 13 14]");
    assert_eq!(without(&[2, 3]), "[11 14]");
    assert_eq!(without(&[2, 3, 4]), "11");
    assert_eq!(without(&[1, 2, 3, 4]), "");
}
