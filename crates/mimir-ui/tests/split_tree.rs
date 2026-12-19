//! The arrangement of panes: a tree of splits. Pure data, no window.

use mimir_ui::split::{Axis, Border, Edge, Node, Rect, SplitTree};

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
fn the_layout_divides_the_room_by_the_shares() {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Bottom);
    let room = Rect {
        x: 0.,
        y: 0.,
        width: 1000.,
        height: 600.,
    };

    let layout = tree.layout(room, 0.);

    assert_eq!(
        layout,
        [
            (
                1,
                Rect {
                    x: 0.,
                    y: 0.,
                    width: 500.,
                    height: 600.
                }
            ),
            (
                2,
                Rect {
                    x: 500.,
                    y: 0.,
                    width: 500.,
                    height: 300.
                }
            ),
            (
                3,
                Rect {
                    x: 500.,
                    y: 300.,
                    width: 500.,
                    height: 300.
                }
            ),
        ]
    );
}

#[test]
fn the_layout_leaves_a_gap_between_panes() {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    let room = Rect {
        x: 10.,
        y: 20.,
        width: 204.,
        height: 100.,
    };

    let layout = tree.layout(room, 4.);

    assert_eq!(layout[0].1.x, 10.);
    assert_eq!(layout[0].1.width, 100.);
    assert_eq!(layout[1].1.x, 114.);
    assert_eq!(layout[1].1.width, 100.);
    assert_eq!(layout[1].1.y, 20.);
}

#[test]
fn a_divider_can_be_dragged_within_limits() {
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Right);

    // Moves the border between 1 and 2 by a tenth of the whole to the right.
    assert!(tree.move_divider(1, Edge::Right, 0.1));
    let Some(Node::Split { shares, .. }) = tree.root() else {
        panic!("a split");
    };
    assert!((shares[0] - 0.6).abs() < 1e-5 && (shares[1] - 0.15).abs() < 1e-5);
    assert_well_formed(&tree);

    // Far too much: the neighbour keeps a minimum.
    tree.move_divider(1, Edge::Right, 5.);
    let Some(Node::Split { shares, .. }) = tree.root() else {
        panic!("a split");
    };
    assert!(shares[1] >= 0.05, "{shares:?}");
    assert_well_formed(&tree);

    assert!(
        !tree.move_divider(1, Edge::Left, 0.1),
        "no border on that side"
    );
    assert!(!tree.move_divider(1, Edge::Top, 0.1));
}

