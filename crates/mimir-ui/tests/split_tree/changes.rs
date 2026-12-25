//! Panes are put in, moved and taken away.

use super::*;

#[test]
fn an_empty_tree_has_no_panes() {
    let tree: SplitTree<u32> = SplitTree::new();
    assert!(tree.root().is_none());
    assert_eq!(tree.panes(), Vec::<u32>::new());
}

#[test]
fn the_first_pane_is_the_root() {
    let tree = tree_of(1);
    assert_eq!(tree.root(), Some(&pane(1)));
    assert_eq!(tree.panes(), [1]);
    assert!(tree.contains(1));
    assert!(!tree.contains(2));
}

#[test]
fn a_pane_can_be_put_on_each_side_of_another() {
    for (edge, expected) in [
        (Edge::Right, "[1 2]"),
        (Edge::Left, "[2 1]"),
        (Edge::Bottom, "{1 2}"),
        (Edge::Top, "{2 1}"),
    ] {
        let mut tree = tree_of(1);
        assert!(tree.insert(2, Some(1), edge));
        assert_eq!(shape_of(&tree), expected);
        assert_well_formed(&tree);
    }
}

#[test]
fn a_new_pane_takes_half_of_the_pane_it_splits() {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Right);

    // Same direction: 3 becomes a sibling and shares the room of 2.
    assert_eq!(
        tree.root(),
        Some(&Node::Split {
            axis: Axis::Row,
            children: vec![pane(1), pane(2), pane(3)],
            shares: vec![0.5, 0.25, 0.25],
        })
    );
}

#[test]
fn splitting_across_the_direction_nests() {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Bottom);

    assert_eq!(shape_of(&tree), "[1 {2 3}]");
    assert_eq!(tree.panes(), [1, 2, 3]);
    assert_well_formed(&tree);
}

#[test]
fn a_pane_cannot_be_inserted_twice_or_next_to_a_stranger() {
    let mut tree = tree_of(1);
    assert!(!tree.insert(1, Some(1), Edge::Right), "already there");
    assert!(!tree.insert(2, Some(9), Edge::Right), "no such neighbour");
    assert!(!tree.insert(2, None, Edge::Right), "a neighbour is needed");
    assert_eq!(shape_of(&tree), "1");
}

#[test]
fn removing_a_pane_gives_its_room_to_the_others() {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Right);

    assert!(tree.remove(1));

    assert_eq!(
        tree.root(),
        Some(&Node::Split {
            axis: Axis::Row,
            children: vec![pane(2), pane(3)],
            shares: vec![0.5, 0.5],
        })
    );
}

#[test]
fn a_split_with_one_pane_left_dissolves() {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Bottom);

    assert!(tree.remove(3));
    assert_eq!(shape_of(&tree), "[1 2]");
    assert_well_formed(&tree);

    assert!(tree.remove(1));
    assert_eq!(tree.root(), Some(&pane(2)));

    assert!(tree.remove(2));
    assert!(tree.root().is_none());
    assert!(!tree.remove(2));
}

#[test]
fn a_dissolved_split_merges_into_a_parent_of_the_same_direction() {
    // [1 {2 [3 4]}]: removing 2 leaves [3 4] directly inside the outer row.
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Bottom);
    tree.insert(4, Some(3), Edge::Right);
    assert_eq!(shape_of(&tree), "[1 {2 [3 4]}]");

    tree.remove(2);

    assert_eq!(shape_of(&tree), "[1 3 4]");
    assert_well_formed(&tree);
    let Some(Node::Split { shares, .. }) = tree.root() else {
        panic!("a split");
    };
    assert_eq!(shares, &[0.5, 0.25, 0.25]);
}

#[test]
fn a_pane_can_be_moved_to_the_side_of_another() {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Right);

    assert!(tree.move_to(3, 1, Edge::Left));
    assert_eq!(shape_of(&tree), "[3 1 2]");

    assert!(tree.move_to(3, 2, Edge::Bottom));
    assert_eq!(shape_of(&tree), "[1 {2 3}]");
    assert_well_formed(&tree);
}

#[test]
fn a_move_that_cannot_happen_changes_nothing() {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);

    assert!(!tree.move_to(1, 1, Edge::Left), "onto itself");
    assert!(!tree.move_to(1, 9, Edge::Left), "unknown target");
    assert!(!tree.move_to(9, 1, Edge::Left), "unknown pane");
    assert_eq!(shape_of(&tree), "[1 2]");
}

#[test]
fn many_random_changes_keep_the_tree_well_formed() {
    // A small fixed pseudo-random sequence; no dependency needed.
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move |limit: u32| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % u64::from(limit)) as u32
    };
    let edges = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];
    let mut tree = tree_of(0);
    let mut next_id = 1;
    for _ in 0..2000 {
        let panes = tree.panes();
        match next(4) {
            0 | 1 if panes.len() < 12 => {
                let target = panes[next(panes.len() as u32) as usize];
                assert!(tree.insert(next_id, Some(target), edges[next(4) as usize]));
                next_id += 1;
            }
            2 if panes.len() > 1 => {
                assert!(tree.remove(panes[next(panes.len() as u32) as usize]));
            }
            _ if panes.len() > 1 => {
                let pane = panes[next(panes.len() as u32) as usize];
                let target = panes[next(panes.len() as u32) as usize];
                tree.move_to(pane, target, edges[next(4) as usize]);
            }
            _ => {}
        }
        assert_well_formed(&tree);
        let mut after = tree.panes();
        after.sort_unstable();
        after.dedup();
        assert_eq!(after.len(), tree.panes().len(), "a pane appears twice");

        let borders = tree.borders(ROOM, 1.);
        assert_eq!(
            borders.len(),
            tree.panes().len() - 1,
            "one border less than there are panes"
        );
        for border in borders {
            assert!(
                tree.clone().move_divider(border.pane, border.edge, 0.),
                "{border:?} names no border of {}",
                shape_of(&tree)
            );
        }
    }
}