#[test]
fn the_neighbour_in_a_direction_is_the_pane_that_touches_that_side() {
    // [1 {2 3}]
    let mut tree = tree_of(1);
    tree.insert(2, Some(1), Edge::Right);
    tree.insert(3, Some(2), Edge::Bottom);

    assert_eq!(tree.neighbour(1, Edge::Right), Some(2));
    assert_eq!(tree.neighbour(2, Edge::Left), Some(1));
    assert_eq!(tree.neighbour(3, Edge::Left), Some(1));
    assert_eq!(tree.neighbour(2, Edge::Bottom), Some(3));
    assert_eq!(tree.neighbour(3, Edge::Top), Some(2));
    assert_eq!(tree.neighbour(1, Edge::Left), None);
    assert_eq!(tree.neighbour(3, Edge::Bottom), None);
    assert_eq!(tree.neighbour(9, Edge::Left), None);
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

/// `[{[1 2] 3} 4]`: three levels of splits.
fn three_levels() -> SplitTree<u32> {
    let mut tree = tree_of(1);
    tree.insert(4, Some(1), Edge::Right);
    tree.insert(3, Some(1), Edge::Bottom);
    tree.insert(2, Some(1), Edge::Right);
    assert_eq!(shape_of(&tree), "[{[1 2] 3} 4]");
    tree
}

#[test]
fn the_borders_lie_in_the_gaps_between_neighbours() {
    let tree = one_beside_two();

    assert_eq!(
        tree.borders(ROOM, 1.),
        [
            Border {
                pane: 1,
                edge: Edge::Right,
                rect: Rect {
                    x: 500.,
                    y: 0.,
                    width: 1.,
                    height: 601.
                },
                extent: 1000.,
            },
            Border {
                pane: 2,
                edge: Edge::Bottom,
                rect: Rect {
                    x: 501.,
                    y: 300.,
                    width: 500.,
                    height: 1.
                },
                extent: 600.,
            },
        ]
    );
}

#[test]
fn a_tree_without_a_split_has_no_borders() {
    assert!(SplitTree::<u32>::new().borders(ROOM, 1.).is_empty());
    assert!(tree_of(1).borders(ROOM, 1.).is_empty());
}

#[test]
fn a_border_is_named_by_a_pane_that_reaches_it() {
    // The border between `{[1 2] 3}` and 4 is on the right of pane 2, not of
    // pane 1: the right side of pane 1 is the border to pane 2.
    let names: Vec<(u32, Edge)> = three_levels()
        .borders(ROOM, 1.)
        .iter()
        .map(|border| (border.pane, border.edge))
        .collect();

    assert_eq!(
        names,
        [(2, Edge::Right), (1, Edge::Bottom), (1, Edge::Right)]
    );
}

#[test]
fn moving_a_border_by_its_name_moves_that_border_and_none_before_it() {
    let tree = three_levels();
    let before = tree.borders(ROOM, 1.);

    for (index, border) in before.iter().enumerate() {
        let mut moved = tree.clone();
        assert!(moved.move_divider(border.pane, border.edge, border.amount(10.)));

        let after = moved.borders(ROOM, 1.);
        assert_eq!(
            (after[index].pane, after[index].edge),
            (border.pane, border.edge)
        );
        let distance = after[index].position() - border.position();
        assert!(
            (distance - 10.).abs() < 1e-2,
            "border {index} moved by {distance}"
        );
        assert_eq!(after[..index], before[..index], "those before it stay");
    }
}

#[test]
fn the_position_of_a_border_is_where_its_gap_starts() {
    let borders = one_beside_two().borders(ROOM, 1.);

    assert_eq!(borders[0].position(), 500., "from the left");
    assert_eq!(borders[1].position(), 300., "from the top");
}

#[test]
fn the_grip_of_a_border_is_wider_than_its_gap() {
    let borders = one_beside_two().borders(ROOM, 1.);

    assert_eq!(
        borders[0].grip(6.),
        Rect {
            x: 497.5,
            y: 0.,
            width: 6.,
            height: 601.
        }
    );
    assert_eq!(
        borders[1].grip(6.),
        Rect {
            x: 501.,
            y: 297.5,
            width: 500.,
            height: 6.
        }
    );
    assert_eq!(
        borders[0].grip(0.5),
        borders[0].rect,
        "never narrower than the gap"
    );
}

#[test]
fn a_distance_is_a_part_of_the_room_the_neighbours_share() {
    let borders = one_beside_two().borders(ROOM, 1.);

    assert_eq!(borders[0].amount(100.), 0.1, "of 1000 across");
    assert_eq!(borders[1].amount(-150.), -0.25, "of 600 down");
}

#[test]
fn in_a_room_without_size_no_border_moves() {
    let mut tree = one_beside_two();
    let unchanged = tree.clone();
    let nothing = Rect {
        x: 0.,
        y: 0.,
        width: 0.,
        height: 0.,
    };

    let borders = tree.borders(nothing, 1.);

    assert_eq!(borders.len(), 2);
    for border in borders {
        assert_eq!(border.extent, 0.);
        assert_eq!(border.amount(10.), 0., "nothing is divided by nothing");
        assert!(tree.move_divider(border.pane, border.edge, border.amount(10.)));
    }
    assert_eq!(tree, unchanged);
    assert_eq!(tree.pane_at(nothing, 1., 0., 0.), None);
    assert_eq!(nothing.side_at(0., 0.), None);
}

#[test]
fn the_pane_at_a_point_is_the_one_laid_out_there() {
    let tree = one_beside_two();
    let at = |x: f32, y: f32| tree.pane_at(ROOM, 1., x, y);

    assert_eq!(at(10., 10.).map(|(pane, _)| pane), Some(1));
    assert_eq!(at(600., 10.).map(|(pane, _)| pane), Some(2));
    assert_eq!(
        at(600., 400.),
        Some((
            3,
            Rect {
                x: 501.,
                y: 301.,
                width: 500.,
                height: 300.
            }
        ))
    );
    assert_eq!(at(500.5, 10.), None, "a gap belongs to no pane");
    assert_eq!(at(600., 300.5), None);
    assert_eq!(at(2000., 10.), None, "outside the room");
    assert_eq!(at(-1., 10.), None);
}

#[test]
fn a_rectangle_holds_its_left_and_top_border_only() {
    let rect = Rect {
        x: 100.,
        y: 50.,
        width: 400.,
        height: 200.,
    };

    assert!(rect.contains(100., 50.));
    assert!(rect.contains(499.9, 249.9));
    assert!(!rect.contains(500., 150.), "the right border is outside");
    assert!(!rect.contains(300., 250.), "the bottom border is outside");
    assert!(!rect.contains(99.9, 150.));
    assert!(!rect.contains(300., 49.9));
}

#[test]
fn a_point_in_a_rectangle_belongs_to_the_side_its_triangle_is_on() {
    let rect = Rect {
        x: 100.,
        y: 50.,
        width: 400.,
        height: 200.,
    };

    assert_eq!(rect.side_at(110., 150.), Some(Edge::Left));
    assert_eq!(rect.side_at(490., 150.), Some(Edge::Right));
    assert_eq!(rect.side_at(300., 60.), Some(Edge::Top));
    assert_eq!(rect.side_at(300., 240.), Some(Edge::Bottom));
    // The diagonals decide, not the distance in pixels: this point is 100
    // from the left and 90 from the top, but a quarter of the width against
    // nearly half of the height.
    assert_eq!(rect.side_at(200., 140.), Some(Edge::Left));
    assert_eq!(rect.side_at(400., 160.), Some(Edge::Right));
    assert_eq!(rect.side_at(280., 90.), Some(Edge::Top));
    assert_eq!(rect.side_at(320., 210.), Some(Edge::Bottom));
}

#[test]
fn on_a_diagonal_left_and_right_come_before_top_and_bottom() {
    let rect = Rect {
        x: 0.,
        y: 0.,
        width: 400.,
        height: 200.,
    };

    assert_eq!(rect.side_at(200., 100.), Some(Edge::Left), "the middle");
    assert_eq!(rect.side_at(0., 0.), Some(Edge::Left), "a corner");
    assert_eq!(rect.side_at(100., 50.), Some(Edge::Left));
    assert_eq!(rect.side_at(300., 50.), Some(Edge::Right));
}

#[test]
fn a_point_outside_a_rectangle_belongs_to_no_side() {
    let rect = Rect {
        x: 100.,
        y: 50.,
        width: 400.,
        height: 200.,
    };

    assert_eq!(rect.side_at(99., 150.), None);
    assert_eq!(rect.side_at(500., 150.), None);
    assert_eq!(rect.side_at(300., 49.), None);
    assert_eq!(rect.side_at(300., 250.), None);
    assert_eq!(rect.side_at(f32::NAN, 150.), None);
}

#[test]
fn a_rectangle_without_room_has_no_sides() {
    let flat = Rect {
        x: 100.,
        y: 50.,
        width: 400.,
        height: 0.,
    };
    let thin = Rect {
        x: 100.,
        y: 50.,
        width: 0.,
        height: 200.,
    };

    assert_eq!(flat.side_at(300., 50.), None);
    assert_eq!(thin.side_at(100., 150.), None);
}

#[test]
fn the_half_on_a_side_is_where_a_dropped_pane_goes() {
    let rect = Rect {
        x: 100.,
        y: 50.,
        width: 400.,
        height: 200.,
    };

    assert_eq!(
        rect.half(Edge::Left),
        Rect {
            x: 100.,
            y: 50.,
            width: 200.,
            height: 200.
        }
    );
    assert_eq!(
        rect.half(Edge::Right),
        Rect {
            x: 300.,
            y: 50.,
            width: 200.,
            height: 200.
        }
    );
    assert_eq!(
        rect.half(Edge::Top),
        Rect {
            x: 100.,
            y: 50.,
            width: 400.,
            height: 100.
        }
    );
    assert_eq!(
        rect.half(Edge::Bottom),
        Rect {
            x: 100.,
            y: 150.,
            width: 400.,
            height: 100.
        }
    );
}

fn split(axis: Axis, children: Vec<Node<u32>>) -> Node<u32> {
    let shares = vec![1. / children.len() as f32; children.len()];
    Node::Split {
        axis,
        children,
        shares,
    }
}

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
